use crate::collector::closed_ring::{ClosedRingBuffer, ConnViewQuery, LiveConnItem};
use crate::collector::second_ring::SecondRingBuffer;
use crate::config::AppSettings;
use crate::core_manager::Core;
use crate::db::coverage::LiveCoverageSnapshot;
use crate::runtime::host::{noop_host_sink, HostEvent, HostEventSink, StreamSink};
use crate::runtime::panel::PanelState;
use crate::runtime::tray::{build_tray_snapshot, MonitorMenuState};
use crate::sysproxy_mgr::SysProxyManager;
use parking_lot::{Mutex, RwLock};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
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
    pub sink: StreamSink<Vec<LiveConnItem>>,
}

#[derive(Default)]
pub struct LiveRuntimeStore {
    pub latest_tick: RealtimeWaveTick,
    pub active_conns: Arc<Vec<LiveConnItem>>,
    pub active_conns_fresh: bool,
    pub closed_ring: ClosedRingBuffer,
    pub second_ring: SecondRingBuffer,
    pub app_icons: Arc<FxHashMap<u32, String>>,
    pub top_live_apps: Vec<(String, u64)>,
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
        let mut stale: FxHashSet<_> = report
            .stale_connections
            .into_iter()
            .map(|c| c.info.id.to_string())
            .collect();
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
        .filter(|c| chain_has_segment(&c.info.meta.chain_full, &group))
        .collect();
    let pre_total_matched = matched.len();
    let truncated = pre_total_matched > SWITCH_CHECK_MAX_CONNS;
    if truncated {
        matched.sort_unstable_by_key(|c| std::cmp::Reverse(c.up_bytes + c.down_bytes));
        matched.truncate(SWITCH_CHECK_MAX_CONNS);
    }
    let pre_conn_ids: FxHashSet<String> =
        matched.into_iter().map(|c| c.info.id.to_string()).collect();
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
        if !chain_has_segment(&conn.info.meta.chain_full, &check.group) {
            continue;
        }
        let in_pre = check.pre_conn_ids.contains(conn.info.id.as_ref());
        let routed_to_new = chain_has_segment(&conn.info.meta.chain_full, &check.to_node);
        let routed_to_old = check
            .from_node
            .as_deref()
            .is_some_and(|from| chain_has_segment(&conn.info.meta.chain_full, from));

        if in_pre {
            if !same_target && (routed_to_old || !routed_to_new) {
                stale.push(conn);
            }
        } else if !same_target
            && ((check.truncated
                && conn.info.start_ts < check.switched_at
                && (routed_to_old || !routed_to_new))
                || (conn.info.start_ts <= check.switched_at && routed_to_old && !routed_to_new))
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
    pub isolated: bool,
    pub panel: PanelState,
    pub host_events: HostEventSink,
    pub monitor: crate::system_monitor::Monitor,
    pub monitor_menu: RwLock<MonitorMenuState>,
    pub app_data_dir: PathBuf,
    pub db_path: PathBuf,
    pub readers: Arc<crate::db::ReaderPool>,
    pub icons_dir: PathBuf,
    pub settings: RwLock<AppSettings>,
    pub core: Core,
    pub logs: Arc<crate::mihomo::logs::Logs>,
    pub sysproxy: Arc<SysProxyManager>,
    pub backend_mode: RwLock<String>,
    pub backend_mode_epoch: AtomicU64,
    pub editing_profile: RwLock<Option<(String, String)>>,
    pub mode_switch_lock: tokio::sync::Mutex<()>,
    pub runtime: RwLock<LiveRuntimeStore>,
    pub wave_subs: RwLock<FxHashMap<u64, StreamSink<RealtimeWaveTick>>>,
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
    pub last_minute_commit_ts: AtomicI64,
    pub accumulator_has_pending: AtomicBool,
    pub accumulator_oldest_bucket_ts: AtomicI64,
    pub live_coverage: RwLock<LiveCoverageSnapshot>,
    pub live_coverage_last_frame_ts: AtomicI64,
    pub next_sub_id: AtomicU64,
    pub icon_cache_epoch: AtomicU64,
    pub paused: AtomicBool,
    pub explicit_quit: AtomicBool,
    pub collector_started: AtomicBool,
    pub shutdown_tx: watch::Sender<bool>,
    pub flush_done_tx: watch::Sender<bool>,
}

