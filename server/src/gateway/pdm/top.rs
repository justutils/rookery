//! The guests and the nodes that used the most, in the order of PDM.

use std::cmp::Ordering;
use std::collections::HashMap;

use futures_util::future::join_all;
use serde_json::{Value, json};

use super::super::answer::Answer;
use super::super::core::{Ask, Fault, Point};
use super::shapes::{not_in_list, resources};
use super::{Found, types};
use crate::pve::{GuestId, GuestKind};

const MOST: usize = 10;
const PERIODS: &[&str] = &["hour", "day", "week", "month", "year", "decade"];
/// The name of a list, whether it has nodes, and whether it is about the memory.
const LISTS: &[(&str, bool, bool)] = &[
    ("guest-cpu", false, false),
    ("guest-memory", false, true),
    ("node-cpu", true, false),
    ("node-memory", true, true),
];
/// PDM makes these when nothing is asked, and they are in every answer.
const USUAL: &[&str] = &["guest-cpu", "node-cpu", "node-memory"];

/// The place of something in a list, and the values that gave it.
struct Ranked {
    rank: f64,
    remote: String,
    id: String,
    entry: Value,
}

impl Ranked {
    /// With the same use, the first one by name counts more.
    fn order(&self, other: &Ranked) -> Ordering {
        let names = (&other.remote, &other.id).cmp(&(&self.remote, &self.id));
        self.rank.total_cmp(&other.rank).then(names)
    }
}

impl Found {
    pub(super) async fn top(
        &self,
        ask: &Ask<'_>,
        ours: &HashMap<String, String>,
    ) -> Result<Answer, Fault> {
        let period = ours.get("timeframe").map_or("day", String::as_str);
        let period = PERIODS.iter().find(|one| **one == period);
        let period = *period.ok_or_else(|| not_in_list("timeframe"))?;
        let asked: Vec<&str> = match ours.get("leaderboard-type") {
            Some(names) => names.split(',').collect(),
            None => USUAL.to_vec(),
        };
        if !asked
            .iter()
            .all(|name| LISTS.iter().any(|(one, ..)| one == name))
        {
            let text = "Rookery has only the lists of CPU and memory";
            return Err(Fault::wrong("leaderboard-type", text));
        }
        let lists: Vec<_> = LISTS
            .iter()
            .filter(|(name, ..)| asked.contains(name))
            .collect();
        let of = |is_node: bool| lists.iter().any(|(_, nodes, _)| *nodes == is_node);

        let nodes = self.nodes.iter().filter(|node| ask.reaches(Some(node)));
        let answers = ask.each(nodes).await.into_iter();
        let answers = answers.filter_map(|(node, entries)| Some((node, entries?)));
        let read = answers.map(async |(node, entries)| {
            let mut seen = HashMap::new();
            for resource in resources(ask, node, entries) {
                let guest = match resource["type"].as_str() {
                    Some("node") => None,
                    Some(kind @ ("lxc" | "qemu")) => {
                        let id = types::to_int(&resource["vmid"]).and_then(|id| id.as_u64());
                        let Some(vmid) = id.and_then(|id| u32::try_from(id).ok()) else {
                            continue;
                        };
                        let is_vm = kind == "qemu";
                        let kind = if is_vm {
                            GuestKind::Vm
                        } else {
                            GuestKind::Container
                        };
                        Some(GuestId { kind, vmid })
                    }
                    _ => continue,
                };
                if of(guest.is_none()) {
                    seen.insert(guest, resource);
                }
            }
            let wanted = seen.keys().copied().collect();
            let histories = ask.histories(node, wanted, period).await.into_iter();
            let found = histories.filter_map(|(guest, points)| {
                Some((
                    guest.is_none(),
                    node.name_in_api(),
                    seen.remove(&guest)?,
                    points,
                ))
            });
            found.collect::<Vec<_>>()
        });
        let all: Vec<_> = join_all(read).await.into_iter().flatten().collect();

        let mut answer = json!({});
        for name in USUAL {
            answer[*name] = json!([]);
        }
        for (name, nodes, memory) in lists {
            let of_list = all.iter().filter(|(is_node, ..)| is_node == nodes);
            let mut ranked: Vec<_> = of_list
                .filter_map(|(_, remote, resource, points)| {
                    let (rank, values) = if *memory {
                        of_memory(points)
                    } else {
                        of_cpu(points)
                    }?;
                    let mut resource = resource.clone();
                    let kind = resource["type"].as_str().unwrap_or_default();
                    resource["type"] = json!(format!("pve-{kind}"));
                    let id = resource["id"].as_str().unwrap_or_default().to_owned();
                    let entry = json!({
                        "remote": remote, "resource": resource, "rrd-data": series(points, &values),
                    });
                    let remote = (*remote).to_owned();
                    Some(Ranked {
                        rank,
                        remote,
                        id,
                        entry,
                    })
                })
                .collect();
            ranked.sort_by(Ranked::order);
            let first = ranked.len().saturating_sub(MOST);
            let list = ranked.drain(first..).map(|one| one.entry);
            answer[*name] = json!(list.collect::<Vec<_>>());
        }
        Ok(Answer::data(answer))
    }
}

