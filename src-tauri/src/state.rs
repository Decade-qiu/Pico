use crate::collector::closed_ring::{ClosedRingBuffer, ConnViewQuery, LiveConnItem};
use crate::collector::second_ring::SecondRingBuffer;
use crate::config::AppSettings;
use crate::db::coverage::LiveCoverageSnapshot;
use crate::mihomo::client::MihomoRestClient;
use crate::mihomo::models::SubscriptionInfoDto;
use parking_lot::{Mutex, RwLock};
use rustc_hash::FxHashMap;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::ipc::Channel;
use tokio::sync::{mpsc, oneshot, watch, Notify};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RealtimeWaveTick {
    pub ts: i64,
    pub up_rate: u64,
    pub down_rate: u64,
    pub today_proxy_up: u64,
    pub today_proxy_down: u64,
    pub today_direct_up: u64,
    pub today_direct_down: u64,
    pub active_conns: usize,
    pub core_memory_bytes: u64,
    pub connected: bool,
    pub backend_mode: String,
    pub find_process_off: bool,
}

impl Default for RealtimeWaveTick {
    fn default() -> Self {
        Self {
            ts: 0,
            up_rate: 0,
            down_rate: 0,
            today_proxy_up: 0,
            today_proxy_down: 0,
            today_direct_up: 0,
            today_direct_down: 0,
            active_conns: 0,
            core_memory_bytes: 0,
            connected: false,
            backend_mode: "Rule".to_string(),
            find_process_off: false,
        }
    }
}

pub struct ConnViewSub {
    pub query: ConnViewQuery,
    pub channel: Channel<Vec<LiveConnItem>>,
}

#[derive(Default)]
pub struct LiveRuntimeStore {
    pub latest_tick: RealtimeWaveTick,
    pub active_conns: Vec<LiveConnItem>,
    pub active_conns_fresh: bool,
    pub closed_ring: ClosedRingBuffer,
    pub second_ring: SecondRingBuffer,
    pub app_icons: FxHashMap<u32, String>,
    pub top_live_apps: Vec<(String, u64)>,
}

#[derive(Default)]
pub struct TrayRenderCache {
    pub status: String,
    pub proxy: String,
    pub direct: String,
    pub top_apps: String,
    pub open: String,
    pub proxies: String,
    pub pause: String,
    pub restart: String,
    pub quit: String,
    pub title: Option<String>,
}

pub struct TrayHandles {
    pub status_item: tauri::menu::MenuItem<tauri::Wry>,
    pub proxy_item: tauri::menu::MenuItem<tauri::Wry>,
    pub direct_item: tauri::menu::MenuItem<tauri::Wry>,
    pub top_apps_item: tauri::menu::MenuItem<tauri::Wry>,
    pub open_item: tauri::menu::MenuItem<tauri::Wry>,
    pub proxies_item: tauri::menu::MenuItem<tauri::Wry>,
    pub pause_item: tauri::menu::MenuItem<tauri::Wry>,
    pub restart_item: tauri::menu::MenuItem<tauri::Wry>,
    pub quit_item: tauri::menu::MenuItem<tauri::Wry>,
    pub render_cache: Mutex<TrayRenderCache>,
}

#[derive(Debug, Clone)]
pub struct LiveProfileQuota {
    pub info: SubscriptionInfoDto,
    pub fetched_at: i64,
}

pub struct AppState {
    pub app_data_dir: PathBuf,
    pub db_path: PathBuf,
    pub icons_dir: PathBuf,
    pub settings: RwLock<AppSettings>,
    pub settings_tx: watch::Sender<AppSettings>,
    pub rest_client: MihomoRestClient,
    pub backend_mode: RwLock<String>,
    pub live_profile_quotas: RwLock<FxHashMap<String, LiveProfileQuota>>,
    pub runtime: RwLock<LiveRuntimeStore>,
    pub wave_subs: RwLock<FxHashMap<u64, Channel<RealtimeWaveTick>>>,
    pub conn_subs: RwLock<FxHashMap<u64, ConnViewSub>>,
    pub conn_snapshot_notify: Notify,
    pub flush_req_tx: mpsc::UnboundedSender<Option<oneshot::Sender<()>>>,
    pub flush_req_rx: Mutex<Option<mpsc::UnboundedReceiver<Option<oneshot::Sender<()>>>>>,
    pub accumulator_has_pending: AtomicBool,
    pub accumulator_oldest_bucket_ts: AtomicI64,
    pub live_coverage: RwLock<LiveCoverageSnapshot>,
    pub live_coverage_last_frame_ts: AtomicI64,
    pub next_sub_id: AtomicU64,
    pub icon_cache_epoch: AtomicU64,
    pub paused: AtomicBool,
    pub explicit_quit: AtomicBool,
    pub shutdown_tx: watch::Sender<bool>,
    pub flush_done_tx: watch::Sender<bool>,
    pub tray_handles: RwLock<Option<TrayHandles>>,
}

