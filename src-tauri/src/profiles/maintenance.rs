use super::*;
use crate::config::Source;
use crate::core_manager::{storage::checked_bytes, Status};
use std::collections::{HashSet, VecDeque};
use std::sync::LazyLock;
use std::time::Instant;
use tokio::sync::watch;

#[derive(Clone, Default, Serialize)]
pub struct ChangeEvent {
    serial: u64,
    uid: Option<String>,
}
pub static CHANGES: LazyLock<watch::Sender<ChangeEvent>> =
    LazyLock::new(|| watch::channel(ChangeEvent::default()).0);
pub(super) fn notify_changed(serial: u64, uid: Option<&str>) {
    CHANGES.send_replace(ChangeEvent {
        serial,
        uid: uid.map(str::to_owned),
    });
}

static JOBS: LazyLock<parking_lot::Mutex<HashSet<PathBuf>>> = LazyLock::new(Default::default);
struct Job(PathBuf);
impl Drop for Job {
    fn drop(&mut self) {
        JOBS.lock().remove(&self.0);
        CHANGES.send_modify(|_| {});
    }
}

pub(super) fn updating(root: &Path, uid: &str) -> bool {
    JOBS.lock().contains(&root.join(uid))
}

// Missing pointers mean the original layout. A revision directory is never
// modified when a different original becomes current.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FileVersions {
    pub baseline: Option<String>,
    pub incoming: Option<String>,
    pub draft: Option<String>,
    companions: Option<String>,
}
impl FileVersions {
    pub(super) fn refs(&self) -> impl Iterator<Item = &String> {
        [
            &self.baseline,
            &self.incoming,
            &self.draft,
            &self.companions,
        ]
        .into_iter()
        .flatten()
    }
}
impl ProfileItem {
    pub(super) fn companion_revision(&self) -> &str {
        self.versions
            .companions
            .as_deref()
            .unwrap_or(&self.revision)
    }
    fn baseline(&self) -> &str {
        self.versions.baseline.as_deref().unwrap_or(&self.revision)
    }
    pub(super) fn edited(&self) -> bool {
        self.kind == ProfileKind::Remote && self.baseline() != self.revision
    }
    fn has_file_edits(&self) -> bool {
        self.edited() || self.versions.draft.is_some()
    }
    pub(super) fn has_conflict(&self) -> bool {
        self.versions.incoming.is_some() && self.has_file_edits()
    }
    pub(super) fn deferred(&self) -> bool {
        self.versions.incoming.is_some() && !self.has_file_edits()
    }
    pub fn version(&self) -> String {
        digest(
            &serde_json::to_vec(&(
                self.revision.as_str(),
                &self.versions,
                &self.companions,
                &self.pico_rules_hash,
                &self.drafts,
                &self.url,
                &self.name,
                self.download,
                self.auto_update,
                self.user_interval_min,
            ))
            .expect("serializable profile"),
        )
    }
    pub fn expect(&self, version: &str) -> Result<()> {
        if self.version() != version {
            return Err("stale".into());
        }
        Ok(())
    }
    pub(super) fn original(&self, root: &Path, revision: &str) -> Result<Vec<u8>> {
        checked_bytes(
            &revision_dir(root, &self.uid, revision).join("original.yaml"),
            revision,
        )
    }
    fn set_revision(&mut self, revision: String, bytes: &[u8]) {
        self.versions
            .companions
            .get_or_insert_with(|| self.revision.clone());
        self.revision = revision;
        (self.nodes, self.rules) = yaml_counts(bytes);
    }
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProfileOptions {
    pub name: Option<String>,
    pub download: Option<DownloadPolicy>,
    pub user_interval_min: Option<u32>,
    pub auto_update: Option<bool>,
}
impl ProfileOptions {
    pub(super) fn apply(self, item: &mut ProfileItem) -> Result<()> {
        if let Some(name) = self.name {
            let name = name.trim();
            if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
                return Err("invalid_name".into());
            }
            item.name = name.into();
        }
        if let Some(policy) = self.download {
            item.download = policy;
        }
        if let Some(min) = self.user_interval_min {
            if min > MAX_USER_INTERVAL_MIN {
                return Err("invalid_interval".into());
            }
            item.user_interval_min = (min > 0).then_some(min);
        }
        if let Some(enabled) = self.auto_update {
            item.auto_update = enabled && item.kind == ProfileKind::Remote;
        }
        schedule_next(item, now_ts());
        Ok(())
    }
}

pub(super) fn canonical_url(raw: &str) -> Result<String> {
    let raw = raw.trim();
    let mut url = url::Url::parse(raw).map_err(|_| "invalid_url")?;
    if !matches!(url.scheme(), "http" | "https")
        || !raw.split_once("://").is_some_and(|(scheme, rest)| {
            scheme.eq_ignore_ascii_case(url.scheme()) && !rest.starts_with('/')
        })
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
        || raw.chars().any(char::is_whitespace)
    {
        return Err("invalid_url".into());
    }
    url.set_fragment(None);
    Ok(url.into())
}

