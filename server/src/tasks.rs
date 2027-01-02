//! The tasks of many nodes in one list.

use std::collections::HashMap;
use std::time::Duration;

/// How far back a list of many nodes goes. Each node is asked for that many.
pub const DEEPEST: usize = 1000;
/// Among which the tasks are looked for that a node cannot choose by itself.
pub const MOST: usize = 5000;
/// A node that is slower than this counts as off, so the others are not held up.
pub const PATIENCE: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default)]
pub struct TaskFilter {
    pub vmid: Option<u32>,
    /// Those that ended, and not well. A warning is here too.
    pub errors: bool,
    pub running: bool,
    pub since: Option<i64>,
    pub until: Option<i64>,
    /// A part of the type.
    pub kind: Option<String>,
    /// A part of the user, with the name of its token if it used one.
    pub user: Option<String>,
    /// Empty for all: `ok`, `warning`, `error` and `unknown`.
    pub status: Vec<String>,
}

impl TaskFilter {
    /// The parameters for a node that must give at least `wanted` tasks, if it has them.
    /// There are none when nothing can match.
    pub fn query(&self, wanted: usize) -> Option<Vec<(String, String)>> {
        let mut query: Vec<(&str, String)> = Vec::new();
        let source = if self.running { "active" } else { "all" };
        query.push(("source", source.to_owned()));
        let limit = if self.is_ours() { MOST } else { wanted };
        query.push(("limit", limit.to_string()));
        query.extend(self.vmid.map(|vmid| ("vmid", vmid.to_string())));
        query.extend(self.since.map(|since| ("since", since.to_string())));
        query.extend(self.until.map(|until| ("until", until.to_string())));
        if self.errors || !self.status.is_empty() {
            // `errors` of Proxmox VE takes the running ones too, and then ignores the states.
            let states = ["ok", "warning", "error", "unknown"].into_iter();
            let states = states.filter(|state| {
                let asked = self.status.is_empty() || self.status.iter().any(|one| one == state);
                asked && !(self.errors && *state == "ok")
            });
            let states: Vec<_> = states.collect();
            if states.is_empty() {
                return None;
            }
            query.push(("statusfilter", states.join(",")));
        }
        let query = query.into_iter();
        Some(
            query
                .map(|(name, value)| (name.to_owned(), value))
                .collect(),
        )
    }

    /// Whether the node gives more than what is asked.
    fn is_ours(&self) -> bool {
        self.running
            || self.errors
            || self.kind.is_some()
            || self.user.is_some()
            || !self.status.is_empty()
    }

    /// What the node cannot choose.
    pub fn keeps(&self, is_running: bool, kind: &str, user: &str) -> bool {
        let part = |wanted: &Option<String>, of: &str| {
            wanted
                .as_ref()
                .is_none_or(|wanted| of.contains(wanted.as_str()))
        };
        let ended = self.errors || !self.status.is_empty();
        (!self.running || is_running)
            && !(ended && is_running)
            && part(&self.kind, kind)
            && part(&self.user, user)
    }
}

/// When a task changed last: nothing while it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct When {
    pub started: i64,
    pub ended: Option<i64>,
}

impl When {
    /// As a node orders them: first those that run, and then from the last one to end.
    fn key(self) -> (bool, i64) {
        (self.ended.is_none(), self.ended.unwrap_or(self.started))
    }
}

/// Puts the lists together from the newest, and takes a page. Each list keeps its order, so
/// more tasks at its end never change the pages before. At the same second the order is by node.
pub fn join<T>(
    lists: Vec<(i64, Vec<T>)>,
    when: impl Fn(&T) -> When,
    start: usize,
    limit: usize,
) -> Vec<(i64, T)> {
    let mut lists: HashMap<_, _> = lists
        .into_iter()
        .map(|(node, list)| (node, list.into_iter().peekable()))
        .collect();
    let mut joined = Vec::new();
    for at in 0..start.saturating_add(limit) {
        let heads = lists.iter_mut().filter_map(|(node, list)| {
            let (is_running, time) = when(list.peek()?).key();
            Some((is_running, time, std::cmp::Reverse(*node)))
        });
        let Some((.., std::cmp::Reverse(node))) = heads.max() else {
            break;
        };
        let next = lists.get_mut(&node).and_then(Iterator::next);
        if at >= start {
            joined.extend(next.map(|task| (node, task)));
        }
    }
    joined
}

