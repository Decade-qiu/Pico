mod download;
mod editor;

use crate::core_manager::digest::digest;
use crate::core_manager::profile::{self, decode_subscription, parse};
use crate::core_manager::storage::{
    atomic, check, init_dirs, private_dir, unique_id, valid_id, Draft, Index,
};
use crate::enhance::{
    self, parse_merge, parse_seq, PicoRule, RenderInput, RenderReport, ScriptPolicy,
};
use crate::mihomo::models::SubscriptionInfoDto;
use crate::state::AppState;
use download::{fetch, resolve_route, DownloadMeta};
pub use editor::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod maintenance;
pub use maintenance::*;
use maintenance::{notify_changed, updating};

pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DownloadPolicy {
    #[default]
    Direct,
    System,
    Pico,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ProfileKind {
    Remote,
    Local,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quota {
    pub upload: u64,
    pub download: u64,
    pub total: u64,
    pub expire: Option<i64>,
}

impl From<SubscriptionInfoDto> for Quota {
    fn from(info: SubscriptionInfoDto) -> Self {
        Self {
            upload: info.upload,
            download: info.download,
            total: info.total,
            expire: info.expire,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionRef {
    pub kind: String,
    pub hash: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct ProfileDrafts {
    pub pico_rules: Option<String>,
    pub rules: Option<String>,
    pub proxies: Option<String>,
    pub groups: Option<String>,
    pub merge: Option<String>,
    pub script: Option<String>,
}

impl ProfileDrafts {
    pub(super) fn refs(&self) -> impl Iterator<Item = &String> {
        [
            &self.pico_rules,
            &self.rules,
            &self.proxies,
            &self.groups,
            &self.merge,
            &self.script,
        ]
        .into_iter()
        .flatten()
    }

    pub fn any(&self) -> bool {
        self.pico_rules.is_some()
            || self.rules.is_some()
            || self.proxies.is_some()
            || self.groups.is_some()
            || self.merge.is_some()
            || self.script.is_some()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct GlobalDrafts {
    pub pico_rules: Option<String>,
    pub merge: Option<String>,
    pub script: Option<String>,
}

impl GlobalDrafts {
    pub(super) fn refs(&self) -> impl Iterator<Item = &String> {
        [&self.pico_rules, &self.merge, &self.script]
            .into_iter()
            .flatten()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileItem {
    pub uid: String,
    pub kind: ProfileKind,
    pub name: String,
    #[serde(default)]
    pub url: Option<String>,
    pub revision: String,
    pub updated_at: i64,
    #[serde(default)]
    pub quota: Option<Quota>,
    #[serde(default)]
    pub download: DownloadPolicy,
    #[serde(default)]
    pub user_interval_min: Option<u32>,
    #[serde(default)]
    pub server_interval_min: Option<u32>,
    #[serde(default = "default_true")]
    pub auto_update: bool,
    #[serde(default)]
    pub next_attempt_at: Option<i64>,
    #[serde(default)]
    pub companions: Vec<CompanionRef>,
    #[serde(default)]
    pub pico_rules_hash: Option<String>,
    #[serde(default)]
    pub drafts: ProfileDrafts,
    #[serde(default)]
    pub selected: BTreeMap<String, String>,
    #[serde(default)]
    pub versions: FileVersions,
    #[serde(default)]
    pub last_error: Option<String>,
    // Only meaningful for the current runtime. Older catalogs also set
    // pendingReview on inactive subscriptions after routine downloads.
    #[serde(default, alias = "pendingReview")]
    pub runtime_outdated: bool,
    #[serde(default)]
    pub nodes: u32,
    #[serde(default)]
    pub rules: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScriptGrant {
    pub scope: String,
    #[serde(default)]
    pub uid: Option<String>,
    pub digest: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptPreview {
    pub scope: String,
    pub digest: String,
    pub body: String,
    pub identity: bool,
    pub authorized: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GlobalItems {
    pub merge_hash: Option<String>,
    pub script_hash: Option<String>,
    pub pico_rules_hash: Option<String>,
    pub pico_rules_count: usize,
    pub drafts: GlobalDrafts,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GlobalSummary {
    pub version: String,
    pub pico_rules_count: usize,
    pub has_merge: bool,
    pub has_script: bool,
    pub script_needs_auth: bool,
    pub has_rules_draft: bool,
    pub has_merge_draft: bool,
    pub has_script_draft: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Materialized {
    pub uid: String,
    pub revision: String,
    pub draft_id: String,
    #[serde(default)]
    pub applied_at: Option<i64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    #[serde(default)]
    schema: u8,
    pub serial: u64,
    #[serde(default)]
    pub current: Option<String>,
    #[serde(default)]
    pub materialized: Option<Materialized>,
    #[serde(default)]
    pub items: Vec<ProfileItem>,
    #[serde(default)]
    pub global: GlobalItems,
    #[serde(default)]
    pub grants: Vec<ScriptGrant>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSummary {
    pub uid: String,
    pub kind: ProfileKind,
    pub name: String,
    pub url_host: Option<String>,
    pub revision: String,
    pub updated_at: i64,
    pub quota: Option<Quota>,
    pub download: DownloadPolicy,
    pub user_interval_min: Option<u32>,
    pub server_interval_min: Option<u32>,
    pub auto_update: bool,
    pub next_attempt_at: Option<i64>,
    pub version: String,
    pub has_draft: bool,
    pub edited: bool,
    pub conflict: bool,
    pub updating: bool,
    pub last_error: Option<String>,
    pub active: bool,
    pub applied_at: Option<i64>,
    pub runtime_outdated: bool,
    pub deferred: bool,
    pub nodes: u32,
    pub rules: u32,
    pub needs_auth: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileList {
    pub serial: u64,
    pub current: Option<String>,
    pub items: Vec<ProfileSummary>,
    pub global_summary: GlobalSummary,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewRuntime {
    pub uid: String,
    pub revision: String,
    pub rules: Vec<String>,
    pub proxies: Vec<String>,
    pub groups: Vec<enhance::GroupView>,
    pub mode: String,
    pub dns: serde_yaml::Value,
    pub hosts: serde_yaml::Value,
    pub draft: crate::core_manager::storage::Draft,
    pub scripts: Vec<ScriptPreview>,
    pub can_activate: bool,
    pub save_only: bool,
    pub diff: Option<ProfileDiff>,
    pub preview_token: String,
    pub overrides: Vec<String>,
    pub rule_diagnostics: Vec<enhance::RuleDiagnostic>,
    pub rule_placements: Vec<enhance::RulePlacement>,
    pub merge_array_replacements: Vec<String>,
    pub affected_groups: Vec<String>,
    pub valid_targets: Vec<String>,
}

pub fn now_ts() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn catalog_path(root: &Path) -> PathBuf {
    root.join("profiles/catalog.json")
}

impl Catalog {
    pub fn load(root: &Path) -> Result<Self> {
        let path = catalog_path(root);
        if !path.try_exists().map_err(|_| "storage")? && !path.is_symlink() {
            return Ok(Self::default());
        }
        check(&path, false)?;
        let mut value: Self = serde_json::from_slice(&fs::read(path).map_err(|_| "storage")?)
            .map_err(|_| "index_invalid")?;
        if value.schema > 1
            || value
                .items
                .iter()
                .any(|item| !valid_id(&item.uid) || !valid_id(&item.revision))
        {
            return Err("index_invalid".into());
        }
        for hash in [
            value.global.merge_hash.as_deref(),
            value.global.script_hash.as_deref(),
            value.global.pico_rules_hash.as_deref(),
        ]
        .into_iter()
        .flatten()
        .chain(value.global.drafts.refs().map(String::as_str))
        {
            if !valid_id(hash) {
                return Err("index_invalid".into());
            }
        }
        for item in &mut value.items {
            if item
                .versions
                .refs()
                .chain(item.drafts.refs())
                .chain(item.pico_rules_hash.iter())
                .chain(item.companions.iter().map(|entry| &entry.hash))
                .any(|id| !valid_id(id))
            {
                return Err("index_invalid".into());
            }
            if value.current.as_deref() != Some(&item.uid) {
                item.runtime_outdated = false;
            } else if value
                .materialized
                .as_ref()
                .is_some_and(|active| active.uid == item.uid && active.revision != item.revision)
            {
                item.runtime_outdated = true;
            }
            if item.versions.draft.as_ref() == Some(&item.revision) {
                item.versions.draft = None;
            }
            if item.kind == ProfileKind::Remote {
                // Only old catalog entries may contain installation wrappers.
                item.url = item.url.as_deref().and_then(legacy_url);
                if item.url.is_none() {
                    item.last_error = Some("replace_link".into());
                    item.next_attempt_at = None;
                }
            }
        }
        Ok(value)
    }

    pub fn commit(&mut self, root: &Path) -> Result<()> {
        self.commit_for(root, None)
    }
    fn commit_for(&mut self, root: &Path, uid: Option<&str>) -> Result<()> {
        init_dirs(root)?;
        let upgrading = self.schema == 0;
        self.schema = 1;
        self.serial = self.serial.checked_add(1).ok_or("index_invalid")?;
        let bytes = serde_json::to_vec_pretty(self).map_err(|_| "storage")?;
        let path = catalog_path(root);
        if upgrading && path.is_file() && !path.with_extension("previous").exists() {
            check(&path, false)?;
            atomic(
                &path.with_extension("previous"),
                &fs::read(&path).map_err(|_| "storage")?,
            )?;
        }
        if let Err(err) = atomic(&path, &bytes) {
            if !fs::read(path).is_ok_and(|disk| disk == bytes) {
                return Err(err);
            }
        }
        notify_changed(self.serial, uid);
        Ok(())
    }

    pub fn get(&self, uid: &str) -> Result<&ProfileItem> {
        self.items
            .iter()
            .find(|item| item.uid == uid)
            .ok_or_else(|| "missing_profile".into())
    }

    pub fn get_mut(&mut self, uid: &str) -> Result<&mut ProfileItem> {
        self.items
            .iter_mut()
            .find(|item| item.uid == uid)
            .ok_or_else(|| "missing_profile".into())
    }
}

fn revision_dir(root: &Path, uid: &str, revision: &str) -> PathBuf {
    root.join("profiles").join(uid).join(revision)
}

fn yaml_counts(bytes: &[u8]) -> (u32, u32) {
    let Ok(value) = parse(bytes) else {
        return (0, 0);
    };
    (
        value["proxies"]
            .as_sequence()
            .map_or(0, |items| items.len() as u32),
        value["rules"]
            .as_sequence()
            .map_or(0, |items| items.len() as u32),
    )
}

pub fn write_revision(root: &Path, uid: &str, original: &[u8]) -> Result<String> {
    parse(original)?;
    let revision = digest(original);
    private_dir(&root.join("profiles").join(uid))?;
    let dir = revision_dir(root, uid, &revision);
    private_dir(&dir)?;
    let path = dir.join("original.yaml");
    if path.exists() {
        let existing = fs::read(&path).map_err(|_| "storage")?;
        if digest(&existing) != revision {
            return Err("modified_file".into());
        }
    } else {
        atomic(&path, original)?;
    }
    Ok(revision)
}

pub(super) fn write_global_blob(root: &Path, name: &str, bytes: &[u8]) -> Result<String> {
    let hash = digest(bytes);
    let dir = root.join("profiles/global").join(&hash);
    private_dir(&root.join("profiles/global"))?;
    private_dir(&dir)?;
    let path = dir.join(name);
    if path.exists() {
        crate::core_manager::storage::checked_bytes(&path, &hash)?;
    } else {
        atomic(&path, bytes)?;
    }
    Ok(hash)
}

#[cfg(test)]
pub fn write_global(root: &Path, name: &str, bytes: &[u8]) -> Result<String> {
    write_global_blob(root, name, bytes)
}

pub(super) fn profile_blob_path(root: &Path, uid: &str, hash: &str) -> PathBuf {
    root.join("profiles").join(uid).join("blobs").join(hash)
}

pub(super) fn write_profile_blob(root: &Path, uid: &str, bytes: &[u8]) -> Result<String> {
    let hash = digest(bytes);
    let dir = root.join("profiles").join(uid).join("blobs");
    private_dir(&root.join("profiles").join(uid))?;
    private_dir(&dir)?;
    let path = dir.join(&hash);
    if path.exists() {
        crate::core_manager::storage::checked_bytes(&path, &hash)?;
    } else {
        atomic(&path, bytes)?;
    }
    Ok(hash)
}

pub(super) fn read_profile_blob(root: &Path, uid: &str, hash: &str) -> Result<Vec<u8>> {
    if !valid_id(hash) {
        return Err("index_invalid".into());
    }
    crate::core_manager::storage::checked_bytes(&profile_blob_path(root, uid, hash), hash)
}

fn read_revision_file(root: &Path, uid: &str, revision: &str, name: &str) -> Result<Vec<u8>> {
    let path = revision_dir(root, uid, revision).join(name);
    check(&path, false)?;
    fs::read(path).map_err(|_| "missing_file".into())
}

fn companion_name(kind: &str) -> &'static str {
    match kind {
        "script" => "script.js",
        "merge" => "merge.yaml",
        "rules" => "rules.yaml",
        "proxies" => "proxies.yaml",
        _ => "groups.yaml",
    }
}

fn interval_min(item: &ProfileItem) -> Option<u32> {
    item.user_interval_min
        .filter(|n| *n > 0)
        .or(item.server_interval_min.filter(|n| *n > 0))
}

fn schedule_next(item: &mut ProfileItem, now: i64) {
    item.next_attempt_at = if item.kind == ProfileKind::Remote && item.auto_update {
        interval_min(item).map(|mins| now + i64::from(mins) * 60)
    } else {
        None
    };
}

fn redact_host(url: &str) -> Option<String> {
    url::Url::parse(url)
        .ok()
        .and_then(|parsed| parsed.host_str().map(str::to_owned))
}

impl Catalog {
    fn mark_applied(&mut self, uid: &str, draft_id: String) -> Result<()> {
        let item = self.get_mut(uid)?;
        item.runtime_outdated = false;
        self.materialized = Some(Materialized {
            uid: uid.to_owned(),
            revision: item.revision.clone(),
            draft_id,
            applied_at: Some(now_ts()),
        });
        self.current = Some(uid.to_owned());
        Ok(())
    }

    pub fn global_version(&self) -> String {
        let item_refs: Vec<(&str, String)> = self
            .items
            .iter()
            .map(|i| (i.uid.as_str(), i.version()))
            .collect();
        digest(
            &serde_json::to_vec(&(&self.global, &self.grants, &self.current, item_refs))
                .expect("serializable global state"),
        )
    }

    pub fn summaries(&self, root: &Path) -> ProfileList {
        let global_script_needs_auth = self
            .global
            .script_hash
            .as_ref()
            .is_some_and(|hash| !self.granted("global", None, hash));
        ProfileList {
            serial: self.serial,
            current: self.current.clone(),
            global_summary: GlobalSummary {
                version: self.global_version(),
                pico_rules_count: self.global.pico_rules_count,
                has_merge: self.global.merge_hash.is_some(),
                has_script: self.global.script_hash.is_some(),
                script_needs_auth: global_script_needs_auth,
                has_rules_draft: self.global.drafts.pico_rules.is_some(),
                has_merge_draft: self.global.drafts.merge.is_some(),
                has_script_draft: self.global.drafts.script.is_some(),
            },
            items: self
                .items
                .iter()
                .map(|item| ProfileSummary {
                    uid: item.uid.clone(),
                    kind: item.kind,
                    name: item.name.clone(),
                    url_host: item.url.as_deref().and_then(redact_host),
                    revision: item.revision.clone(),
                    updated_at: item.updated_at,
                    quota: item.quota.clone(),
                    download: item.download,
                    user_interval_min: item.user_interval_min,
                    server_interval_min: item.server_interval_min,
                    auto_update: item.auto_update,
                    next_attempt_at: item.next_attempt_at,
                    version: item.version(),
                    has_draft: item.versions.draft.is_some() || item.drafts.any(),
                    edited: item.edited(),
                    conflict: item.has_conflict(),
                    deferred: item.deferred(),
                    updating: updating(root, &item.uid),
                    last_error: item.last_error.clone(),
                    active: self.current.as_deref() == Some(item.uid.as_str()),
                    runtime_outdated: self.current.as_ref() == Some(&item.uid)
                        && item.runtime_outdated,
                    applied_at: self
                        .materialized
                        .as_ref()
                        .filter(|m| m.uid == item.uid)
                        .and_then(|m| m.applied_at),
                    nodes: item.nodes,
                    rules: item.rules,
                    needs_auth: scripts_need_auth(item, self),
                })
                .collect(),
        }
    }

    pub(super) fn granted(&self, scope: &str, uid: Option<&str>, digest: &str) -> bool {
        self.grants.iter().any(|grant| {
            grant.scope == scope && grant.digest == digest && grant.uid.as_deref() == uid
        })
    }
}

pub fn migrate_legacy(root: &Path) -> Result<()> {
    let mut catalog = Catalog::load(root)?;
    if catalog_path(root).exists() {
        // The catalog and runtime index have distinct atomic commit points.
        // Rebind after interruption or rollback before scheduling any refresh.
        let index = Index::load(root)?;
        if let Some(active) = index.active {
            if catalog.materialized.as_ref().is_none_or(|m| {
                m.draft_id != active.draft.id || Some(&m.uid) != catalog.current.as_ref()
            }) {
                bind_active(root, &active.draft.id)?;
            }
        } else if catalog.current.is_some() || catalog.materialized.is_some() {
            catalog.current = None;
            catalog.materialized = None;
            catalog.commit(root)?;
        }
        return Ok(());
    }
    let index = Index::load(root)?;
    let mut seen = Vec::new();
    for draft in index
        .draft
        .iter()
        .chain(index.active.iter().map(|v| &v.draft))
        .chain(index.previous.iter().map(|v| &v.draft))
    {
        if seen.iter().any(|id| id == &draft.id) {
            continue;
        }
        seen.push(draft.id.clone());
        let path = root.join("profiles").join(&draft.id).join("original.yaml");
        if !path.is_file() {
            continue;
        }
        let bytes = fs::read(&path).map_err(|_| "missing_file")?;
        if digest(&bytes) != draft.id {
            continue;
        }
        let uid = unique_id();
        let revision = write_revision(root, &uid, &bytes)?;
        if index
            .active
            .as_ref()
            .is_some_and(|active| active.draft.id == draft.id)
        {
            catalog.current = Some(uid.clone());
            catalog.materialized = Some(Materialized {
                uid: uid.clone(),
                revision: revision.clone(),
                draft_id: draft.id.clone(),
                applied_at: None,
            });
        }
        catalog.items.push(ProfileItem {
            uid,
            // The old index retained bytes but no usable download URL.
            kind: ProfileKind::Local,
            name: format!("Imported {}", &draft.id[..8]),
            url: None,
            revision,
            updated_at: now_ts(),
            quota: None,
            download: DownloadPolicy::Direct,
            user_interval_min: None,
            server_interval_min: None,
            auto_update: false,
            next_attempt_at: None,
            companions: vec![],
            pico_rules_hash: None,
            drafts: ProfileDrafts::default(),
            selected: index
                .active
                .iter()
                .chain(index.previous.iter())
                .find(|v| v.draft.id == draft.id)
                .map(|v| v.selected.clone())
                .unwrap_or_default(),
            versions: FileVersions::default(),
            last_error: None,
            runtime_outdated: false,
            nodes: yaml_counts(&bytes).0,
            rules: yaml_counts(&bytes).1,
        });
    }
    // Record completion even on a fresh install. Otherwise the first new
    // Settings draft is mistaken for an old snapshot and loses its file name.
    catalog.commit(root)
}

fn insert_profile(
    root: &Path,
    name: String,
    original: &[u8],
    kind: ProfileKind,
    url: Option<String>,
    download: DownloadPolicy,
    remote: Option<(DownloadMeta, ProfileOptions)>,
) -> Result<ProfileItem> {
    init_dirs(root)?;
    let decoded = decode_subscription(original)?;
    migrate_legacy(root)?;
    let mut catalog = Catalog::load(root)?;
    let uid = unique_id();
    let revision = write_revision(root, &uid, &decoded)?;
    let (nodes, rules) = yaml_counts(&decoded);
    let mut item = ProfileItem {
        uid,
        kind,
        name,
        url,
        revision,
        updated_at: now_ts(),
        quota: None,
        download,
        user_interval_min: None,
        server_interval_min: None,
        auto_update: kind == ProfileKind::Remote,
        next_attempt_at: None,
        companions: vec![],
        pico_rules_hash: None,
        drafts: ProfileDrafts::default(),
        selected: BTreeMap::new(),
        versions: FileVersions::default(),
        last_error: None,
        runtime_outdated: false,
        nodes,
        rules,
    };
    if let Some((meta, options)) = remote {
        options.apply(&mut item)?;
        apply_meta(&mut item, &meta);
    }
    catalog.items.push(item.clone());
    catalog.commit_for(root, Some(&item.uid))?;
    Ok(item)
}

pub fn import_local_bytes(root: &Path, name: &str, original: &[u8]) -> Result<ProfileItem> {
    insert_profile(
        root,
        if name.trim().is_empty() {
            "Local".into()
        } else {
            name.trim().into()
        },
        original,
        ProfileKind::Local,
        None,
        DownloadPolicy::Direct,
        None,
    )
}

/// Mirror a local YAML imported via the legacy Settings page into the Profiles catalog
/// so it appears in the Profiles list and can be tracked when activated.
pub fn sync_legacy_import(root: &Path, name: &str, original: &[u8]) -> Result<()> {
    migrate_legacy(root)?;
    let decoded = decode_subscription(original)?;
    let revision = digest(&decoded);
    let catalog = Catalog::load(root)?;
    if catalog
        .items
        .iter()
        .any(|item| item.kind == ProfileKind::Local && item.revision == revision)
    {
        return Ok(());
    }
    let _ = import_local_bytes(root, name, &decoded)?;
    Ok(())
}

fn apply_meta(item: &mut ProfileItem, meta: &DownloadMeta) {
    if let Some(quota) = meta.quota.clone() {
        item.quota = Some(quota.into());
    }
    // A removed/zero server schedule must not keep an earlier interval alive.
    item.server_interval_min = meta.server_interval_min;
    item.updated_at = now_ts();
    item.last_error = None;
    schedule_next(item, item.updated_at);
}

const MAX_NAME_CHARS: usize = 80;
const MAX_USER_INTERVAL_MIN: u32 = 24 * 30 * 60;

pub fn update_meta(
    root: &Path,
    uid: &str,
    name: Option<String>,
    download: Option<DownloadPolicy>,
    user_interval_min: Option<u32>,
    auto_update: Option<bool>,
) -> Result<ProfileItem> {
    let mut catalog = Catalog::load(root)?;
    let current = catalog.current.as_deref() == Some(uid);
    let global_script = catalog.global.script_hash.is_some();
    let item = catalog.get_mut(uid)?;
    let name_sensitive = global_script
        || item
            .companions
            .iter()
            .any(|c| c.enabled && c.kind == "script");
    if current && name_sensitive && name.as_ref().is_some_and(|n| n.trim() != item.name) {
        item.runtime_outdated = true;
    }
    ProfileOptions {
        name,
        download,
        user_interval_min,
        auto_update,
    }
    .apply(item)?;
    let updated = item.clone();
    catalog.commit_for(root, Some(uid))?;
    Ok(updated)
}

pub fn save_selection(root: &Path, uid: &str, group: &str, node: &str) -> Result<()> {
    let mut catalog = Catalog::load(root)?;
    catalog
        .get_mut(uid)?
        .selected
        .insert(group.to_owned(), node.to_owned());
    catalog.commit_for(root, Some(uid))
}

pub fn delete_profile(root: &Path, uid: &str) -> Result<()> {
    let mut catalog = Catalog::load(root)?;
    if catalog.current.as_deref() == Some(uid) {
        return Err("profile_active".into());
    }
    catalog.get(uid)?;
    catalog
        .grants
        .retain(|grant| grant.uid.as_deref() != Some(uid));
    catalog.items.retain(|item| item.uid != uid);
    if catalog.materialized.as_ref().is_some_and(|m| m.uid == uid) {
        catalog.materialized = None;
    }
    catalog.commit_for(root, Some(uid))?;
    let dir = root.join("profiles").join(uid);
    if dir.is_dir() {
        let _ = fs::remove_dir_all(dir);
    }
    Ok(())
}

pub(super) fn load_companion(
    root: &Path,
    item: &ProfileItem,
    kind: &str,
) -> Result<Option<Vec<u8>>> {
    let entry = item.companions.iter().find(|entry| entry.kind == kind);
    if let Some(entry) = entry {
        if !entry.enabled {
            return Ok(None);
        }
        let blob_path = profile_blob_path(root, &item.uid, &entry.hash);
        if blob_path.exists() {
            return crate::core_manager::storage::checked_bytes(&blob_path, &entry.hash).map(Some);
        }
        let path =
            revision_dir(root, &item.uid, item.companion_revision()).join(companion_name(kind));
        return crate::core_manager::storage::checked_bytes(&path, &entry.hash).map(Some);
    }
    load_optional(root, &item.uid, item.companion_revision(), kind)
}

pub(super) fn load_pico_rules(
    root: &Path,
    uid: Option<&str>,
    hash: Option<&str>,
) -> Result<Vec<PicoRule>> {
    let Some(hash) = hash else {
        return Ok(Vec::new());
    };
    let bytes = match uid {
        Some(uid) => read_profile_blob(root, uid, hash)?,
        None => load_global(root, Some(hash), "pico_rules.json")?.ok_or("missing_file")?,
    };
    serde_json::from_slice(&bytes).map_err(|_| "storage".into())
}

fn load_optional(root: &Path, uid: &str, revision: &str, kind: &str) -> Result<Option<Vec<u8>>> {
    let path = revision_dir(root, uid, revision).join(companion_name(kind));
    if !path.exists() {
        return Ok(None);
    }
    Ok(Some(read_revision_file(
        root,
        uid,
        revision,
        companion_name(kind),
    )?))
}

pub(super) fn load_global(root: &Path, hash: Option<&str>, name: &str) -> Result<Option<Vec<u8>>> {
    let Some(hash) = hash else {
        return Ok(None);
    };
    if !valid_id(hash) {
        return Err("index_invalid".into());
    }
    let path = root.join("profiles/global").join(hash).join(name);
    Ok(Some(crate::core_manager::storage::checked_bytes(
        &path, hash,
    )?))
}

pub(super) fn load_script_text(bytes: Vec<u8>) -> Result<String> {
    String::from_utf8(bytes).map_err(|_| "script".into())
}

pub(super) fn collect_scripts(
    root: &Path,
    item: &ProfileItem,
    catalog: &Catalog,
) -> Result<Vec<ScriptPreview>> {
    let mut scripts = Vec::new();
    if let Some(bytes) = load_global(root, catalog.global.script_hash.as_deref(), "script.js")? {
        let digest = digest(&bytes);
        let body = load_script_text(bytes)?;
        scripts.push(ScriptPreview {
            scope: "global".into(),
            authorized: catalog.granted("global", None, &digest),
            identity: enhance::is_identity(&body),
            digest,
            body,
        });
    }
    if let Some(bytes) = load_companion(root, item, "script")? {
        let digest = digest(&bytes);
        let body = load_script_text(bytes)?;
        scripts.push(ScriptPreview {
            scope: "profile".into(),
            authorized: catalog.granted("profile", Some(&item.uid), &digest),
            identity: enhance::is_identity(&body),
            digest,
            body,
        });
    }
    Ok(scripts)
}

fn scripts_need_auth(item: &ProfileItem, catalog: &Catalog) -> bool {
    catalog
        .global
        .script_hash
        .as_ref()
        .is_some_and(|hash| !catalog.granted("global", None, hash))
        || item.companions.iter().any(|entry| {
            entry.kind == "script"
                && entry.enabled
                && !catalog.granted("profile", Some(&item.uid), &entry.hash)
        })
}

pub(super) async fn render_item_report(
    root: &Path,
    item: &ProfileItem,
    catalog: &Catalog,
    policy: ScriptPolicy,
) -> Result<RenderReport> {
    let original = item.original(root, &item.revision)?;
    let rules = load_companion(root, item, "rules")?
        .map(|bytes| parse_seq(&bytes))
        .transpose()?;
    let proxies = load_companion(root, item, "proxies")?
        .map(|bytes| parse_seq(&bytes))
        .transpose()?;
    let groups = load_companion(root, item, "groups")?
        .map(|bytes| parse_seq(&bytes))
        .transpose()?;
    let merge = load_companion(root, item, "merge")?
        .map(|bytes| parse_merge(&bytes))
        .transpose()?;
    let script = load_companion(root, item, "script")?
        .map(load_script_text)
        .transpose()?;
    let global_merge = load_global(root, catalog.global.merge_hash.as_deref(), "merge.yaml")?
        .map(|bytes| parse_merge(&bytes))
        .transpose()?;
    let global_script = load_global(root, catalog.global.script_hash.as_deref(), "script.js")?
        .map(load_script_text)
        .transpose()?;
    let local_pico_rules = load_pico_rules(root, Some(&item.uid), item.pico_rules_hash.as_deref())?;
    let global_pico_rules = load_pico_rules(root, None, catalog.global.pico_rules_hash.as_deref())?;
    enhance::render_with_report(RenderInput {
        original,
        profile_name: item.name.clone(),
        rules,
        proxies,
        groups,
        global_merge,
        global_script,
        merge,
        script,
        local_pico_rules,
        global_pico_rules,
        dns_override: None,
        enable_builtin: true,
        script_policy: policy,
    })
    .await
}

pub(super) fn runtime_from_report(
    item: &ProfileItem,
    report: &RenderReport,
    draft: Draft,
    scripts: Vec<ScriptPreview>,
    token: String,
) -> Result<PreviewRuntime> {
    let view = enhance::routing_view(&report.config);
    let can_activate = draft.issue.is_none()
        && !report.pico_rules.has_errors()
        && scripts.iter().all(|script| script.authorized);
    Ok(PreviewRuntime {
        uid: item.uid.clone(),
        revision: item.revision.clone(),
        rules: view.rules,
        proxies: view.proxies,
        groups: view.groups,
        mode: view.mode,
        dns: view.dns,
        hosts: view.hosts,
        overrides: draft.overrides.clone(),
        draft,
        scripts,
        can_activate,
        save_only: false,
        diff: None,
        preview_token: token,
        rule_diagnostics: report.pico_rules.diagnostics.clone(),
        rule_placements: report.pico_rules.placements.clone(),
        merge_array_replacements: report.merge_array_replacements.clone(),
        affected_groups: report.affected_groups.clone(),
        valid_targets: report.valid_targets.clone(),
    })
}

pub fn authorize_script(
    root: &Path,
    scope: &str,
    uid: Option<&str>,
    digest_hex: &str,
) -> Result<()> {
    let mut catalog = Catalog::load(root)?;
    if !matches!(scope, "profile" | "global") {
        return Err("script".into());
    }
    let matched = if scope == "global" {
        let saved = load_global(root, catalog.global.script_hash.as_deref(), "script.js")?
            .map(|b| digest(&b));
        let draft = load_global(root, catalog.global.drafts.script.as_deref(), "script.js")?
            .map(|b| digest(&b));
        saved.as_deref() == Some(digest_hex) || draft.as_deref() == Some(digest_hex)
    } else {
        let uid = uid.ok_or("missing_profile")?;
        let item = catalog.get(uid)?.clone();
        let saved = load_companion(root, &item, "script")?.map(|b| digest(&b));
        let draft = item
            .drafts
            .script
            .as_deref()
            .map(|h| read_profile_blob(root, uid, h).map(|b| digest(&b)))
            .transpose()?;
        saved.as_deref() == Some(digest_hex) || draft.as_deref() == Some(digest_hex)
    };
    if !matched {
        return Err("stale".into());
    }
    let grant = ScriptGrant {
        scope: scope.to_owned(),
        uid: if scope == "global" {
            None
        } else {
            uid.map(str::to_owned)
        },
        digest: digest_hex.to_owned(),
    };
    if !catalog.grants.iter().any(|item| item == &grant) {
        catalog.grants.push(grant);
    }
    catalog.commit(root)?;
    Ok(())
}

pub fn revoke_script_authorization(
    root: &Path,
    scope: &str,
    uid: Option<&str>,
    digest_hex: Option<&str>,
) -> Result<()> {
    if !matches!(scope, "profile" | "global") {
        return Err("script".into());
    }
    let mut catalog = Catalog::load(root)?;
    let target_uid = if scope == "global" { None } else { uid };
    if scope == "profile" && target_uid.is_none() {
        return Err("missing_profile".into());
    }
    let before_len = catalog.grants.len();
    catalog.grants.retain(|grant| {
        let same_scope = grant.scope == scope && grant.uid.as_deref() == target_uid;
        let same_digest = digest_hex.is_none_or(|d| d == grant.digest);
        !(same_scope && same_digest)
    });
    if catalog.grants.len() != before_len {
        catalog.commit(root)?;
    }
    Ok(())
}

pub async fn restore_selections(state: &AppState) -> Result<()> {
    let catalog = Catalog::load(&state.app_data_dir)?;
    let Some(uid) = catalog.current.clone() else {
        return Ok(());
    };
    let stored = catalog.get(&uid)?;
    if stored.runtime_outdated {
        return Ok(());
    }
    let selected = stored.selected.clone();
    if selected.is_empty() {
        return Ok(());
    }
    let endpoint = state.core.target()?;
    let mut failed = false;
    for (group, node) in selected {
        failed |= state
            .select_checked(&endpoint, &group, &node)
            .await
            .is_err();
    }
    if failed {
        return Err("selection_partial".into());
    }
    Ok(())
}

/// Reconcile a restored runtime with its owning subscription. Identical
/// downloads are common, so raw YAML is only a match for local snapshots.
pub fn bind_active(root: &Path, draft_id: &str) -> Result<()> {
    let mut catalog = Catalog::load(root)?;
    if let Some(active) = &catalog.materialized {
        if active.draft_id == draft_id && catalog.get(&active.uid).is_ok() {
            if catalog.current.as_ref() != Some(&active.uid) {
                catalog.current = Some(active.uid.clone());
                catalog.commit(root)?;
            }
            return Ok(());
        }
    }
    let marker = root.join("profiles").join(draft_id).join("catalog_uid");
    let owner = if marker.exists() {
        check(&marker, false)?;
        Some(fs::read_to_string(&marker).map_err(|_| "storage")?)
    } else {
        None
    };
    let found = catalog.items.iter_mut().find(|item| match &owner {
        Some(uid) => &item.uid == uid,
        None => item.kind == ProfileKind::Local && item.revision == draft_id,
    });
    if let Some(item) = found {
        // A rollback can restore an earlier rendering of this same UID.
        // Keep saved edits intact until the user explicitly applies them.
        item.runtime_outdated |= owner.is_some();
        catalog.current = Some(item.uid.clone());
        catalog.materialized = Some(Materialized {
            uid: item.uid.clone(),
            revision: item.revision.clone(),
            draft_id: draft_id.to_owned(),
            applied_at: None,
        });
    } else if catalog.current.is_some() || catalog.materialized.is_some() {
        catalog.current = None;
        catalog.materialized = None;
    } else {
        return Ok(());
    }
    catalog.commit(root)
}

pub async fn run_update_loop(state: Arc<AppState>) {
    let mut shutdown = state.shutdown_tx.subscribe();
    loop {
        if *shutdown.borrow() {
            break;
        }
        let should_tick = tokio::select! {
            biased;
            _ = async { let _ = shutdown.wait_for(|&quit| quit).await; } => false,
            _ = tokio::time::sleep(Duration::from_secs(60)) => true,
        };
        if !should_tick || *shutdown.borrow() {
            break;
        }
        let _ = tick_updates(&state).await;
    }
}

async fn tick_updates(state: &AppState) -> Result<()> {
    let root = &state.app_data_dir;
    let catalog = {
        let _guard = state.mode_switch_lock.lock().await;
        migrate_legacy(root)?;
        Catalog::load(root)?
    };
    // WebView destruction or a previous process exit can skip editor cleanup.
    // Finish a verified download even if the server no longer sets a timer.
    for item in catalog.items.iter().filter(|item| item.deferred()) {
        let _ = finish_deferred(state, &item.uid).await;
    }
    let now = now_ts();
    let due: Vec<String> = catalog
        .items
        .iter()
        .filter(|item| {
            item.kind == ProfileKind::Remote
                && item.auto_update
                && item.next_attempt_at.is_some_and(|ts| ts <= now)
        })
        .map(|item| item.uid.clone())
        .collect();
    for uid in due {
        let _ = refresh(state, &uid, state.core.generation(), true).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core_manager::storage::init_dirs;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const SAMPLE: &str = r#"
mode: rule
proxies:
- {name: n1, type: ss, server: 127.0.0.1, port: 1, cipher: aes-128-gcm, password: x}
proxy-groups:
- {name: G, type: select, proxies: [n1]}
rules:
- DOMAIN-SUFFIX,drop.test,REJECT
- DOMAIN-SUFFIX,keep.test,DIRECT
- MATCH,G
"#;

    fn root() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        init_dirs(dir.path()).unwrap();
        dir
    }

    #[test]
    fn old_review_markers_only_describe_the_bound_runtime() {
        let dir = root();
        let root = dir.path();
        let active = import_local_bytes(root, "one", SAMPLE.as_bytes()).unwrap();
        let other = import_local_bytes(root, "two", SAMPLE.as_bytes()).unwrap();
        let mut catalog = Catalog::load(root).unwrap();
        catalog.current = Some(active.uid.clone());
        let mut legacy = serde_json::to_value(&catalog).unwrap();
        for item in legacy["items"].as_array_mut().unwrap() {
            item.as_object_mut().unwrap().remove("runtimeOutdated");
            item["pendingReview"] = true.into();
        }
        atomic(&catalog_path(root), &serde_json::to_vec(&legacy).unwrap()).unwrap();
        let upgraded = Catalog::load(root).unwrap();
        assert!(upgraded.get(&active.uid).unwrap().runtime_outdated);
        assert!(!upgraded.get(&other.uid).unwrap().runtime_outdated);
        let list = serde_json::to_value(upgraded.summaries(root)).unwrap();
        assert!(list["items"][0].get("pendingReview").is_none());
        assert!(list["items"][0]["appliedAt"].is_null());
    }

    #[test]
    fn unknown_catalog_schema_preserves_saved_profiles_during_gc() {
        let dir = root();
        let root = dir.path();
        let item = import_local_bytes(root, "Local", SAMPLE.as_bytes()).unwrap();
        let mut catalog = Catalog::load(root).unwrap();
        catalog.schema = 2;
        atomic(&catalog_path(root), &serde_json::to_vec(&catalog).unwrap()).unwrap();
        assert_eq!(Catalog::load(root).unwrap_err(), "index_invalid");
        Index::load(root).unwrap().gc(root);
        assert_eq!(
            item.original(root, &item.revision).unwrap(),
            SAMPLE.as_bytes()
        );
    }

    #[test]
    fn stores_three_local_profiles_without_activating() {
        let dir = root();
        for name in ["a", "b", "c"] {
            import_local_bytes(dir.path(), name, SAMPLE.as_bytes()).unwrap();
        }
        let catalog = Catalog::load(dir.path()).unwrap();
        assert_eq!(catalog.items.len(), 3);
        assert!(catalog.current.is_none());
        assert!(Index::load(dir.path()).unwrap().draft.is_none());
    }

    #[test]
    fn selections_are_isolated_per_profile() {
        let dir = root();
        let a = import_local_bytes(dir.path(), "a", SAMPLE.as_bytes()).unwrap();
        let b = import_local_bytes(dir.path(), "b", SAMPLE.as_bytes()).unwrap();
        save_selection(dir.path(), &a.uid, "G", "n1").unwrap();
        save_selection(dir.path(), &b.uid, "G", "other").unwrap();
        let catalog = Catalog::load(dir.path()).unwrap();
        assert_eq!(catalog.get(&a.uid).unwrap().selected["G"], "n1");
        assert_eq!(catalog.get(&b.uid).unwrap().selected["G"], "other");
    }

    async fn serve(body: &'static str, hits_proxy: bool) -> (u16, tokio::task::JoinHandle<()>) {
        serve_bytes(body.as_bytes().to_vec(), hits_proxy).await
    }

    async fn serve_bytes(body: Vec<u8>, hits_proxy: bool) -> (u16, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut conn, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0; 2048];
                let _ = conn.read(&mut buf).await;
                let req = String::from_utf8_lossy(&buf);
                if hits_proxy && !req.starts_with("GET http://") && !req.contains("CONNECT") {
                    // still answer; tests only check success/failure of the chosen route
                }
                let mut resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nx-amz-meta-subscription-userinfo: upload=1; download=2; total=3; expire=9\r\nprofile-update-interval: 2\r\ncontent-disposition: attachment; filename=demo.yaml\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                resp.extend_from_slice(&body);
                let _ = conn.write_all(&resp).await;
            }
        });
        (port, task)
    }

    #[tokio::test]
    async fn remote_import_reads_quota_and_interval_without_activating() {
        let dir = root();
        let (port, task) = serve(SAMPLE, false).await;
        let item = import_remote(
            dir.path(),
            &format!("http://127.0.0.1:{port}/sub"),
            DownloadPolicy::Direct,
            None,
            None,
        )
        .await
        .unwrap();
        task.abort();
        assert_eq!(item.name, "demo");
        assert_eq!(item.quota.as_ref().unwrap().total, 3);
        assert_eq!(item.server_interval_min, Some(120));
        assert!(item.next_attempt_at.is_some());
        assert!(Index::load(dir.path()).unwrap().active.is_none());
    }

    #[tokio::test]
    async fn scheduled_update_cannot_apply_a_missing_rule_target() {
        let dir = root();
        let root = dir.path();
        let (port, server) = serve(SAMPLE, false).await;
        let item = import_remote(
            root,
            &format!("http://127.0.0.1:{port}/sub"),
            DownloadPolicy::Direct,
            None,
            None,
        )
        .await
        .unwrap();
        server.abort();
        let state = AppState::new(root.into(), crate::config::AppSettings::default());
        state.core.update(|s| {
            s.source = crate::config::Source::Managed;
            s.instance = Some("sample".into());
        });
        let mut catalog = Catalog::load(root).unwrap();
        catalog.current = Some(item.uid.clone());
        let rules = br#"[{"id":"test","ruleType":"DOMAIN","value":"example.test","target":"G"}]"#;
        catalog.global.pico_rules_hash =
            Some(write_global(root, "pico_rules.json", rules).unwrap());
        let (port, server) = serve("mode: rule\nrules: ['MATCH,DIRECT']\n", false).await;
        let active = catalog.get_mut(&item.uid).unwrap();
        active.url = Some(format!("http://127.0.0.1:{port}/sub"));
        active.runtime_outdated = false;
        active.next_attempt_at = Some(now_ts() - 1);
        catalog.commit(root).unwrap();
        let err = refresh(&state, &item.uid, state.core.generation(), true)
            .await
            .unwrap_err();
        server.abort();
        assert_eq!(err, "invalid_rule");
        let after = Catalog::load(root).unwrap();
        let stored = after.get(&item.uid).unwrap();
        assert_eq!(stored.revision, item.revision);
        assert_eq!(stored.last_error.as_deref(), Some("invalid_rule"));
        assert!(stored.next_attempt_at.unwrap() > now_ts());
        assert!(Index::load(root).unwrap().active.is_none());
    }

    #[tokio::test]
    async fn replacement_requires_fresh_profile_grant_only_after_confirmation() {
        let dir = root();
        let root = dir.path();
        let (port, server) = serve(SAMPLE, false).await;
        let item = import_remote(
            root,
            &format!("http://127.0.0.1:{port}/old"),
            DownloadPolicy::Direct,
            None,
            None,
        )
        .await
        .unwrap();
        let state = AppState::new(root.into(), crate::config::AppSettings::default());
        state
            .core
            .update(|s| s.source = crate::config::Source::Managed);
        let generation = state.core.generation();
        let uid = &item.uid;
        let mut catalog = Catalog::load(root).unwrap();
        catalog.current = Some(uid.clone());
        let hash =
            write_profile_blob(root, uid, b"function main(config) { return config; }").unwrap();
        let original = catalog.get_mut(uid).unwrap();
        original.companions.push(CompanionRef {
            kind: "script".into(),
            hash: hash.clone(),
            enabled: true,
        });
        original.selected.insert("G".into(), "n1".into());
        let version = original.version();
        catalog.commit(root).unwrap();
        authorize_script(root, "profile", Some(uid), &hash).unwrap();
        let url = format!("http://127.0.0.1:{port}/new");
        let preview = preview_change(
            &state,
            uid,
            &version,
            Change::Replace {
                url: url.clone(),
                options: ProfileOptions::default(),
            },
            generation,
        )
        .await
        .unwrap();
        server.abort();
        assert!(!preview.can_activate && preview.save_only);
        let before = Catalog::load(root).unwrap();
        assert_eq!(before.get(uid).unwrap().url, item.url);
        assert!(before.granted("profile", Some(uid), &hash));
        confirm(
            &state,
            uid,
            &preview.preview_token,
            &preview.revision,
            generation,
        )
        .await
        .unwrap();
        let after = Catalog::load(root).unwrap();
        let replaced = after.get(uid).unwrap();
        assert_eq!(replaced.url.as_ref(), Some(&url));
        assert!(replaced.selected.is_empty() && replaced.runtime_outdated);
        assert!(scripts_need_auth(replaced, &after));
        assert!(Index::load(root).unwrap().active.is_none());
    }

    #[tokio::test]
    async fn forced_pico_proxy_failure_keeps_previous_revision() {
        let dir = root();
        let item = import_local_bytes(dir.path(), "keep", SAMPLE.as_bytes()).unwrap();
        let mut catalog = Catalog::load(dir.path()).unwrap();
        {
            let stored = catalog.get_mut(&item.uid).unwrap();
            stored.kind = ProfileKind::Remote;
            stored.url = Some("http://127.0.0.1:9/sub".into());
            stored.download = DownloadPolicy::Pico;
        }
        catalog.commit(dir.path()).unwrap();
        let err = update_profile(dir.path(), &item.uid, None)
            .await
            .unwrap_err();
        assert_eq!(err, "pico_proxy_unavailable");
        let catalog = Catalog::load(dir.path()).unwrap();
        assert_eq!(catalog.get(&item.uid).unwrap().revision, item.revision);
        assert_eq!(
            catalog.get(&item.uid).unwrap().last_error.as_deref(),
            Some("pico_proxy_unavailable")
        );
    }

    #[tokio::test]
    async fn unchanged_update_only_refreshes_quota() {
        let dir = root();
        let (port, task) = serve(SAMPLE, false).await;
        let item = import_remote(
            dir.path(),
            &format!("http://127.0.0.1:{port}/sub"),
            DownloadPolicy::Direct,
            None,
            Some("keep-name".into()),
        )
        .await
        .unwrap();
        let (updated, unchanged) = update_profile(dir.path(), &item.uid, None).await.unwrap();
        task.abort();
        assert!(unchanged);
        assert_eq!(updated.revision, item.revision);
        assert_eq!(updated.name, "keep-name");
        assert_eq!(updated.quota.unwrap().download, 2);
    }

    #[tokio::test]
    async fn render_replays_companions_and_global_script() {
        let dir = root();
        let item = import_local_bytes(dir.path(), "demo", SAMPLE.as_bytes()).unwrap();
        let rules = b"prepend: []\nappend: []\ndelete:\n- DOMAIN-SUFFIX,drop.test,REJECT\n";
        atomic(
            &revision_dir(dir.path(), &item.uid, &item.revision).join("rules.yaml"),
            rules,
        )
        .unwrap();
        let script = "function main(config, profileName) {\n  config.rules = [\"DOMAIN-KEYWORD,front,DIRECT\", ...(config.rules || [])];\n  return config;\n}\n";
        let hash = write_global(dir.path(), "script.js", script.as_bytes()).unwrap();
        let mut catalog = Catalog::load(dir.path()).unwrap();
        catalog.global.script_hash = Some(hash);
        catalog
            .get_mut(&item.uid)
            .unwrap()
            .companions
            .push(CompanionRef {
                kind: "rules".into(),
                hash: digest(rules),
                enabled: true,
            });
        catalog.commit(dir.path()).unwrap();
        crate::enhance::reset_script_runs();
        let unauthorized = preview_runtime(dir.path(), &item.uid, true).await.unwrap();
        assert_eq!(crate::enhance::script_runs(), 0);
        assert!(!unauthorized.can_activate);
        assert_eq!(unauthorized.scripts.len(), 1);
        authorize_script(dir.path(), "global", None, &unauthorized.scripts[0].digest).unwrap();
        let preview = preview_runtime(dir.path(), &item.uid, true).await.unwrap();
        assert!(preview.can_activate);
        assert_eq!(
            preview.rules,
            [
                "DOMAIN-KEYWORD,front,DIRECT",
                "DOMAIN-SUFFIX,keep.test,DIRECT",
                "MATCH,G"
            ]
        );
        let draft = take_candidate(dir.path(), &item.uid, &preview.preview_token, 0, true)
            .unwrap()
            .draft;
        assert!(draft.issue.is_none());
    }

    #[tokio::test]
    async fn base64_and_gzip_subscriptions_decode_on_import() {
        let dir = root();
        let encoded = base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            SAMPLE.as_bytes(),
        );
        let (port, task) = serve_bytes(encoded.into_bytes(), false).await;
        let item = import_remote(
            dir.path(),
            &format!("http://127.0.0.1:{port}/sub"),
            DownloadPolicy::Direct,
            None,
            None,
        )
        .await
        .unwrap();
        task.abort();
        assert_eq!(item.nodes, 1);
        assert_eq!(item.rules, 3);
        let stored = std::fs::read(
            dir.path()
                .join("profiles")
                .join(&item.uid)
                .join(&item.revision)
                .join("original.yaml"),
        )
        .unwrap();
        assert!(String::from_utf8_lossy(&stored).contains("MATCH,G"));

        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        use std::io::Write;
        encoder.write_all(SAMPLE.as_bytes()).unwrap();
        let gzipped = encoder.finish().unwrap();
        let (gzip_port, gzip_task) = serve_bytes(gzipped, false).await;
        let gzip_item = import_remote(
            dir.path(),
            &format!("http://127.0.0.1:{gzip_port}/sub"),
            DownloadPolicy::Direct,
            None,
            Some("gzip".into()),
        )
        .await
        .unwrap();
        gzip_task.abort();
        assert_eq!(gzip_item.rules, 3);
    }

    #[tokio::test]
    async fn invalid_update_keeps_previous_revision() {
        let dir = root();
        let (port, task) = serve(SAMPLE, false).await;
        let item = import_remote(
            dir.path(),
            &format!("http://127.0.0.1:{port}/sub"),
            DownloadPolicy::Direct,
            None,
            None,
        )
        .await
        .unwrap();
        task.abort();
        let (bad_port, bad_task) = serve_bytes(b"not-a-subscription".to_vec(), false).await;
        let mut catalog = Catalog::load(dir.path()).unwrap();
        catalog.get_mut(&item.uid).unwrap().url = Some(format!("http://127.0.0.1:{bad_port}/sub"));
        catalog.commit(dir.path()).unwrap();
        let err = update_profile(dir.path(), &item.uid, None)
            .await
            .unwrap_err();
        bad_task.abort();
        assert_eq!(err, "yaml");
        let catalog = Catalog::load(dir.path()).unwrap();
        assert_eq!(catalog.get(&item.uid).unwrap().revision, item.revision);
    }

    #[tokio::test]
    async fn rename_and_auto_update_meta_reschedule_without_activating() {
        let dir = root();
        let (port, task) = serve(SAMPLE, false).await;
        let item = import_remote(
            dir.path(),
            &format!("http://127.0.0.1:{port}/sub"),
            DownloadPolicy::Direct,
            None,
            None,
        )
        .await
        .unwrap();
        task.abort();
        assert!(item.auto_update);
        assert_eq!(item.server_interval_min, Some(120));
        assert!(item.next_attempt_at.is_some());

        let renamed = update_meta(
            dir.path(),
            &item.uid,
            Some("  Home  ".into()),
            None,
            Some(30),
            None,
        )
        .unwrap();
        assert_eq!(renamed.name, "Home");
        assert_eq!(renamed.user_interval_min, Some(30));
        assert!(renamed.next_attempt_at.unwrap() <= now_ts() + 30 * 60);
        assert!(Index::load(dir.path()).unwrap().active.is_none());

        let cleared = update_meta(dir.path(), &item.uid, None, None, Some(0), None).unwrap();
        assert_eq!(cleared.user_interval_min, None);
        assert!(cleared.next_attempt_at.unwrap() <= now_ts() + 120 * 60);

        let paused = update_meta(dir.path(), &item.uid, None, None, None, Some(false)).unwrap();
        assert!(!paused.auto_update);
        assert!(paused.next_attempt_at.is_none());

        assert_eq!(
            update_meta(dir.path(), &item.uid, Some("   ".into()), None, None, None).unwrap_err(),
            "invalid_name"
        );
        assert_eq!(
            update_meta(
                dir.path(),
                &item.uid,
                None,
                None,
                Some(MAX_USER_INTERVAL_MIN + 1),
                None
            )
            .unwrap_err(),
            "invalid_interval"
        );
    }

    #[test]
    fn legacy_snapshots_without_a_url_are_local_and_keep_their_selections() {
        let dir = root();
        let root = dir.path();
        let draft = profile::preview(SAMPLE.as_bytes(), "remote", true).unwrap();
        profile::store(root, &draft, SAMPLE.as_bytes()).unwrap();
        let (mut version, _) = profile::render(root, &draft, 0, true).unwrap();
        version.selected.insert("G".into(), "n1".into());
        let mut index = Index {
            active: Some(version),
            ..Default::default()
        };
        index.commit(root).unwrap();
        // A first import may precede opening the list or the scheduler's first tick.
        let added = import_local_bytes(root, "copy", SAMPLE.as_bytes()).unwrap();
        migrate_legacy(root).unwrap();
        let catalog = Catalog::load(root).unwrap();
        assert_eq!(catalog.items.len(), 2);
        let active = catalog.get(catalog.current.as_deref().unwrap()).unwrap();
        assert_ne!(active.uid, added.uid);
        assert_eq!(active.selected["G"], "n1");
        assert_eq!(active.kind, ProfileKind::Local);
        assert!(active.last_error.is_none() && active.next_attempt_at.is_none());
        assert_eq!(Index::load(root).unwrap().serial, index.serial);
    }

    #[test]
    fn scheduling_respects_removed_server_interval_and_custom_precedence() {
        let dir = root();
        let mut item = import_local_bytes(dir.path(), "test", SAMPLE.as_bytes()).unwrap();
        item.kind = ProfileKind::Remote;
        item.auto_update = true;
        let advised = DownloadMeta {
            server_interval_min: Some(120),
            ..Default::default()
        };
        apply_meta(&mut item, &advised);
        assert_eq!(item.next_attempt_at, Some(item.updated_at + 7200));
        apply_meta(&mut item, &DownloadMeta::default());
        assert!(item.next_attempt_at.is_none());
        item.user_interval_min = Some(10);
        apply_meta(&mut item, &advised);
        assert_eq!(item.next_attempt_at, Some(item.updated_at + 600));
    }

    #[tokio::test]
    async fn restoring_an_older_runtime_rebinds_its_uid_even_for_identical_sources() {
        let dir = root();
        let root = dir.path();
        let a = import_local_bytes(root, "same", SAMPLE.as_bytes()).unwrap();
        let b = import_local_bytes(root, "same", SAMPLE.as_bytes()).unwrap();
        let (candidate, _) =
            render_candidate(root, Catalog::load(root).unwrap(), &b.uid, true, 1, true)
                .await
                .unwrap();
        profile::store(root, &candidate.draft, &candidate.bytes).unwrap();
        atomic(
            &root
                .join("profiles")
                .join(&candidate.draft.id)
                .join("catalog_uid"),
            b.uid.as_bytes(),
        )
        .unwrap();
        let (version, _) = profile::render(root, &candidate.draft, 0, true).unwrap();
        let mut index = Index {
            active: Some(version),
            ..Default::default()
        };
        index.commit(root).unwrap();
        bind_active(root, &a.revision).unwrap();
        migrate_legacy(root).unwrap();
        let repaired = Catalog::load(root).unwrap();
        assert_eq!(repaired.current.as_ref(), Some(&b.uid));
        assert!(repaired.get(&b.uid).unwrap().runtime_outdated);
        migrate_legacy(root).unwrap();
        assert_eq!(repaired.serial, Catalog::load(root).unwrap().serial);
    }
}