impl AppState {
    pub fn live_snapshot(&self) -> (SecondRingBuffer, Arc<FxHashMap<u32, String>>) {
        let rt = self.runtime.read();
        (rt.second_ring.clone(), rt.app_icons.clone())
    }

    pub fn new(app_data_dir: PathBuf, initial_settings: AppSettings) -> Arc<Self> {
        let isolated = crate::runtime::policy::is_isolated_process();
        Self::new_with_policy(app_data_dir, initial_settings, isolated, noop_host_sink())
    }

    pub fn new_with_policy(
        app_data_dir: PathBuf,
        initial_settings: AppSettings,
        isolated: bool,
        host_events: HostEventSink,
    ) -> Arc<Self> {
        let sysproxy = Arc::new(SysProxyManager::new_with_isolation(
            &app_data_dir,
            &initial_settings,
            isolated,
        ));
        Self::new_inner(
            app_data_dir,
            initial_settings,
            sysproxy,
            isolated,
            host_events,
        )
    }

    #[cfg(test)]
    pub fn new_with_sysproxy_backend(
        app_data_dir: PathBuf,
        initial_settings: AppSettings,
        backend: Arc<dyn crate::sysproxy_mgr::backend::SysProxyBackend>,
    ) -> Arc<Self> {
        let sysproxy = Arc::new(SysProxyManager::with_backend(
            &app_data_dir,
            &initial_settings,
            backend,
        ));
        Self::new_inner(
            app_data_dir,
            initial_settings,
            sysproxy,
            true,
            noop_host_sink(),
        )
    }

    fn new_inner(
        app_data_dir: PathBuf,
        initial_settings: AppSettings,
        sysproxy: Arc<SysProxyManager>,
        isolated: bool,
        host_events: HostEventSink,
    ) -> Arc<Self> {
        let db_path = crate::db::default_db_path(&app_data_dir);
        let icons_dir = app_data_dir.join("icons");
        let core = Core::new_with_isolation(&app_data_dir, &initial_settings, isolated);
        let (shutdown_tx, _) = watch::channel(false);
        let (flush_done_tx, _) = watch::channel(false);
        let (flush_req_tx, flush_req_rx) = mpsc::unbounded_channel();
        let (conn_snapshot_req_tx, conn_snapshot_req_rx) = mpsc::unbounded_channel();

        Arc::new(Self {
            isolated,
            panel: PanelState::default(),
            host_events,
            monitor: Default::default(),
            monitor_menu: RwLock::new(MonitorMenuState::default()),
            app_data_dir,
            readers: crate::db::ReaderPool::new(db_path.clone()),
            db_path,
            icons_dir,
            logs: crate::mihomo::logs::Logs::new(initial_settings.privacy_mode),
            settings: RwLock::new(initial_settings),
            core,
            sysproxy,
            backend_mode: RwLock::new("Rule".to_string()),
            backend_mode_epoch: AtomicU64::new(0),
            editing_profile: Default::default(),
            mode_switch_lock: tokio::sync::Mutex::new(()),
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
            last_minute_commit_ts: AtomicI64::new(0),
            accumulator_has_pending: AtomicBool::new(false),
            accumulator_oldest_bucket_ts: AtomicI64::new(i64::MAX),
            live_coverage: RwLock::new(LiveCoverageSnapshot::default()),
            live_coverage_last_frame_ts: AtomicI64::new(0),
            next_sub_id: AtomicU64::new(1),
            icon_cache_epoch: AtomicU64::new(0),
            paused: AtomicBool::new(false),
            explicit_quit: AtomicBool::new(false),
            collector_started: AtomicBool::new(false),
            shutdown_tx,
            flush_done_tx,
        })
    }

