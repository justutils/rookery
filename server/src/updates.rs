//! The packages that each node can update. Rookery only reads them.

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::nodes::NodeStore;
use crate::pve::{Package, PveClient, PveError};

const TABLE: &str = "updates";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NodeUpdates {
    pub node_id: i64,
    pub read_at: i64,
    /// When the node last downloaded the lists. Without it, an empty list means little.
    pub checked_at: Option<i64>,
    /// The node lists its updates only to root.
    #[serde(default)]
    pub list_needs_root: bool,
    /// When root last read such a list. Without it, what waits is unknown.
    #[serde(default)]
    pub listed_at: Option<i64>,
    pub packages: Vec<Package>,
    /// The kernel that a reboot would start.
    pub waiting_kernel: Option<String>,
}

/// What every open page needs. The packages are read only by who looks at the list.
#[derive(Serialize)]
pub struct Summary {
    node_id: i64,
    read_at: i64,
    checked_at: Option<i64>,
    list_needs_root: bool,
    listed_at: Option<i64>,
    count: usize,
    waiting_kernel: Option<String>,
}

impl NodeUpdates {
    pub async fn read(
        client: &PveClient,
        node_id: i64,
        name: &str,
        now: i64,
    ) -> Result<NodeUpdates, PveError> {
        let (packages, checked_at, waiting_kernel) = tokio::try_join!(
            async {
                match client.pending_updates(name).await {
                    // Before 9.2.31 it takes a permission that the token must not have.
                    Err(PveError::Forbidden(_)) => Ok(None),
                    answer => answer.map(Some),
                }
            },
            client.last_update_check(name),
            client.waiting_kernel(name),
        )?;
        Ok(NodeUpdates {
            node_id,
            read_at: now,
            checked_at,
            list_needs_root: packages.is_none(),
            listed_at: None,
            packages: packages.unwrap_or_default(),
            waiting_kernel,
        })
    }

    pub fn summary(&self) -> Summary {
        Summary {
            node_id: self.node_id,
            read_at: self.read_at,
            checked_at: self.checked_at,
            list_needs_root: self.list_needs_root,
            listed_at: self.listed_at,
            count: self.packages.len(),
            waiting_kernel: self.waiting_kernel.clone(),
        }
    }
}

impl NodeStore {
    pub async fn saved_updates(&self, id: i64) -> Result<Option<NodeUpdates>> {
        self.load_last(TABLE, id).await
    }

    pub async fn save_updates(&self, id: i64, updates: Option<&NodeUpdates>) -> Result<()> {
        self.save_last(TABLE, id, updates).await
    }
}