impl AppState {
    pub fn new(app_data_dir: PathBuf, initial_settings: AppSettings) -> Arc<Self> {
        let db_path = crate::db::default_db_path(&app_data_dir);
        let icons_dir = app_data_dir.join("icons");
        let (settings_tx, _) = watch::channel(initial_settings.clone());
        let (shutdown_tx, _) = watch::channel(false);
        let (flush_done_tx, _) = watch::channel(false);
        let (flush_req_tx, flush_req_rx) = mpsc::unbounded_channel();

        Arc::new(Self {
            app_data_dir,
            db_path,
            icons_dir,
            settings: RwLock::new(initial_settings),
            settings_tx,
            rest_client: MihomoRestClient::new(),
            backend_mode: RwLock::new("Rule".to_string()),
            live_profile_quotas: RwLock::new(FxHashMap::default()),
            runtime: RwLock::new(LiveRuntimeStore::default()),
            wave_subs: RwLock::new(FxHashMap::default()),
            conn_subs: RwLock::new(FxHashMap::default()),
            conn_snapshot_notify: Notify::new(),
            flush_req_tx,
            flush_req_rx: Mutex::new(Some(flush_req_rx)),
            accumulator_has_pending: AtomicBool::new(false),
            accumulator_oldest_bucket_ts: AtomicI64::new(i64::MAX),
            live_coverage: RwLock::new(LiveCoverageSnapshot::default()),
            live_coverage_last_frame_ts: AtomicI64::new(0),
            next_sub_id: AtomicU64::new(1),
            icon_cache_epoch: AtomicU64::new(0),
            paused: AtomicBool::new(false),
            explicit_quit: AtomicBool::new(false),
            shutdown_tx,
            flush_done_tx,
            tray_handles: RwLock::new(None),
        })
    }

    /// Non-blocking signal asking the collector loop to flush buffered minute buckets soon.
    pub fn trigger_flush_async(&self) {
        let _ = self.flush_req_tx.send(None);
    }

    /// Requests an immediate collector flush and waits up to `timeout` for SQLite commit
    /// confirmation before foreground queries open a read snapshot.
    pub async fn request_flush_and_wait(&self, timeout: Duration) {
        let _ = self.request_flush_and_wait_status(timeout).await;
    }

    /// Returns `true` if flushed (or nothing pending), `false` if timed out waiting for flush.
    pub async fn request_flush_and_wait_status(&self, timeout: Duration) -> bool {
        if !self.accumulator_has_pending.load(Ordering::Acquire) {
            return true;
        }
        let (tx, rx) = oneshot::channel();
        if self.flush_req_tx.send(Some(tx)).is_ok() {
            tokio::time::timeout(timeout, rx).await.is_ok()
        } else {
            true
        }
    }

    /// Skips flushing entirely when querying a pure past window that has no dependency on
    /// buffered in-memory minute buckets (`oldest_pending >= query_end_ts`).
    /// Returns `true` if up-to-date (skipped or flushed), `false` if flush timed out.
    pub async fn request_flush_for_query_end(&self, query_end_ts: i64, timeout: Duration) -> bool {
        if !self.accumulator_has_pending.load(Ordering::Acquire) {
            return true;
        }
        let oldest = self.accumulator_oldest_bucket_ts.load(Ordering::Acquire);
        if oldest >= query_end_ts {
            return true;
        }
        self.request_flush_and_wait_status(timeout).await
    }

    pub fn filter_and_sort_conns(&self, query: &ConnViewQuery) -> Vec<LiveConnItem> {
        let rt = self.runtime.read();
        let needle = query.search.trim().to_ascii_lowercase();

        let source_iter: Box<dyn Iterator<Item = &LiveConnItem> + '_> = if query.tab == "closed" {
            Box::new(rt.closed_ring.iter())
        } else {
            Box::new(rt.active_conns.iter())
        };

        let mut list: Vec<LiveConnItem> = source_iter
            .filter(|item| {
                if query.only_proxy && !item.is_proxy {
                    return false;
                }
                if !needle.is_empty() {
                    let matched = item.app_name.to_ascii_lowercase().contains(&needle)
                        || item.target.to_ascii_lowercase().contains(&needle)
                        || item.exit_node.to_ascii_lowercase().contains(&needle)
                        || item.rule.to_ascii_lowercase().contains(&needle);
                    if !matched {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect();

        list.sort_unstable_by(|a, b| {
            let ord = match query.sort_by.as_str() {
                "total" => (a.up_bytes + a.down_bytes).cmp(&(b.up_bytes + b.down_bytes)),
                "time" => a.start_ts.cmp(&b.start_ts),
                _ => (a.up_rate + a.down_rate).cmp(&(b.up_rate + b.down_rate)),
            };
            if query.desc {
                ord.reverse()
            } else {
                ord
            }
        });

        let cap = query.limit.clamp(10, 1000);
        if list.len() > cap {
            list.truncate(cap);
        }
        list
    }
}