    pub fn emit_host_event(&self, event: HostEvent) {
        (self.host_events)(event);
    }

    pub fn publish_tray_snapshot(&self) {
        if self.settings.read().monitor.mihomo() {
            self.monitor.changed.notify_one();
        }
        let snapshot = build_tray_snapshot(self);
        self.emit_host_event(HostEvent::TraySnapshotUpdated { snapshot });
    }

    pub fn clear_page_streams(&self) {
        let waves: Vec<_> = {
            let mut w = self.wave_subs.write();
            w.drain().map(|(_, sink)| sink).collect()
        };
        for sink in waves {
            sink.close();
        }
        let conns: Vec<_> = {
            let mut c = self.conn_subs.write();
            c.drain().map(|(_, sub)| sub.sink).collect()
        };
        for sink in conns {
            sink.close();
        }
    }

    pub fn invalidate_switch_check_on_reconnect(&self) {
        self.ws_session_epoch.fetch_add(1, Ordering::AcqRel);
        self.switch_check.write().take();
    }

    /// Snapshot lightweight sink clones under read lock, release lock, then dispatch
    /// so no host callback ever executes while holding `wave_subs` lock.
    pub fn dispatch_wave_tick(&self, wave_tick: &RealtimeWaveTick) {
        let sinks: Vec<(u64, StreamSink<RealtimeWaveTick>)> = {
            let subs = self.wave_subs.read();
            if subs.is_empty() {
                return;
            }
            subs.iter().map(|(&id, s)| (id, s.clone())).collect()
        };
        let mut dead = Vec::new();
        for (id, sink) in sinks {
            if sink.send(wave_tick.clone()).is_err() {
                dead.push(id);
            }
        }
        if !dead.is_empty() {
            let mut w = self.wave_subs.write();
            for id in dead {
                if let Some(sink) = w.remove(&id) {
                    sink.close();
                }
            }
        }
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
        self.flush_req_tx.send(Some(tx)).is_ok()
            && matches!(tokio::time::timeout(timeout, rx).await, Ok(Ok(())))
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
        if query.tab == "closed" {
            let recent = rt.closed_ring.clone();
            drop(rt);
            select_connections(recent.iter(), query)
        } else {
            let active = rt.active_conns.clone();
            drop(rt);
            select_connections(active.iter(), query)
        }
    }
}

pub(crate) fn contains_ascii(value: &str, needle: &str) -> bool {
    needle.is_empty()
        || value
            .as_bytes()
            .windows(needle.len())
            .any(|w| w.eq_ignore_ascii_case(needle.as_bytes()))
}