type Values = Vec<Option<f64>>;

fn sum(points: &[Point], value: impl Fn(&Point) -> Option<f64>) -> Option<f64> {
    let values = points
        .iter()
        .filter_map(value)
        .filter(|one| one.is_finite());
    Some(values.sum()).filter(|sum| *sum > 0.0)
}

fn of_cpu(points: &[Point]) -> Option<(f64, Values)> {
    let values = points.iter().map(|point| point.cpu).collect();
    Some((sum(points, |point| point.cpu)?, values))
}

/// As a part of the whole memory, which can change with time.
fn of_memory(points: &[Point]) -> Option<(f64, Values)> {
    let share = |point: &Point| Some(point.used? / point.total.filter(|total| *total > 0.0)?);
    let rank = sum(points, |point| point.used)? / sum(points, |point| point.total)?;
    Some((rank, points.iter().map(share).collect()))
}

/// The values at their time. A time that the node left out is a hole too.
fn series(points: &[Point], values: &Values) -> Value {
    let start = points.first().map_or(0, |point| point.time);
    let steps = points.windows(2).map(|two| two[1].time - two[0].time);
    let step = steps.filter(|step| *step > 0).min().unwrap_or(60);
    let mut data: Values = Vec::new();
    for (point, value) in points.iter().zip(values) {
        let place = usize::try_from((point.time - start) / step).unwrap_or_default();
        // A clock that jumped is no reason for an endless list.
        if place >= data.len() && place < 10_000 {
            data.resize(place + 1, None);
            data[place] = *value;
        }
    }
    json!({ "start": start, "resolution": step, "data": data })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(values: &[(i64, Option<f64>, f64, f64)]) -> Vec<Point> {
        let points = values.iter().map(|(time, cpu, used, total)| Point {
            time: *time,
            cpu: *cpu,
            used: Some(*used),
            total: Some(*total),
        });
        points.collect()
    }

    #[test]
    fn memory_is_a_share() {
        let all = points(&[
            (0, None, 1.0, 4.0),
            (60, None, 1.0, 0.0),
            (120, None, 3.0, 4.0),
        ]);
        let (rank, values) = of_memory(&all).unwrap();
        assert_eq!((rank, values), (0.625, vec![Some(0.25), None, Some(0.75)]));
        assert!(of_memory(&points(&[(0, None, 0.0, 4.0)])).is_none());
        assert!(of_cpu(&all).is_none());
    }

    #[test]
    fn missing_times_are_holes() {
        let all = points(&[
            (0, Some(0.5), 1.0, 1.0),
            (60, Some(0.5), 1.0, 1.0),
            (180, Some(1.0), 1.0, 1.0),
        ]);
        let (_, values) = of_cpu(&all).unwrap();
        let wanted = json!({ "start": 0, "resolution": 60, "data": [0.5, 0.5, null, 1.0] });
        assert_eq!(series(&all, &values), wanted);
    }
}
