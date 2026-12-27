use crate::collector::closed_ring::{ClosedRingBuffer, ConnViewQuery, LiveConnItem};
use crate::collector::second_ring::SecondRingBuffer;
use crate::config::AppSettings;
use crate::db::coverage::LiveCoverageSnapshot;
use crate::mihomo::client::MihomoRestClient;
use crate::mihomo::models::SubscriptionInfoDto;
use parking_lot::{Mutex, RwLock};
use rustc_hash::{FxHashMap, FxHashSet};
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
    pub system: String,
}

pub struct TrayHandles {
    pub status_item: tauri::menu::MenuItem<tauri::Wry>,
    pub proxy_item: tauri::menu::MenuItem<tauri::Wry>,
    pub direct_item: tauri::menu::MenuItem<tauri::Wry>,
    pub summary_item: tauri::menu::MenuItem<tauri::Wry>,
    pub system_item: tauri::menu::MenuItem<tauri::Wry>,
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

pub const SWITCH_CHECK_TTL_SEC: i64 = 300;
pub const SWITCH_CHECK_MAX_CONNS: usize = 2000;

#[derive(Debug, Clone)]
pub struct ProxySwitchCheck {
    pub id: u64,
    pub group: String,
    pub from_node: Option<String>,
    pub to_node: String,
    pub switched_at: i64,
    pub expires_at: i64,
    pub ws_epoch: u64,
    pub pre_conn_ids: FxHashSet<String>,
    pub pre_total_matched: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchCheckSummaryDto {
    pub id: u64,
    pub group: String,
    pub from_node: Option<String>,
    pub to_node: String,
    pub switched_at: i64,
    pub expires_at: i64,
    pub pre_matched_count: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchCheckReportDto {
    /// "active" | "expired" | "reconnected" | "none"
    pub status: String,
    pub summary: Option<SwitchCheckSummaryDto>,
    pub stale_connections: Vec<LiveConnItem>,
    pub new_connections: Vec<LiveConnItem>,
    pub stale_total_count: usize,
    pub new_total_count: usize,
    pub truncated: bool,
    pub checked_at: i64,
}

impl ProxySwitchCheck {
    pub fn validate_close(
        &self,
        check_id: u64,
        epoch: u64,
        now: i64,
        live: Vec<LiveConnItem>,
        ids: &[String],
    ) -> Result<(), String> {
        if self.id != check_id || self.ws_epoch != epoch || now >= self.expires_at || ids.is_empty()
        {
            return Err("switch_check_invalid".into());
        }
        let report = classify_switch_connections(self, live, now);
        let mut stale: FxHashSet<_> = report.stale_connections.into_iter().map(|c| c.id).collect();
        // Reject the entire selection if any connection disappeared or changed route.
        if ids.iter().any(|id| !stale.remove(id)) {
            return Err("switch_check_invalid".into());
        }
        Ok(())
    }

    pub fn summary(&self) -> SwitchCheckSummaryDto {
        SwitchCheckSummaryDto {
            id: self.id,
            group: self.group.clone(),
            from_node: self.from_node.clone(),
            to_node: self.to_node.clone(),
            switched_at: self.switched_at,
            expires_at: self.expires_at,
            pre_matched_count: self.pre_total_matched,
            truncated: self.truncated,
        }
    }
}

pub fn chain_has_segment(chain: &str, target: &str) -> bool {
    let target = target.trim();
    if target.is_empty() {
        return false;
    }
    chain.split(" > ").any(|seg| seg.trim() == target)
}

pub fn build_proxy_switch_check(
    id: u64,
    group: String,
    from_node: Option<String>,
    to_node: String,
    switched_at: i64,
    ws_epoch: u64,
    pre_snapshot: Vec<LiveConnItem>,
) -> ProxySwitchCheck {
    let mut matched: Vec<LiveConnItem> = pre_snapshot
        .into_iter()
        .filter(|c| chain_has_segment(&c.chain, &group))
        .collect();
    let pre_total_matched = matched.len();
    let truncated = pre_total_matched > SWITCH_CHECK_MAX_CONNS;
    if truncated {
        matched.sort_unstable_by_key(|c| std::cmp::Reverse(c.up_bytes + c.down_bytes));
        matched.truncate(SWITCH_CHECK_MAX_CONNS);
    }
    let pre_conn_ids: FxHashSet<String> = matched.into_iter().map(|c| c.id).collect();
    ProxySwitchCheck {
        id,
        group,
        from_node,
        to_node,
        switched_at,
        expires_at: switched_at + SWITCH_CHECK_TTL_SEC,
        ws_epoch,
        pre_conn_ids,
        pre_total_matched,
        truncated,
    }
}

pub fn classify_switch_connections(
    check: &ProxySwitchCheck,
    live_conns: Vec<LiveConnItem>,
    checked_at: i64,
) -> SwitchCheckReportDto {
    let same_target = check
        .from_node
        .as_deref()
        .is_some_and(|from| from == check.to_node);
    let mut stale = Vec::new();
    let mut newly_observed = Vec::new();

    for conn in live_conns {
        if !chain_has_segment(&conn.chain, &check.group) {
            continue;
        }
        let in_pre = check.pre_conn_ids.contains(&conn.id);
        let routed_to_new = chain_has_segment(&conn.chain, &check.to_node);
        let routed_to_old = check
            .from_node
            .as_deref()
            .is_some_and(|from| chain_has_segment(&conn.chain, from));

        if in_pre {
            if !same_target && (routed_to_old || !routed_to_new) {
                stale.push(conn);
            }
        } else if !same_target
            && ((check.truncated
                && conn.start_ts < check.switched_at
                && (routed_to_old || !routed_to_new))
                || (conn.start_ts <= check.switched_at && routed_to_old && !routed_to_new))
        {
            // Connections missed by the pre-switch snapshot (either due to the 2,000-entry cap or
            // established in the brief window between pre-snapshot and HTTP switch completion)
            // that still route via the old exit rather than the new target are stale, not new.
            stale.push(conn);
        } else {
            newly_observed.push(conn);
        }
    }

    stale.sort_unstable_by_key(|c| std::cmp::Reverse(c.up_bytes + c.down_bytes));
    newly_observed.sort_unstable_by_key(|c| std::cmp::Reverse(c.up_bytes + c.down_bytes));

    let stale_total_count = stale.len();
    let new_total_count = newly_observed.len();
    let live_truncated =
        stale_total_count > SWITCH_CHECK_MAX_CONNS || new_total_count > SWITCH_CHECK_MAX_CONNS;
    if stale.len() > SWITCH_CHECK_MAX_CONNS {
        stale.truncate(SWITCH_CHECK_MAX_CONNS);
    }
    if newly_observed.len() > SWITCH_CHECK_MAX_CONNS {
        newly_observed.truncate(SWITCH_CHECK_MAX_CONNS);
    }

    SwitchCheckReportDto {
        status: "active".to_string(),
        summary: Some(check.summary()),
        stale_connections: stale,
        new_connections: newly_observed,
        stale_total_count,
        new_total_count,
        truncated: check.truncated || live_truncated,
        checked_at,
    }
}

pub struct AppState {
    pub monitor: crate::system_monitor::Monitor,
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
    pub conn_snapshot_req_tx: mpsc::UnboundedSender<oneshot::Sender<Vec<LiveConnItem>>>,
    pub conn_snapshot_req_rx:
        Mutex<Option<mpsc::UnboundedReceiver<oneshot::Sender<Vec<LiveConnItem>>>>>,
    pub ws_session_epoch: AtomicU64,
    pub next_switch_check_id: AtomicU64,
    pub switch_check: RwLock<Option<ProxySwitchCheck>>,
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
        let (conn_snapshot_req_tx, conn_snapshot_req_rx) = mpsc::unbounded_channel();

        Arc::new(Self {
            monitor: Default::default(),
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
            conn_snapshot_req_tx,
            conn_snapshot_req_rx: Mutex::new(Some(conn_snapshot_req_rx)),
            ws_session_epoch: AtomicU64::new(0),
            next_switch_check_id: AtomicU64::new(1),
            switch_check: RwLock::new(None),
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

    pub fn invalidate_switch_check_on_reconnect(&self) {
        self.ws_session_epoch.fetch_add(1, Ordering::AcqRel);
        self.switch_check.write().take();
    }

    /// Captures a one-shot in-memory snapshot of currently tracked active connections
    /// directly from the collector task without retaining active_conns when idle.
    pub async fn request_live_conns_snapshot(
        &self,
        timeout: Duration,
    ) -> Option<Vec<LiveConnItem>> {
        if !self.runtime.read().latest_tick.connected {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        if self.conn_snapshot_req_tx.send(tx).is_err() {
            return None;
        }
        tokio::time::timeout(timeout, rx)
            .await
            .ok()
            .and_then(Result::ok)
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

        let proto_filter = query
            .protocol
            .as_deref()
            .map(str::trim)
            .filter(|s| s.eq_ignore_ascii_case("tcp") || s.eq_ignore_ascii_case("udp"));

        let mut list: Vec<LiveConnItem> = source_iter
            .filter(|item| {
                if query.only_proxy && !item.is_proxy {
                    return false;
                }
                if let Some(proto) = proto_filter {
                    if !item.protocol.eq_ignore_ascii_case(proto) {
                        return false;
                    }
                }
                if !needle.is_empty() {
                    let matched = item.app_name.to_ascii_lowercase().contains(&needle)
                        || item.raw_process.to_ascii_lowercase().contains(&needle)
                        || item.chain.to_ascii_lowercase().contains(&needle)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn make_live_conn(
        id: &str,
        chain: &str,
        exit_node: &str,
        up_bytes: u64,
        down_bytes: u64,
        start_ts: i64,
    ) -> LiveConnItem {
        LiveConnItem {
            id: id.to_string(),
            app_name: "Chrome".to_string(),
            raw_process: "Chrome".to_string(),
            icon_cache: None,
            target: "example.com".to_string(),
            rule: "MATCH".to_string(),
            exit_node: exit_node.to_string(),
            chain: chain.to_string(),
            is_proxy: exit_node != "DIRECT",
            protocol: "TCP".to_string(),
            up_rate: 0,
            down_rate: 0,
            up_bytes,
            down_bytes,
            start_ts,
            closed_ts: None,
        }
    }

    #[test]
    fn switch_close_requires_current_session_and_still_stale_selection() {
        let old = make_live_conn("a", "Group > Old", "Old", 1, 0, 90);
        let new = make_live_conn("b", "Group > New", "New", 1, 0, 101);
        let check = build_proxy_switch_check(
            1,
            "Group".into(),
            Some("Old".into()),
            "New".into(),
            100,
            7,
            vec![old.clone()],
        );
        let validate = |id, epoch, now, ids: &[String]| {
            check.validate_close(id, epoch, now, vec![old.clone(), new.clone()], ids)
        };
        let ids = ["a".to_string()];
        assert!(validate(1, 7, 101, &ids).is_ok());
        assert!(validate(2, 7, 101, &ids).is_err());
        assert!(validate(1, 8, 101, &ids).is_err());
        assert!(validate(1, 7, check.expires_at, &ids).is_err());
        assert!(validate(1, 7, 101, &["a".into(), "b".into()]).is_err());
        assert!(validate(1, 7, 101, &["gone".into()]).is_err());
    }

    #[test]
    fn switch_check_separates_stale_vs_new_and_matches_exact_group_segment() {
        let switched_at = 1_750_000_100;
        let pre = vec![
            make_live_conn(
                "c-old-1",
                "Proxy > HK-01",
                "HK-01",
                100,
                900,
                switched_at - 30,
            ),
            make_live_conn(
                "c-other-grp",
                "Proxy-Alt > HK-01",
                "HK-01",
                500,
                500,
                switched_at - 20,
            ),
            make_live_conn(
                "c-closed",
                "Proxy > HK-01",
                "HK-01",
                10,
                20,
                switched_at - 10,
            ),
        ];

        let check = build_proxy_switch_check(
            1,
            "Proxy".to_string(),
            Some("HK-01".to_string()),
            "JP-02".to_string(),
            switched_at,
            7,
            pre,
        );
        assert_eq!(check.pre_total_matched, 2, "Proxy-Alt must not match Proxy");
        assert!(!check.truncated);
        assert_eq!(check.expires_at, switched_at + SWITCH_CHECK_TTL_SEC);

        let live_after = vec![
            make_live_conn(
                "c-old-1",
                "Proxy > HK-01",
                "HK-01",
                200,
                1800,
                switched_at - 30,
            ),
            make_live_conn(
                "c-new-1",
                "Proxy > JP-02",
                "JP-02",
                50,
                150,
                switched_at + 2,
            ),
            make_live_conn(
                "c-other-grp",
                "Proxy-Alt > HK-01",
                "HK-01",
                500,
                500,
                switched_at - 20,
            ),
        ];
        let report = classify_switch_connections(&check, live_after, switched_at + 5);
        assert_eq!(report.status, "active");
        assert_eq!(report.stale_total_count, 1);
        assert_eq!(report.stale_connections[0].id, "c-old-1");
        assert_eq!(report.new_total_count, 1);
        assert_eq!(report.new_connections[0].id, "c-new-1");
        assert!(!report.truncated);
    }

    #[test]
    fn switch_check_enforces_2000_item_cap_and_marks_truncated() {
        let switched_at = 1_750_000_500;
        let pre: Vec<LiveConnItem> = (0..2100)
            .map(|i| {
                make_live_conn(
                    &format!("c-{i}"),
                    "Proxy > HK-01",
                    "HK-01",
                    0,
                    i as u64,
                    switched_at - 10,
                )
            })
            .collect();

        let check = build_proxy_switch_check(
            2,
            "Proxy".to_string(),
            Some("HK-01".to_string()),
            "SG-01".to_string(),
            switched_at,
            9,
            pre,
        );
        assert!(check.truncated);
        assert_eq!(check.pre_total_matched, 2100);
        assert_eq!(check.pre_conn_ids.len(), SWITCH_CHECK_MAX_CONNS);
        // Heaviest connection (c-2099) is retained while lightest (c-0) is truncated out
        assert!(check.pre_conn_ids.contains("c-2099"));
        assert!(!check.pre_conn_ids.contains("c-0"));
    }

    #[test]
    fn switch_check_marks_pre_switch_window_old_conn_as_stale_without_truncation() {
        let switched_at = 1_750_000_900;
        let check = build_proxy_switch_check(
            3,
            "Proxy".to_string(),
            Some("HK-01".to_string()),
            "JP-02".to_string(),
            switched_at,
            11,
            vec![],
        );
        assert!(!check.truncated);

        let live_after = vec![
            // Created during the pre-snapshot -> HTTP switch window, still on old exit
            make_live_conn(
                "c-window-old",
                "Proxy > HK-01",
                "HK-01",
                10,
                20,
                switched_at,
            ),
            // Created in the same second on the new exit -> genuinely new
            make_live_conn(
                "c-same-sec-new",
                "Proxy > JP-02",
                "JP-02",
                10,
                20,
                switched_at,
            ),
            // Created strictly after switch still on old exit -> keep in new_connections so user sees routing issue
            make_live_conn(
                "c-after-old",
                "Proxy > HK-01",
                "HK-01",
                10,
                20,
                switched_at + 2,
            ),
        ];

        let report = classify_switch_connections(&check, live_after, switched_at + 3);
        assert_eq!(report.stale_total_count, 1);
        assert_eq!(report.stale_connections[0].id, "c-window-old");
        assert_eq!(report.new_total_count, 2);
        let new_ids: Vec<&str> = report
            .new_connections
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        assert!(new_ids.contains(&"c-same-sec-new"));
        assert!(new_ids.contains(&"c-after-old"));
    }
}
