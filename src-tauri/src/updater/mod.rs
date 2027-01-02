//! Application updates are independent of subscriptions and of the WebView.
//! A downloaded app is an in-process capability. Nothing on disk or sent by
//! the client can arm an installation after relaunch.
#[cfg(target_os = "macos")]
mod macos;
mod release;

use crate::{core_manager::storage, macos::tray, state::AppState};
#[cfg(target_os = "macos")]
use macos::Staged;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{atomic::Ordering, Arc},
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, State};
#[cfg(not(target_os = "macos"))]
struct Staged;

type Result<T> = std::result::Result<T, Error>;
const INTERVAL: Duration = Duration::from_secs(6 * 3600);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Error {
    Network,
    Manifest,
    Signature,
    CodeSignature,
    Architecture,
    Space,
    Permission,
    Install,
    Restore,
    Flush,
    Draft,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Phase {
    #[default]
    Idle,
    Checking,
    Downloading,
    #[cfg(target_os = "macos")]
    Verifying,
    Ready,
    Installing,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct History {
    automatic: bool,
    checked_at: Option<i64>,
    available: Option<String>,
    notes: String,
    error: Option<Error>,
    deferred: Option<String>,
    previous: Option<String>,
    pending: Option<String>,
    installed: Option<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    revision: u64,
    current: String,
    supported: bool,
    phase: Phase,
    progress: u64,
    #[serde(flatten)]
    history: History,
}

impl History {
    fn reconcile(&mut self, current: &semver::Version) -> bool {
        let mut changed = self.pending.is_some();
        if let Some(target) = self.pending.take() {
            if target == current.to_string() {
                self.error = None;
                self.deferred = None;
                self.installed = Some(target);
            } else {
                // An interrupted install or a manual rollback. Do not loop.
                self.error = Some(Error::Install);
                self.deferred = Some(target);
                self.automatic = false;
            }
        }
        // The new app might have failed after its setup callback. Remember a
        // subsequent rollback even after the initial install marker cleared.
        if self
            .installed
            .as_deref()
            .and_then(release::stable)
            .is_some_and(|v| v > *current)
        {
            changed = true;
            self.deferred = self.installed.take();
            self.automatic = false;
            self.error = Some(Error::Install);
        }
        if !self
            .available
            .as_deref()
            .and_then(release::stable)
            .is_some_and(|v| v > *current)
        {
            self.available = None;
            self.notes.clear();
        }
        if !self
            .previous
            .as_deref()
            .and_then(release::stable)
            .is_some_and(|v| v < *current)
        {
            self.previous = None;
        }
        changed
    }
}

struct Inner {
    file: PathBuf,
    status: Status,
    epoch: u64,
    job: Option<tauri::async_runtime::JoinHandle<()>>,
    staged: Option<Staged>,
}

struct Updates(Mutex<Inner>);

impl Inner {
    fn publish(&mut self, app: &AppHandle<impl tauri::Runtime>) {
        self.status.revision += 1;
        let _ = app.emit_to("main", "pico://app-update", &self.status);
    }

    fn save(&self) -> Result<()> {
        storage::save(&self.file, &self.status.history).map_err(|_| Error::Permission)
    }

    fn cancel(&mut self) {
        self.epoch += 1;
        if let Some(job) = self.job.take() {
            job.abort();
        }
        self.staged = None;
        self.status.progress = 0;
        self.status.phase = Phase::Idle;
    }

    fn start(&mut self, app: &AppHandle<impl tauri::Runtime>, delay: Duration, download: bool) {
        if self.status.phase != Phase::Idle {
            return;
        }
        self.cancel();
        if delay.is_zero() {
            self.status.phase = Phase::Checking;
            self.status.history.error = None;
            self.publish(app);
        }
        let epoch = self.epoch;
        let handle = app.clone();
        self.job = Some(tauri::async_runtime::spawn(async move {
            run(handle, epoch, delay, download).await;
        }));
    }
}

pub fn init(app: &AppHandle<impl tauri::Runtime>, state: &AppState) {
    let current = &app.package_info().version;
    let file = state.app_data_dir.join("updates.json");
    let mut history: History = storage::check(&file, false)
        .ok()
        .and_then(|_| std::fs::read(&file).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let changed = history.reconcile(current);
    #[cfg(target_os = "macos")]
    let supported = macos::supported(app);
    #[cfg(not(target_os = "macos"))]
    let supported = false;
    history.automatic &= supported;
    let auto = history.automatic;
    let status = Status {
        revision: 0,
        current: current.to_string(),
        supported,
        history,
        phase: Phase::Idle,
        progress: 0,
    };
    app.manage(Updates(Mutex::new(Inner {
        file,
        status,
        epoch: 0,
        job: None,
        staged: None,
    })));
    let updates = app.state::<Updates>();
    let mut inner = updates.0.lock();
    if changed && supported {
        let _ = inner.save();
    }
    if auto {
        inner.start(app, Duration::from_secs(15), false);
    }
}

fn retry(failures: u32) -> Duration {
    Duration::from_secs(300 << failures.saturating_sub(1).min(7)).min(INTERVAL)
}

async fn run(
    app: AppHandle<impl tauri::Runtime>,
    epoch: u64,
    mut delay: Duration,
    mut download: bool,
) {
    let updates = app.state::<Updates>();
    let mut failures = 0;
    loop {
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
            let mut inner = updates.0.lock();
            if inner.epoch != epoch {
                return;
            }
            inner.status.phase = Phase::Checking;
            inner.status.history.error = None;
            inner.status.progress = 0;
            inner.publish(&app);
        }
        let result = check(&app, &updates, epoch, download).await;
        let mut inner = updates.0.lock();
        if inner.epoch != epoch {
            return;
        }
        inner.status.history.checked_at = Some(chrono::Utc::now().timestamp());
        inner.status.phase = Phase::Idle;
        match result {
            Ok(staged) => {
                if staged.is_some() {
                    inner.status.phase = Phase::Ready;
                    inner.staged = staged;
                    inner.status.history.deferred = None;
                }
                failures = 0;
                delay = INTERVAL;
            }
            Err(error) => {
                inner.status.history.error = Some(error);
                failures += 1;
                delay = retry(failures);
            }
        }
        let _ = inner.save();
        inner.publish(&app);
        if inner.staged.is_some() || !inner.status.history.automatic {
            return;
        }
        download = false;
    }
}

async fn check(
    app: &AppHandle<impl tauri::Runtime>,
    updates: &Updates,
    epoch: u64,
    download: bool,
) -> Result<Option<Staged>> {
    let client = release::client()?;
    let bytes = release::fetch(&client, release::MANIFEST, None, |_| {}).await?;
    let release = release::select(&bytes, &app.package_info().version)?;
    {
        let mut inner = updates.0.lock();
        if epoch != inner.epoch {
            return Ok(None);
        }
        let s = &mut inner.status;
        s.history.available = release.as_ref().map(|r| r.version.clone());
        s.history.notes = release
            .as_ref()
            .map(|r| r.notes.clone())
            .unwrap_or_default();
        if !s.supported
            || release.is_none()
            || (!download && (!s.history.automatic || s.history.deferred == s.history.available))
        {
            return Ok(None);
        }
        s.phase = Phase::Downloading;
        inner.publish(app);
    }
    #[cfg(target_os = "macos")]
    {
        let mut last = 0;
        let staged = macos::download(app, &client, release.unwrap(), |received, size| {
            let progress = 100 * received / size;
            if progress == last {
                return;
            }
            last = progress;
            let mut inner = updates.0.lock();
            if epoch != inner.epoch {
                return;
            }
            inner.status.progress = progress;
            if progress == 100 {
                inner.status.phase = Phase::Verifying;
            }
            inner.publish(app);
        })
        .await?;
        Ok(Some(staged))
    }
    #[cfg(not(target_os = "macos"))]
    Ok(None)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    Status,
    Enable,
    Disable,
    Check,
    Download,
    Defer,
    Install,
    Releases,
    Previous,
}

#[tauri::command]
pub async fn app_update(
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    action: Action,
) -> Result<Status> {
    if window.label() != "main" {
        return Err(Error::Permission);
    }
    let updates = app.state::<Updates>();
    let mut inner = updates.0.lock();
    if state.explicit_quit.load(Ordering::SeqCst) || matches!(action, Action::Status) {
        return Ok(inner.status.clone());
    }
    match action {
        Action::Releases | Action::Previous => {
            let url = match action {
                Action::Previous => {
                    let v = inner
                        .status
                        .history
                        .previous
                        .as_deref()
                        .and_then(release::stable)
                        .ok_or(Error::Manifest)?;
                    format!("{}/tag/v{v}", release::RELEASES)
                }
                _ => release::RELEASES.to_owned(),
            };
            #[cfg(target_os = "macos")]
            let opener = "/usr/bin/open";
            #[cfg(target_os = "windows")]
            let opener = "explorer";
            #[cfg(target_os = "linux")]
            let opener = "xdg-open";
            std::process::Command::new(opener)
                .arg(url)
                .spawn()
                .map_err(|_| Error::Permission)?;
        }
        Action::Check => inner.start(&app, Duration::ZERO, false),
        _ if !inner.status.supported => return Err(Error::Permission),
        Action::Enable | Action::Disable | Action::Defer => {
            let previous = inner.status.history.clone();
            if matches!(action, Action::Defer) {
                inner.status.history.deferred = inner.status.history.available.clone();
            } else {
                inner.status.history.automatic = matches!(action, Action::Enable);
            }
            if let Err(e) = inner.save() {
                inner.status.history = previous;
                return Err(e);
            }
            if !matches!(action, Action::Enable) {
                inner.cancel();
            }
            inner.publish(&app);
            if inner.status.history.automatic {
                let delay = if matches!(action, Action::Defer) {
                    INTERVAL
                } else {
                    Duration::ZERO
                };
                inner.start(&app, delay, false);
            }
        }
        Action::Download => inner.start(&app, Duration::ZERO, true),
        Action::Install if inner.staged.is_some() => {
            tray::trigger_update_restart(&app, &state);
        }
        _ => (),
    }
    Ok(inner.status.clone())
}

pub fn begin(app: &AppHandle<impl tauri::Runtime>) -> bool {
    let updates = app.state::<Updates>();
    let mut inner = updates.0.lock();
    if inner.staged.is_none() {
        return false;
    }
    inner.status.phase = Phase::Installing;
    inner.status.history.error = None;
    inner.publish(app);
    true
}

pub fn blocked(app: &AppHandle, error: Error) {
    let updates = app.state::<Updates>();
    let mut inner = updates.0.lock();
    inner.status.phase = Phase::Ready;
    inner.status.history.error = Some(error);
    inner.publish(app);
}

pub async fn finish(app: &AppHandle, installing: bool, failure: Option<Error>) -> Result<()> {
    let updates = app.state::<Updates>();
    let staged = {
        let mut inner = updates.0.lock();
        let staged = inner.staged.take();
        inner.cancel();
        if !installing {
            return Ok(());
        }
        if let Some(error) = failure {
            inner.status.history.error = Some(error);
            inner.status.history.automatic = false;
            let _ = inner.save();
            return Err(error);
        }
        inner.status.history.previous = Some(inner.status.current.clone());
        inner.status.history.pending = inner.status.history.available.clone();
        inner.save()?;
        staged.ok_or(Error::Install)?
    };
    #[cfg(target_os = "macos")]
    {
        let result = tokio::task::spawn_blocking(move || staged.install())
            .await
            .unwrap_or(Err(Error::Install));
        if let Err(error) = result {
            let mut inner = updates.0.lock();
            inner.status.history.pending = None;
            inner.status.history.previous = None;
            inner.status.history.error = Some(error);
            inner.status.history.automatic = false;
            let _ = inner.save();
        }
        result
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = staged;
        Err(Error::Permission)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_is_bounded_and_relaunch_never_rearms_an_interrupted_install() {
        assert_eq!(retry(1), Duration::from_secs(300));
        assert_eq!(retry(2), Duration::from_secs(600));
        assert_eq!(retry(100), INTERVAL);
        let mut pending = History {
            automatic: true,
            available: Some("2.0.0".into()),
            previous: Some("1.9.0".into()),
            pending: Some("2.0.0".into()),
            ..Default::default()
        };
        let mut restarted = pending.clone();
        restarted.reconcile(&release::stable("2.0.0").unwrap());
        assert!(
            restarted.automatic && restarted.pending.is_none() && restarted.available.is_none()
        );
        assert_eq!(restarted.previous.as_deref(), Some("1.9.0"));
        restarted.reconcile(&release::stable("1.9.0").unwrap());
        assert!(!restarted.automatic && restarted.previous.is_none());
        assert_eq!(restarted.deferred.as_deref(), Some("2.0.0"));
        pending.reconcile(&release::stable("1.9.0").unwrap());
        assert!(!pending.automatic && pending.pending.is_none());
        assert_eq!(pending.error, Some(Error::Install));
        assert_eq!(pending.deferred, pending.available);
    }

    #[test]
    fn restoring_a_closed_data_folder_recovers_preferences_and_history() {
        use crate::{config, db};
        let original = tempfile::tempdir().unwrap();
        let backup = tempfile::tempdir().unwrap();
        let settings = config::AppSettings {
            privacy_mode: true,
            favorite_nodes: vec!["Fixture".into()],
            ..Default::default()
        };
        config::persist_settings(original.path(), &settings).unwrap();
        let writer = db::open_writer_connection(&db::default_db_path(original.path())).unwrap();
        writer
            .execute("INSERT INTO meta_kv VALUES ('update_test', 'previous')", [])
            .unwrap();
        drop(writer);
        std::fs::create_dir(backup.path().join("data")).unwrap();
        for file in ["settings.json", "data/local.db"] {
            std::fs::copy(original.path().join(file), backup.path().join(file)).unwrap();
        }
        let restored = config::load_or_init_settings(backup.path()).0;
        assert_eq!(restored, settings);
        let reader = db::open_writer_connection(&db::default_db_path(backup.path())).unwrap();
        let version: String = reader
            .query_row(
                "SELECT value FROM meta_kv WHERE key='update_test'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(version, "previous");
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn isolated_runtime_cannot_arm_install_and_repeated_requests_coalesce() {
        let app = tauri::test::mock_app();
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::new(dir.path().to_owned(), Default::default());
        init(app.handle(), &state);
        let updates = app.state::<Updates>();
        assert!(!begin(app.handle()));
        let mut inner = updates.0.lock();
        assert!(!inner.status.supported && inner.job.is_none());
        inner.start(app.handle(), Duration::from_secs(3600), false);
        inner.status.phase = Phase::Checking;
        let epoch = inner.epoch;
        inner.start(app.handle(), Duration::ZERO, true);
        assert_eq!(inner.epoch, epoch);
        inner.cancel();
        assert!(inner.epoch > epoch && inner.job.is_none() && inner.status.phase == Phase::Idle);
    }
}