fn select_connections<'a>(
    source: impl Iterator<Item = &'a LiveConnItem>,
    query: &ConnViewQuery,
) -> Vec<LiveConnItem> {
    let needle = query.search.trim();
    let protocol = query
        .protocol
        .as_deref()
        .map(str::trim)
        .filter(|s| s.eq_ignore_ascii_case("tcp") || s.eq_ignore_ascii_case("udp"));
    let mut list: Vec<_> = source
        .filter(|item| {
            let info = &item.info;
            let meta = &info.meta;
            if query.only_proxy && meta.proxy_type != 1
                || protocol.is_some_and(|p| !info.protocol.eq_ignore_ascii_case(p))
            {
                return false;
            }
            needle.is_empty()
                || [
                    &meta.app_name,
                    &info.raw_process,
                    &meta.chain_full,
                    &meta.domain,
                    &meta.exit_node,
                    &meta.rule_full,
                ]
                .iter()
                .any(|s| contains_ascii(s, needle))
        })
        .collect();
    let order = |a: &&LiveConnItem, b: &&LiveConnItem| {
        let ord = match query.sort_by.as_str() {
            "total" => (a.up_bytes + a.down_bytes).cmp(&(b.up_bytes + b.down_bytes)),
            "time" => a.info.start_ts.cmp(&b.info.start_ts),
            _ => (a.up_rate + a.down_rate).cmp(&(b.up_rate + b.down_rate)),
        };
        let ord = if query.desc { ord.reverse() } else { ord };
        ord.then_with(|| b.closed_ts.cmp(&a.closed_ts))
            .then_with(|| a.info.id.cmp(&b.info.id))
    };
    let cap = query.limit.clamp(10, 1000);
    if list.len() > cap {
        list.select_nth_unstable_by(cap, order);
        list.truncate(cap);
    }
    list.sort_unstable_by(order);
    list.into_iter().cloned().collect()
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
            info: Arc::new(crate::collector::closed_ring::ConnIdentity {
                id: id.into(),
                meta: Arc::new(crate::collector::second_ring::SecondMeta {
                    app_name: "Chrome".into(),
                    domain: "example.com".into(),
                    rule_full: "MATCH".into(),
                    exit_node: exit_node.into(),
                    chain_full: chain.into(),
                    proxy_type: u8::from(exit_node != "DIRECT"),
                    ..Default::default()
                }),
                protocol: "TCP".into(),
                raw_process: "Chrome".into(),
                icon_cache: None,
                start_ts,
            }),
            up_rate: 0,
            down_rate: 0,
            up_bytes,
            down_bytes,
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
        assert_eq!(report.stale_connections[0].info.id.as_ref(), "c-old-1");
        assert_eq!(report.new_total_count, 1);
        assert_eq!(report.new_connections[0].info.id.as_ref(), "c-new-1");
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
        assert_eq!(report.stale_connections[0].info.id.as_ref(), "c-window-old");
        assert_eq!(report.new_total_count, 2);
        let new_ids: Vec<&str> = report
            .new_connections
            .iter()
            .map(|c| c.info.id.as_ref())
            .collect();
        assert!(new_ids.contains(&"c-same-sec-new"));
        assert!(new_ids.contains(&"c-after-old"));
    }

    #[test]
    fn select_connections_filters_case_insensitively_and_truncates_top_k() {
        let mut items = Vec::new();
        for i in 0..40u64 {
            let mut item = make_live_conn(
                &format!("c-{i:02}"),
                if i % 2 == 0 {
                    "Proxy > 香港-01"
                } else {
                    "DIRECT"
                },
                if i % 2 == 0 { "香港-01" } else { "DIRECT" },
                i * 10,
                i * 100,
                1_700_000_000 + i as i64,
            );
            item.up_rate = i;
            item.down_rate = i * 5;
            if i == 15 {
                let mut info = (*item.info).clone();
                info.protocol = "UDP".into();
                item.info = Arc::new(info);
            }
            items.push(item);
        }

        // Top-10 proxy items matching UTF-8 exit node sorted by rate descending
        let top = select_connections(
            items.iter(),
            &ConnViewQuery {
                tab: "active".into(),
                only_proxy: true,
                protocol: Some("tcp".into()),
                search: "香港".into(),
                sort_by: "rate".into(),
                desc: true,
                limit: 10,
            },
        );
        assert_eq!(top.len(), 10);
        assert_eq!(top[0].info.id.as_ref(), "c-38");
        assert_eq!(top[9].info.id.as_ref(), "c-20");

        // Case-insensitive ASCII search matches domain & filters protocol
        let udp_only = select_connections(
            items.iter(),
            &ConnViewQuery {
                tab: "active".into(),
                only_proxy: false,
                protocol: Some("UDP".into()),
                search: "ExAmPlE.CoM".into(),
                sort_by: "total".into(),
                desc: true,
                limit: 10,
            },
        );
        assert_eq!(udp_only.len(), 1);
        assert_eq!(udp_only[0].info.id.as_ref(), "c-15");
    }
}