pub(super) fn legacy_url(raw: &str) -> Option<String> {
    if let Ok(url) = canonical_url(raw) {
        return Some(url);
    }
    let wrapper = url::Url::parse(raw).ok()?;
    if matches!(wrapper.scheme(), "http" | "https") {
        return None;
    }
    if !matches!(wrapper.host_str(), Some("install-config" | "install"))
        && !matches!(wrapper.scheme(), "sub" | "pico" | "clash" | "clash-meta")
    {
        return None;
    }
    let (_, inner) = wrapper.query_pairs().find(|(k, _)| k == "url")?;
    canonical_url(&inner).ok()
}

fn check_duplicate(root: &Path, url: &str, copy: bool) -> Result<()> {
    if !copy {
        if let Some(found) = Catalog::load(root)?
            .items
            .iter()
            .find(|i| i.url.as_deref() == Some(url))
        {
            return Err(format!("duplicate:{}", found.uid));
        }
    }
    Ok(())
}

fn insert_remote(
    root: &Path,
    url: String,
    options: ProfileOptions,
    meta: DownloadMeta,
) -> Result<ProfileItem> {
    let name = meta
        .suggested_name
        .clone()
        .unwrap_or_else(|| "Remote".into())
        .chars()
        .take(MAX_NAME_CHARS)
        .collect();
    let mut meta = meta;
    let bytes = std::mem::take(&mut meta.bytes);
    insert_profile(
        root,
        name,
        &bytes,
        ProfileKind::Remote,
        Some(canonical_url(&url)?),
        options.download.unwrap_or_default(),
        Some((meta, options)),
    )
}

pub async fn create_remote(
    state: &AppState,
    raw: &str,
    options: ProfileOptions,
    copy: bool,
    generation: u64,
) -> Result<String> {
    let root = &state.app_data_dir;
    let url = canonical_url(raw)?;
    check_duplicate(root, &url, copy)?;
    let route = resolve_route(
        options.download.unwrap_or_default(),
        state.core.status().port,
    )
    .await?;
    let meta = fetch(&url, route).await?;
    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(generation)?;
    check_duplicate(root, &url, copy)?;
    Ok(insert_remote(root, url, options, meta)?.uid)
}

#[cfg(test)]
pub(super) async fn import_remote(
    root: &Path,
    url: &str,
    download: DownloadPolicy,
    port: Option<u16>,
    name: Option<String>,
) -> Result<ProfileItem> {
    let url = canonical_url(url)?;
    let meta = fetch(&url, resolve_route(download, port).await?).await?;
    insert_remote(
        root,
        url,
        ProfileOptions {
            name,
            download: Some(download),
            ..Default::default()
        },
        meta,
    )
}

async fn download_item(item: &ProfileItem, port: Option<u16>) -> Result<DownloadMeta> {
    if item.kind != ProfileKind::Remote {
        return Err("local_profile".into());
    }
    let url = item.url.as_deref().ok_or("replace_link")?;
    fetch(url, resolve_route(item.download, port).await?).await
}

fn stage_download(
    root: &Path,
    item: &mut ProfileItem,
    meta: DownloadMeta,
    editing: bool,
) -> Result<bool> {
    let revision = digest(&meta.bytes);
    let unchanged = revision == item.baseline();
    apply_meta(item, &meta);
    if unchanged {
        item.versions.incoming = None;
        return Ok(false);
    }
    write_revision(root, &item.uid, &meta.bytes)?;
    // An open editor may contain unsaved text. Keep only the newest download
    // until the user saves, discards, or closes it. An older download by
    // itself is never a reason to block a later one.
    if revision == item.revision {
        // The server caught up with the local file. Any draft is still
        // based on exactly these bytes and can be preserved as-is.
        item.versions.baseline = Some(revision);
        item.versions.incoming = None;
        return Ok(false);
    }
    if editing || item.has_file_edits() {
        item.versions.incoming = Some(revision);
        return Ok(false);
    }
    accept_download(item, revision, &meta.bytes);
    Ok(true)
}

fn accept_download(item: &mut ProfileItem, revision: String, bytes: &[u8]) {
    item.versions.incoming = None;
    item.versions.baseline = Some(revision.clone());
    item.set_revision(revision, bytes);
}

fn record_failure(root: &Path, uid: &str, err: &str, deferred: bool) -> Result<()> {
    let mut catalog = Catalog::load(root)?;
    let item = catalog.get_mut(uid)?;
    if deferred && item.deferred() {
        // Do not replay a rejected version on every scheduler tick.
        item.versions.incoming = None;
    }
    item.last_error = Some(err.into());
    item.next_attempt_at = if item.auto_update && interval_min(item).is_some() {
        Some(now_ts() + 900)
    } else {
        None
    };
    catalog.commit_for(root, Some(uid))
}