#[cfg(test)]
mod tests {
    use super::*;

    type Row = (Option<i64>, &'static str);

    fn joined(lists: &[(i64, &[Row])], start: usize, limit: usize) -> String {
        let lists = lists.iter().map(|(node, list)| (*node, list.to_vec()));
        let when = |(ended, _): &Row| When {
            started: 50,
            ended: *ended,
        };
        let page = join(lists.collect(), when, start, limit);
        page.iter().map(|(_, (_, name))| *name).collect()
    }

    #[test]
    fn newest_comes_first() {
        let one: &[Row] = &[(None, "a"), (Some(9), "b"), (Some(5), "c")];
        let two: &[Row] = &[(Some(9), "x"), (Some(7), "y"), (Some(7), "z")];
        assert_eq!(joined(&[(2, two), (1, one)], 0, 50), "abxyzc");
        assert_eq!(joined(&[(1, one), (2, &[])], 0, 50), "abc");
        assert_eq!(joined(&[], 0, 50), "");
    }

    #[test]
    fn pages_have_no_holes_and_no_doubles() {
        // A node is not always in order, and a later page asks it for more.
        let one: &[Row] = &[
            (Some(9), "a"),
            (Some(3), "b"),
            (Some(8), "c"),
            (Some(2), "d"),
        ];
        let two: &[Row] = &[
            (Some(9), "w"),
            (Some(7), "x"),
            (Some(7), "y"),
            (Some(1), "z"),
        ];
        let all = joined(&[(1, one), (2, two)], 0, 8);
        for size in 1..=8 {
            let pages = (0..8).step_by(size).map(|start| {
                let most = (start + size).min(4);
                joined(&[(1, &one[..most]), (2, &two[..most])], start, size)
            });
            assert_eq!(pages.collect::<String>(), all, "{size}");
        }
    }

    #[test]
    fn errors_are_those_that_ended_badly() {
        let query = |filter: TaskFilter| {
            let query = filter.query(50)?.into_iter();
            Some(
                query
                    .map(|(name, value)| format!("{name}={value}"))
                    .collect::<Vec<_>>()
                    .join("&"),
            )
        };
        assert_eq!(query(TaskFilter::default()).unwrap(), "source=all&limit=50");
        let errors = TaskFilter {
            errors: true,
            ..TaskFilter::default()
        };
        assert!(
            errors.keeps(false, "vzdump", "user@pve!panel")
                && !errors.keeps(true, "vzdump", "user@pve!panel")
        );
        let wanted = "source=all&limit=5000&statusfilter=warning,error,unknown";
        assert_eq!(query(errors.clone()).unwrap(), wanted);
        let nothing = TaskFilter {
            status: vec!["ok".into()],
            ..errors
        };
        assert_eq!(query(nothing), None);
        let running = TaskFilter {
            running: true,
            kind: Some("start".into()),
            ..TaskFilter::default()
        };
        assert!(
            running.keeps(true, "vzstart", "user@pve!panel")
                && !running.keeps(true, "vzstop", "user@pve!panel")
        );
        assert!(!running.keeps(false, "vzstart", "user@pve!panel"));
        let of_user = TaskFilter {
            user: Some("!panel".into()),
            ..TaskFilter::default()
        };
        assert!(of_user.keeps(false, "vzstart", "user@pve!panel"));
        assert!(!of_user.keeps(false, "vzstart", "user@pve"));
        assert_eq!(query(of_user).unwrap(), "source=all&limit=5000");
        assert_eq!(query(running).unwrap(), "source=active&limit=5000");
    }
}
