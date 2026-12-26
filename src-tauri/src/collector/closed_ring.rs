use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

const MAX_CLOSED_CONNS: usize = 300;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveConnItem {
    pub id: String,
    pub app_name: String,
    pub raw_process: String,
    pub icon_cache: Option<String>,
    pub target: String,
    pub rule: String,
    pub exit_node: String,
    pub chain: String,
    pub is_proxy: bool,
    pub protocol: String,
    pub up_rate: u64,
    pub down_rate: u64,
    pub up_bytes: u64,
    pub down_bytes: u64,
    pub start_ts: i64,
    pub closed_ts: Option<i64>,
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

pub struct ClosedRingBuffer {
    queue: VecDeque<LiveConnItem>,
}

impl Default for ClosedRingBuffer {
    fn default() -> Self {
        Self {
            queue: VecDeque::with_capacity(MAX_CLOSED_CONNS),
        }
    }
}

impl ClosedRingBuffer {
    pub fn push(&mut self, item: LiveConnItem) {
        if self.queue.len() >= MAX_CLOSED_CONNS {
            self.queue.pop_back();
        }
        self.queue.push_front(item);
    }

    pub fn iter(&self) -> impl Iterator<Item = &LiveConnItem> {
        self.queue.iter()
    }
}