#[cfg(test)]
pub(super) async fn update_profile(
    root: &Path,
    uid: &str,
    port: Option<u16>,
) -> Result<(ProfileItem, bool)> {
    let mut catalog = Catalog::load(root)?;
    let item = catalog.get_mut(uid)?;
    let meta = download_item(item, port).await.inspect_err(|e| {
        let _ = record_failure(root, uid, e, false);
    })?;
    let changed = stage_download(root, item, meta, false)?;
    let updated = item.clone();
    catalog.commit_for(root, Some(uid))?;
    Ok((updated, !changed))
}

pub async fn refresh(state: &AppState, uid: &str, generation: u64, scheduled: bool) -> Result<()> {
    let root = &state.app_data_dir;
    let before = Catalog::load(root)?;
    let item = before.get(uid)?;
    if scheduled && (!item.auto_update || item.next_attempt_at.is_none_or(|t| t > now_ts())) {
        return Ok(());
    }
    let key = root.join(uid);
    if !JOBS.lock().insert(key.clone()) {
        return Err("updating".into());
    }
    let _job = Job(key);
    notify_changed(before.serial, Some(uid));
    let meta = download_item(item, state.core.status().port).await;
    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(generation)?;
    let mut catalog = Catalog::load(root)?;
    let latest = catalog.get(uid)?;
    if latest.version() != item.version()
        || before.current != catalog.current
        || (scheduled && latest.next_attempt_at != item.next_attempt_at)
    {
        return Err("stale".into());
    }
    let result = async {
        let editing = editor_open(state, uid);
        let changed = stage_download(root, catalog.get_mut(uid)?, meta?, editing)?;
        commit_download(state, catalog, uid, generation, changed, editing).await
    }
    .await;
    record_result(root, uid, result, false)
}

// Both scheduled and manual refreshes, including a download held by the
// editor, use the same validation, atomic activation and rollback path.
async fn commit_download(
    state: &AppState,
    mut catalog: Catalog,
    uid: &str,
    generation: u64,
    changed: bool,
    editing: bool,
) -> Result<()> {
    let root = &state.app_data_dir;
    let item = catalog.get(uid)?;
    let catch_up = item.runtime_outdated
        && !editing
        && !item.has_file_edits()
        && item.versions.incoming.is_none();
    if !changed && !catch_up {
        return catalog.commit_for(root, Some(uid));
    }
    if !managed(state, &catalog, uid) || !state.core.ready() {
        // An update must never start a stopped core, switch sources or
        // select another subscription. Store the new version for later.
        if catalog.current.as_deref() == Some(uid) {
            catalog.get_mut(uid)?.runtime_outdated = true;
        }
        return catalog.commit_for(root, Some(uid));
    }
    let (candidate, preview) =
        render_candidate(root, catalog, uid, force(state), generation, true).await?;
    if !preview.can_activate {
        return Err(preview.draft.issue.unwrap_or_else(|| {
            if candidate.authorized {
                "invalid_rule"
            } else {
                "script_unauthorized"
            }
            .into()
        }));
    }
    install(state, candidate).await?;
    Ok(())
}

fn record_result(root: &Path, uid: &str, result: Result<()>, deferred: bool) -> Result<()> {
    if let Err(err) = &result {
        if err != "selection_partial" {
            record_failure(root, uid, err, deferred)?;
        }
    }
    result
}

fn editor_open(state: &AppState, uid: &str) -> bool {
    state
        .editing_profile
        .read()
        .as_ref()
        .is_some_and(|(id, _)| id == uid)
}

pub async fn set_editing(state: &AppState, uid: &str, session: &str, editing: bool) -> Result<()> {
    let _guard = state.mode_switch_lock.lock().await;
    if editing {
        Catalog::load(&state.app_data_dir)?.get(uid)?;
        *state.editing_profile.write() = Some((uid.to_owned(), session.to_owned()));
        return Ok(());
    }
    // A late close from a previous instance of this editor must not clear
    // a newer session for the same subscription.
    let closed = state
        .editing_profile
        .write()
        .take_if(|(id, token)| id == uid && token == session);
    if closed.is_some() {
        finish_deferred_locked(state, uid).await?;
    }
    Ok(())
}

pub(super) async fn finish_deferred(state: &AppState, uid: &str) -> Result<()> {
    let _guard = state.mode_switch_lock.lock().await;
    finish_deferred_locked(state, uid).await
}

