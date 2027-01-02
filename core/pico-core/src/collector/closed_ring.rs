use super::second_ring::SecondMeta;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Arc;

const MAX_CLOSED_CONNS: usize = 300;

// Static labels are shared between the collector, snapshots and the closed
// ring. Only the rates, totals and closure time change after publication.
#[derive(Debug, Clone)]
pub struct ConnIdentity {
    pub id: Arc<str>,
    pub meta: Arc<SecondMeta>,
    pub raw_process: String,
    pub icon_cache: Option<String>,
    pub protocol: String,
    pub start_ts: i64,
}

#[derive(Debug, Clone)]
pub struct LiveConnItem {
    pub info: Arc<ConnIdentity>,
    pub up_rate: u64,
    pub down_rate: u64,
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub closed_ts: Option<i64>,
}

impl Serialize for LiveConnItem {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let info = &self.info;
        let meta = &info.meta;
        let mut row = serializer.serialize_struct("LiveConnItem", 16)?;
        row.serialize_field("id", info.id.as_ref())?;
        row.serialize_field("appName", &meta.app_name)?;
        row.serialize_field("rawProcess", &info.raw_process)?;
        row.serialize_field("iconCache", &info.icon_cache)?;
        row.serialize_field("target", &meta.domain)?;
        row.serialize_field("rule", &meta.rule_full)?;
        row.serialize_field("exitNode", &meta.exit_node)?;
        row.serialize_field("chain", &meta.chain_full)?;
        row.serialize_field("isProxy", &(meta.proxy_type == 1))?;
        row.serialize_field("protocol", &info.protocol)?;
        row.serialize_field("startTs", &info.start_ts)?;
        row.serialize_field("upRate", &self.up_rate)?;
        row.serialize_field("downRate", &self.down_rate)?;
        row.serialize_field("upBytes", &self.up_bytes)?;
        row.serialize_field("downBytes", &self.down_bytes)?;
        row.serialize_field("closedTs", &self.closed_ts)?;
        row.end()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnViewQuery {
    pub tab: String,
    pub only_proxy: bool,
    #[serde(default)]
    pub protocol: Option<String>,
    pub search: String,
    pub sort_by: String,
    pub desc: bool,
    pub limit: usize,
}

#[derive(Clone)]
pub struct ClosedRingBuffer {
    queue: Arc<VecDeque<LiveConnItem>>,
}

impl Default for ClosedRingBuffer {
    fn default() -> Self {
        Self {
            queue: Arc::new(VecDeque::with_capacity(MAX_CLOSED_CONNS)),
        }
    }
}

impl ClosedRingBuffer {
    pub fn push(&mut self, item: LiveConnItem) {
        let queue = Arc::make_mut(&mut self.queue);
        if queue.len() >= MAX_CLOSED_CONNS {
            queue.pop_back();
        }
        queue.push_front(item);
    }

    pub fn iter(&self) -> impl Iterator<Item = &LiveConnItem> {
        self.queue.iter()
    }
}
