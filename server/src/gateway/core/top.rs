//! The history of many guests, to say which are the busiest.

use std::time::Duration;

use axum::http::{Method, StatusCode};
use futures_util::{StreamExt, stream};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::time::{Instant, timeout_at};

use super::Ask;
use crate::api::ApiError;
use crate::cache::What;
use crate::nodes::Node;
use crate::pve::{GuestId, guest_path};

/// A node answers so many questions at the same time.
const TOGETHER: usize = 4;
const KEPT: Duration = Duration::from_secs(60);
/// What is not read by then is left out.
const PATIENCE: Duration = Duration::from_secs(10);

/// What a guest or a node used at one time. Nothing where its history has a hole.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct Point {
    pub time: i64,
    /// From 0 to 1.
    pub cpu: Option<f64>,
    pub used: Option<f64>,
    pub total: Option<f64>,
}

impl Ask<'_> {
    /// The history of some guests of a node, or of the node itself for `None`. Those without
    /// one are left out. The caller has checked what the token may see.
    pub async fn histories(
        &self,
        node: &Node,
        wanted: Vec<Option<GuestId>>,
        period: &'static str,
    ) -> Vec<(Option<GuestId>, Vec<Point>)> {
        let until = Instant::now() + PATIENCE;
        let read = stream::iter(wanted).map(async |guest| {
            let points = timeout_at(until, self.history(node, guest, period)).await;
            Some((guest, points.ok()??))
        });
        let read = read.buffer_unordered(TOGETHER);
        read.filter_map(std::future::ready).collect().await
    }

    /// The cache has the answer of the node, and never what one token sees.
    async fn history(
        &self,
        node: &Node,
        guest: Option<GuestId>,
        period: &'static str,
    ) -> Option<Vec<Point>> {
        let read = async {
            let base = match guest {
                Some(guest) => guest_path(&node.pve_node, guest),
                None => format!("/nodes/{}", node.pve_node),
            };
            let params = [("timeframe", period), ("cf", "AVERAGE")];
            let params = params.map(|(name, value)| (name.to_owned(), value.to_owned()));
            let path = format!("{base}/rrddata");
            let answer = self.send(node, &Method::GET, &path, &params).await;
            let none = || ApiError::new(StatusCode::BAD_GATEWAY, "no_history", "No history");
            let answer = answer.map_err(|_| none())?;
            let points = answer["data"].as_array().ok_or_else(none)?.iter();
            let points: Vec<_> = points.filter_map(point).collect();
            Ok(serde_json::to_vec(&points).unwrap_or_default().into())
        };
        let key = (node.id, What::Busy(guest, period));
        let bytes = self.state.cache.get(key, KEPT, read).await.ok()?;
        serde_json::from_slice(&bytes).ok()
    }
}

/// A node has other names for its memory.
fn point(value: &Value) -> Option<Point> {
    let number = |names: [&str; 2]| names.into_iter().find_map(|name| value[name].as_f64());
    Some(Point {
        time: value["time"].as_i64()?,
        cpu: number(["cpu", "cpu"]),
        used: number(["mem", "memused"]),
        total: number(["maxmem", "memtotal"]),
    })
}