async fn finish_deferred_locked(state: &AppState, uid: &str) -> Result<()> {
    if editor_open(state, uid) {
        return Ok(());
    }
    let generation = state.core.generation();
    state.expect_core(generation)?;
    let root = &state.app_data_dir;
    let mut catalog = Catalog::load(root)?;
    if !catalog.get(uid)?.deferred() {
        return Ok(());
    }
    let result = async {
        let item = catalog.get_mut(uid)?;
        let revision = item.versions.incoming.take().ok_or("stale")?;
        let bytes = item.original(root, &revision)?;
        accept_download(item, revision, &bytes);
        commit_download(state, catalog, uid, generation, true, false).await
    }
    .await;
    record_result(root, uid, result, true)
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    version: String,
    saved: String,
    baseline: Option<String>,
    incoming: Option<String>,
    draft: Option<String>,
}

fn draft_path(root: &Path, item: &ProfileItem, id: &str) -> PathBuf {
    root.join("profiles")
        .join(&item.uid)
        .join("drafts")
        .join(id)
}
pub fn read_document(root: &Path, uid: &str) -> Result<Document> {
    let catalog = Catalog::load(root)?;
    let item = catalog.get(uid)?;
    let text =
        |id: &str| String::from_utf8(item.original(root, id)?).map_err(|_| String::from("yaml"));
    let draft = item
        .versions
        .draft
        .as_ref()
        .map(|id| {
            String::from_utf8(checked_bytes(&draft_path(root, item, id), id)?)
                .map_err(|_| String::from("yaml"))
        })
        .transpose()?;
    Ok(Document {
        version: item.version(),
        saved: text(&item.revision)?,
        baseline: item.edited().then(|| text(item.baseline())).transpose()?,
        incoming: item.versions.incoming.as_deref().map(text).transpose()?,
        draft,
    })
}

pub fn save_draft(root: &Path, uid: &str, version: &str, body: Option<String>) -> Result<Document> {
    let mut catalog = Catalog::load(root)?;
    let item = catalog.get_mut(uid)?;
    item.expect(version)?;
    item.versions.draft = if let Some(text) = body {
        if text.len() > profile::LIMIT {
            return Err("too_large".into());
        }
        let id = digest(text.as_bytes());
        let path = draft_path(root, item, &id);
        private_dir(path.parent().unwrap())?;
        if path.exists() {
            checked_bytes(&path, &id)?;
        } else {
            atomic(&path, text.as_bytes())?;
        }
        (id != item.revision).then_some(id)
    } else {
        None
    };
    catalog.commit_for(root, Some(uid))?;
    read_document(root, uid)
}

pub fn copy_local(root: &Path, uid: &str, version: &str, body: &str) -> Result<String> {
    let catalog = Catalog::load(root)?;
    let item = catalog.get(uid)?;
    item.expect(version)?;
    let name = format!(
        "{} (2)",
        item.name
            .chars()
            .take(MAX_NAME_CHARS - 4)
            .collect::<String>()
    );
    Ok(import_local_bytes(root, &name, body.as_bytes())?.uid)
}

pub struct Candidate {
    root: PathBuf,
    uid: String,
    token: String,
    generation: u64,
    force: bool,
    created: Instant,
    activate: bool,
    authorized: bool,
    pub(super) draft: Draft,
    pub(super) bytes: Vec<u8>,
    pub(super) catalog: Catalog,
}

static CANDIDATES: Mutex<VecDeque<Candidate>> = Mutex::new(VecDeque::new());
pub(super) fn force(state: &AppState) -> bool {
    state.settings.read().core_find_process_mode != "profile"
}
pub(super) fn managed(state: &AppState, catalog: &Catalog, uid: &str) -> bool {
    state.core.status().source == Source::Managed && catalog.current.as_deref() == Some(uid)
}

pub(super) async fn render_candidate(
    root: &Path,
    catalog: Catalog,
    uid: &str,
    force: bool,
    generation: u64,
    activate: bool,
) -> Result<(Candidate, PreviewRuntime)> {
    let item = catalog.get(uid)?;
    let scripts = collect_scripts(root, item, &catalog)?;
    let authorized = scripts.iter().all(|s| s.authorized);
    let report = render_item_report(
        root,
        item,
        &catalog,
        if authorized {
            ScriptPolicy::Execute
        } else {
            ScriptPolicy::Skip
        },
    )
    .await?;
    // Disjoint runtime identities even for byte-identical YAML and group names.
    let mut bytes = format!(
        "# Pico {} {}\n",
        uid,
        digest(item.url.as_deref().unwrap_or_default().as_bytes())
    )
    .into_bytes();
    bytes.extend(enhance::to_yaml(&report.config)?);
    let draft = profile::preview(&bytes, "local", force)?;
    let token = unique_id();
    let preview = runtime_from_report(item, &report, draft.clone(), scripts, token.clone())?;
    Ok((
        Candidate {
            root: root.into(),
            uid: uid.into(),
            token,
            generation,
            force,
            created: Instant::now(),
            activate,
            authorized,
            draft,
            bytes,
            catalog,
        },
        preview,
    ))
}

fn cache_candidate(candidate: Candidate, preview: PreviewRuntime) -> Result<PreviewRuntime> {
    if preview.can_activate || preview.save_only {
        let mut cache = CANDIDATES.lock().map_err(|_| "storage")?;
        cache.retain(|c| c.created.elapsed() < Duration::from_secs(300));
        while cache.len() >= 8 {
            cache.pop_front();
        }
        cache.push_back(candidate);
    }
    Ok(preview)
}

pub(super) fn take_candidate(
    root: &Path,
    uid: &str,
    token: &str,
    generation: u64,
    force: bool,
) -> Result<Candidate> {
    let mut cache = CANDIDATES.lock().map_err(|_| "storage")?;
    let index = cache
        .iter()
        .position(|c| c.root == root && c.token == token && c.uid == uid)
        .ok_or("stale")?;
    let candidate = cache.remove(index).ok_or("stale")?;
    if candidate.force != force
        || candidate.generation != generation
        || candidate.created.elapsed() >= Duration::from_secs(300)
        || candidate.catalog.serial != Catalog::load(root)?.serial
    {
        return Err("stale".into());
    }
    Ok(candidate)
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileDiff {
    nodes_added: Vec<String>,
    nodes_removed: Vec<String>,
    rules_added: Vec<String>,
    rules_removed: Vec<String>,
    reordered: bool,
}

fn difference(a: &[String], b: &[String]) -> Vec<String> {
    let mut counts = std::collections::HashMap::new();
    for value in b {
        *counts.entry(value).or_insert(0usize) += 1;
    }
    let mut result = Vec::new();
    for value in a {
        let count = counts.entry(value).or_default();
        if *count > 0 {
            *count -= 1;
        } else {
            result.push(value.clone());
        }
    }
    result
}

pub(super) fn diff_from(bytes: &[u8], preview: &PreviewRuntime) -> Result<ProfileDiff> {
    let original = parse(bytes)?;
    let old = enhance::routing_view(original.as_mapping().ok_or("yaml")?);
    let rules_added = difference(&preview.rules, &old.rules);
    let rules_removed = difference(&old.rules, &preview.rules);
    Ok(ProfileDiff {
        nodes_added: difference(&preview.proxies, &old.proxies),
        nodes_removed: difference(&old.proxies, &preview.proxies),
        reordered: rules_added.is_empty() && rules_removed.is_empty() && old.rules != preview.rules,
        rules_added,
        rules_removed,
    })
}

fn active_bytes(root: &Path, id: &str) -> Result<Vec<u8>> {
    checked_bytes(&root.join("profiles").join(id).join("original.yaml"), id)
}

pub fn current_preview(state: &AppState, uid: &str) -> Result<PreviewRuntime> {
    let root = &state.app_data_dir;
    let catalog = Catalog::load(root)?;
    if !managed(state, &catalog, uid) {
        return Err("stale".into());
    }
    let active = Index::load(root)?.active.ok_or("no_version")?;
    let bytes = checked_bytes(
        &crate::core_manager::storage::runtime(&root.join("mihomo"), &active.id),
        &active.yaml_hash,
    )?;
    let document = parse(&bytes)?;
    let config = document.as_mapping().ok_or("yaml")?.clone();
    let valid_targets = enhance::valid_targets(&config);
    let report = RenderReport {
        config,
        valid_targets,
        ..Default::default()
    };
    let mut view = runtime_from_report(
        catalog.get(uid)?,
        &report,
        active.draft,
        vec![],
        String::new(),
    )?;
    view.can_activate = false;
    Ok(view)
}

pub async fn preview_saved(
    root: &Path,
    uid: &str,
    force: bool,
    generation: u64,
) -> Result<PreviewRuntime> {
    let (candidate, mut preview) =
        render_candidate(root, Catalog::load(root)?, uid, force, generation, true).await?;
    if let Some(active) = Index::load(root)?.active {
        if let Ok(bytes) = active_bytes(root, &active.draft.id) {
            preview.diff = Some(diff_from(&bytes, &preview)?);
        }
    }
    cache_candidate(candidate, preview)
}

#[cfg(test)]
pub(super) async fn preview_runtime(root: &Path, uid: &str, force: bool) -> Result<PreviewRuntime> {
    preview_saved(root, uid, force, 0).await
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Change {
    File {
        body: String,
    },
    Replace {
        url: String,
        options: ProfileOptions,
    },
}

pub(super) fn stage_edit(root: &Path, item: &mut ProfileItem, body: &str) -> Result<()> {
    if !profile::clash_mapping(&parse(body.as_bytes())?) {
        return Err("yaml".into());
    }
    let revision = write_revision(root, &item.uid, body.as_bytes())?;
    if item.kind == ProfileKind::Remote {
        item.versions.baseline = Some(
            item.versions
                .incoming
                .take()
                .unwrap_or_else(|| item.baseline().into()),
        );
    }
    item.versions.draft = None;
    item.set_revision(revision, body.as_bytes());
    Ok(())
}

pub async fn preview_change(
    state: &AppState,
    uid: &str,
    version: &str,
    change: Change,
    generation: u64,
) -> Result<PreviewRuntime> {
    let root = &state.app_data_dir;
    let replacement = if let Change::Replace { url, options } = &change {
        let url = canonical_url(url)?;
        let before = Catalog::load(root)?;
        let item = before.get(uid)?;
        item.expect(version)?;
        if item.kind != ProfileKind::Remote {
            return Err("local_profile".into());
        }
        if item.versions.draft.is_some() || item.versions.incoming.is_some() {
            return Err("draft_conflict".into());
        }
        if item.url.as_ref() == Some(&url) {
            return Err("same_source".into());
        }
        let route = resolve_route(
            options.download.unwrap_or(item.download),
            state.core.status().port,
        )
        .await?;
        let meta = fetch(&url, route).await?;
        Some((url, meta))
    } else {
        None
    };
    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(generation)?;
    let mut catalog = Catalog::load(root)?;
    let activate = managed(state, &catalog, uid);
    let original = catalog.get(uid)?;
    original.expect(version)?;
    let previous = original.original(root, &original.revision)?;
    let replacing = replacement.is_some();
    match change {
        Change::File { body } => stage_edit(root, catalog.get_mut(uid)?, &body)?,
        Change::Replace { options, .. } => {
            let (url, meta) = replacement.ok_or("invalid_url")?;
            catalog.grants.retain(|g| g.uid.as_deref() != Some(uid));
            let item = catalog.get_mut(uid)?;
            options.apply(item)?;
            item.url = Some(url);
            item.selected.clear();
            item.quota = None;
            item.server_interval_min = None;
            apply_meta(item, &meta);
            let revision = write_revision(root, uid, &meta.bytes)?;
            item.versions.baseline = Some(revision.clone());
            item.set_revision(revision, &meta.bytes);
        }
    }
    let (mut candidate, mut preview) =
        render_candidate(root, catalog, uid, force(state), generation, activate).await?;
    preview.diff = Some(diff_from(&previous, &preview)?);
    if !candidate.authorized && candidate.draft.issue.is_none() && replacing {
        if candidate.catalog.current.as_deref() == Some(uid) {
            candidate.catalog.get_mut(uid)?.runtime_outdated = true;
        }
        candidate.activate = false;
        preview.save_only = true;
    }
    cache_candidate(candidate, preview)
}

async fn install(state: &AppState, candidate: Candidate) -> Result<Status> {
    if let Some(issue) = candidate.draft.issue {
        return Err(issue);
    }
    let root = &state.app_data_dir;
    let uid = &candidate.uid;
    let mut catalog = candidate.catalog;
    if !candidate.activate {
        catalog.commit_for(root, Some(uid))?;
        return Ok(state.core.status());
    }
    if !candidate.authorized {
        return Err("script_unauthorized".into());
    }
    let id = candidate.draft.id.clone();
    profile::store(root, &candidate.draft, &candidate.bytes)?;
    atomic(
        &root.join("profiles").join(&id).join("catalog_uid"),
        uid.as_bytes(),
    )?;
    catalog.mark_applied(uid, id.clone())?;
    state
        .activate_locked(
            candidate.generation,
            Some(id),
            false,
            None,
            Some((candidate.draft, &mut catalog)),
        )
        .await?;
    restore_selections(state).await?;
    Ok(state.core.status())
}

pub async fn confirm(
    state: &AppState,
    uid: &str,
    token: &str,
    revision: &str,
    generation: u64,
) -> Result<Status> {
    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(generation)?;
    let candidate = take_candidate(&state.app_data_dir, uid, token, generation, force(state))?;
    if candidate.catalog.get(uid)?.revision != revision {
        return Err("stale".into());
    }
    install(state, candidate).await
}

#[cfg(test)]
mod tests {
    use super::*;
    const ORIGINAL: &str = "mode: rule\nproxies: []\nrules: ['MATCH,DIRECT']\n";
    const NEW: &str = "mode: rule\nproxies: []\nrules: ['MATCH,REJECT']\n";
    fn meta(body: &str) -> DownloadMeta {
        DownloadMeta {
            bytes: body.as_bytes().to_vec(),
            server_interval_min: Some(60),
            ..Default::default()
        }
    }
    #[test]
    fn normalized_sources_preserve_paths_and_queries_and_only_upgrade_wrapped_legacy_urls() {
        let url = "https://example.test/sub?a=1";
        assert_eq!(
            canonical_url(" HTTPS://EXAMPLE.TEST:443/sub?a=1#ignored ").unwrap(),
            url
        );
        for raw in [
            "ftp://example.test/sub",
            "http:example.test",
            "https://u:p@example.test",
            "https:///example.test",
            "file:///tmp/example",
            "clash://install-config?url=https%3A%2F%2Fexample.test%2Fsub",
            "sub://install?url=https://example.test/sub",
        ] {
            assert!(canonical_url(raw).is_err());
        }
        let wrapped = "legacy://install-config?url=https%3A%2F%2Fexample.test%2Fsub%3Fa%3D1";
        assert!(canonical_url(wrapped).is_err());
        assert_eq!(legacy_url(wrapped).as_deref(), Some(url));
        assert_eq!(legacy_url("legacy://install-config?url=file:///test"), None);
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let options = ProfileOptions {
            auto_update: Some(false),
            user_interval_min: Some(33),
            name: Some("  demo  ".into()),
            ..Default::default()
        };
        let item = insert_remote(dir, url.into(), options, meta(ORIGINAL)).unwrap();
        assert_eq!(item.name, "demo");
        assert_eq!(item.user_interval_min, Some(33));
        assert!(item.next_attempt_at.is_none());
        assert_eq!(
            check_duplicate(dir, url, false),
            Err(format!("duplicate:{}", item.uid))
        );
        assert!(check_duplicate(dir, url, true).is_ok());
        assert!(check_duplicate(dir, "https://example.test/sub?a=2", false).is_ok());
        let mut old = Catalog::load(dir).unwrap();
        old.get_mut(&item.uid).unwrap().url = Some(wrapped.into());
        old.commit(dir).unwrap();
        let before = fs::read(catalog_path(dir)).unwrap();
        assert_eq!(
            Catalog::load(dir).unwrap().items[0].url.as_deref(),
            Some(url)
        );
        assert_eq!(before, fs::read(catalog_path(dir)).unwrap());
    }

    #[test]
    fn downloads_do_not_consume_drafts_or_overwrite_edits() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let entry = insert_remote(
            dir,
            "https://example.test".into(),
            Default::default(),
            meta(ORIGINAL),
        )
        .unwrap();
        let uid = &entry.uid;
        let version = entry.version();
        save_draft(dir, uid, &version, Some("broken: [".into())).unwrap();
        assert_eq!(
            save_draft(dir, uid, &version, None).err().as_deref(),
            Some("stale")
        );
        let mut catalog = Catalog::load(dir).unwrap();
        let item = catalog.get_mut(uid).unwrap();
        assert!(!stage_download(dir, item, meta(NEW), false).unwrap());
        catalog.commit(dir).unwrap();
        let doc = read_document(dir, uid).unwrap();
        assert_eq!(doc.draft.as_deref(), Some("broken: ["));
        assert_eq!(doc.saved, ORIGINAL);
        assert_eq!(doc.incoming.as_deref(), Some(NEW));
        let item = catalog.get_mut(uid).unwrap();
        assert!(stage_edit(dir, item, "broken: [").is_err());
        let local = format!("{ORIGINAL}# local\n");
        stage_edit(dir, item, &local).unwrap();
        assert!(item.edited());
        assert!(!stage_download(dir, item, meta(NEW), false).unwrap());
        assert!(item.versions.incoming.is_none());
        assert!(!stage_download(dir, item, meta(ORIGINAL), false).unwrap());
        assert_eq!(item.companion_revision(), entry.revision);
        catalog.commit(dir).unwrap();
        let doc = read_document(dir, uid).unwrap();
        assert_eq!(doc.baseline.as_deref(), Some(NEW));
        assert_eq!(doc.incoming.as_deref(), Some(ORIGINAL));
        assert_eq!(doc.saved, local);
        assert!(doc.draft.is_none());
        let item = catalog.get_mut(uid).unwrap();
        stage_edit(dir, item, ORIGINAL).unwrap();
        assert!(!item.edited());
        assert!(!stage_download(dir, item, meta(NEW), true).unwrap());
        assert!(item.versions.incoming.is_some());
    }

    #[tokio::test]
    async fn only_local_file_changes_survive_close_as_a_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let state = AppState::new(root.into(), crate::config::AppSettings::default());
        let entry = insert_remote(
            root,
            "https://example.test".into(),
            Default::default(),
            meta(ORIGINAL),
        )
        .unwrap();
        let uid = &entry.uid;
        set_editing(&state, uid, "editor", true).await.unwrap();
        let mut catalog = Catalog::load(root).unwrap();
        let item = catalog.get_mut(uid).unwrap();
        assert!(!stage_download(root, item, meta(NEW), true).unwrap());
        let version = item.version();
        catalog.commit(root).unwrap();
        save_draft(root, uid, &version, Some("# local edits".into())).unwrap();
        set_editing(&state, uid, "editor", false).await.unwrap();
        tick_updates(&state).await.unwrap();
        let list = Catalog::load(root).unwrap().summaries(root);
        let item = &list.items[0];
        assert!(item.conflict && !item.deferred);
        assert_eq!(item.revision, entry.revision);
        let doc = read_document(root, uid).unwrap();
        assert_eq!(doc.draft.as_deref(), Some("# local edits"));
        assert_eq!(doc.incoming.as_deref(), Some(NEW));
        // Clearing the only draft removes the conflict. This also exercises
        // recovery when an editor was destroyed without a close message.
        save_draft(root, uid, &doc.version, None).unwrap();
        tick_updates(&state).await.unwrap();
        let doc = read_document(root, uid).unwrap();
        assert_eq!(doc.saved, NEW);
        assert!(doc.draft.is_none() && doc.incoming.is_none());
        assert!(Index::load(root).unwrap().active.is_none());
    }

    #[tokio::test]
    async fn editor_release_respects_a_stopped_core_and_preserves_independent_drafts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let state = AppState::new(root.into(), crate::config::AppSettings::default());
        let entry = insert_remote(
            root,
            "https://example.test".into(),
            Default::default(),
            meta(ORIGINAL),
        )
        .unwrap();
        let uid = &entry.uid;
        state.core.update(|s| s.source = Source::Managed);
        let mut catalog = Catalog::load(root).unwrap();
        catalog.current = Some(uid.clone());
        let item = catalog.get_mut(uid).unwrap();
        let draft = write_profile_blob(root, uid, b"mode: direct").unwrap();
        item.drafts.merge = Some(draft.clone());
        stage_download(root, item, meta(NEW), true).unwrap();
        catalog.commit(root).unwrap();
        finish_deferred(&state, uid).await.unwrap();
        let catalog = Catalog::load(root).unwrap();
        let item = catalog.get(uid).unwrap();
        assert_eq!(item.drafts.merge.as_ref(), Some(&draft));
        assert_eq!(item.revision, digest(NEW.as_bytes()));
        assert!(item.runtime_outdated && !item.has_conflict());
        assert!(!state.core.ready());
        assert!(Index::load(root).unwrap().active.is_none());
    }

    #[tokio::test]
    async fn rejected_deferred_download_keeps_previous_revision_and_schedules_retry() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let state = AppState::new(root.into(), crate::config::AppSettings::default());
        let entry = insert_remote(
            root,
            "https://example.test".into(),
            Default::default(),
            meta(ORIGINAL),
        )
        .unwrap();
        let uid = &entry.uid;
        state.core.update(|s| {
            s.source = Source::Managed;
            s.instance = Some("sample".into());
        });
        let mut catalog = Catalog::load(root).unwrap();
        catalog.current = Some(uid.clone());
        let script = b"function main(c) { c.mode = 'rule'; return c; }";
        catalog.global.script_hash = Some(write_global(root, "script.js", script).unwrap());
        stage_download(root, catalog.get_mut(uid).unwrap(), meta(NEW), true).unwrap();
        catalog.commit(root).unwrap();
        let start = now_ts();
        enhance::reset_script_runs();
        assert_eq!(
            finish_deferred(&state, uid).await.unwrap_err(),
            "script_unauthorized"
        );
        assert_eq!(enhance::script_runs(), 0);
        let after = Catalog::load(root).unwrap();
        let item = after.get(uid).unwrap();
        assert_eq!(item.revision, entry.revision);
        assert!(item.versions.incoming.is_none());
        assert!(item.next_attempt_at.unwrap() >= start + 900);
        assert_eq!(item.last_error.as_deref(), Some("script_unauthorized"));
        finish_deferred(&state, uid).await.unwrap();
        assert_eq!(Catalog::load(root).unwrap().serial, after.serial);
    }

    #[tokio::test]
    async fn stale_previews_cannot_commit_metadata_or_replace_another_uid() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let a = import_local_bytes(dir, "same", ORIGINAL.as_bytes()).unwrap();
        let b = import_local_bytes(dir, "same", ORIGINAL.as_bytes()).unwrap();
        let first = preview_saved(dir, &a.uid, true, 7).await.unwrap();
        let second = preview_saved(dir, &b.uid, true, 7).await.unwrap();
        assert_ne!(first.draft.id, second.draft.id);
        assert!(take_candidate(dir, &b.uid, &first.preview_token, 7, true).is_err());
        assert!(take_candidate(dir, &b.uid, &second.preview_token, 8, true).is_err());
        update_meta(dir, &a.uid, Some("renamed".into()), None, None, None).unwrap();
        assert!(take_candidate(dir, &a.uid, &first.preview_token, 7, true).is_err());
        assert!(Index::load(dir).unwrap().draft.is_none());
    }
}
