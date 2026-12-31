use super::*;
use crate::core_manager::Status;
use crate::enhance::{
    intersect_targets, validate_rule_syntax, PicoRule, ScriptPolicy, ITEM_SCRIPT,
};
use std::collections::VecDeque;
use std::time::Instant;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftText {
    pub saved: String,
    pub draft: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftPicoRules {
    pub saved: Vec<PicoRule>,
    pub draft: Option<Vec<PicoRule>>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptWorkspaceDoc {
    pub saved: String,
    pub draft: Option<String>,
    pub saved_digest: Option<String>,
    pub active_digest: Option<String>,
    pub saved_authorized: bool,
    pub active_authorized: bool,
    pub identity: bool,
    pub has_any_grant: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileTargetSummary {
    pub uid: String,
    pub name: String,
    pub active: bool,
    pub valid_targets: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorWorkspace {
    pub scope: String,
    pub uid: Option<String>,
    pub version: String,
    pub affected_count: usize,
    pub common_targets: Vec<String>,
    pub profile_targets: Vec<ProfileTargetSummary>,
    pub file: Option<Document>,
    pub pico_rules: DraftPicoRules,
    pub legacy_rules: Option<DraftText>,
    pub merge: DraftText,
    pub proxies_seq: Option<DraftText>,
    pub groups_seq: Option<DraftText>,
    pub script: ScriptWorkspaceDoc,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EditorPayload {
    pub file: Option<String>,
    pub pico_rules: Option<Vec<PicoRule>>,
    pub legacy_rules: Option<String>,
    pub merge: Option<String>,
    pub proxies_seq: Option<String>,
    pub groups_seq: Option<String>,
    pub script: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorTargetPreview {
    pub uid: String,
    pub name: String,
    pub active: bool,
    pub ok: bool,
    pub error: Option<String>,
    pub preview: Option<PreviewRuntime>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditorPreview {
    pub scope: String,
    pub uid: Option<String>,
    pub preview_token: String,
    pub can_apply: bool,
    pub scripts_skipped: bool,
    pub apply_live: bool,
    pub targets: Vec<EditorTargetPreview>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptTestResult {
    pub sample_uid: String,
    pub sample_name: String,
    pub elapsed_ms: u64,
    pub preview: PreviewRuntime,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftSaveRequest {
    pub scope: String,
    pub uid: Option<String>,
    pub version: String,
    pub doc_kind: String,
    pub body: Option<String>,
    pub pico_rules: Option<Vec<PicoRule>>,
}

struct CandidateSet {
    root: PathBuf,
    uid: Option<String>,
    token: String,
    generation: u64,
    force: bool,
    serial: u64,
    created: Instant,
    apply_live_uid: Option<String>,
    live_candidate: Option<(Draft, Vec<u8>)>,
    next_catalog: Catalog,
}

static EDITOR_CANDIDATES: Mutex<VecDeque<CandidateSet>> = Mutex::new(VecDeque::new());

fn read_text_blob(root: &Path, uid: &str, hash: Option<&str>) -> Result<Option<String>> {
    let Some(hash) = hash else {
        return Ok(None);
    };
    let bytes = read_profile_blob(root, uid, hash)?;
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| "yaml".into())
}

fn read_global_text(root: &Path, hash: Option<&str>, name: &str) -> Result<Option<String>> {
    let Some(bytes) = load_global(root, hash, name)? else {
        return Ok(None);
    };
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| "yaml".into())
}

fn read_companion_text(root: &Path, item: &ProfileItem, kind: &str) -> Result<String> {
    match load_companion(root, item, kind)? {
        Some(bytes) => String::from_utf8(bytes).map_err(|_| "yaml".into()),
        None => Ok(String::new()),
    }
}

fn is_blank_yaml(text: &str) -> bool {
    text.lines().all(|line| {
        let trimmed = line.trim();
        trimmed.is_empty() || trimmed.starts_with('#')
    })
}

fn set_companion(root: &Path, item: &mut ProfileItem, kind: &str, body: &str) -> Result<()> {
    if body.len() > profile::LIMIT {
        return Err("too_large".into());
    }
    let blank = if kind == "script" {
        enhance::is_identity(body)
    } else {
        is_blank_yaml(body)
    };
    if blank {
        // A missing entry falls back to the legacy revision directory.
        // Record an explicit disable so clearing an override stays cleared.
        item.companions.retain(|c| c.kind != kind);
        if let Some(bytes) = load_optional(root, &item.uid, item.companion_revision(), kind)? {
            item.companions.push(CompanionRef {
                kind: kind.to_owned(),
                hash: digest(&bytes),
                enabled: false,
            });
        }
        return Ok(());
    }
    // Validate syntax eagerly before storing blob
    match kind {
        "merge" => {
            parse_merge(body.as_bytes())?;
        }
        "rules" | "proxies" | "groups" => {
            parse_seq(body.as_bytes())?;
        }
        _ => {}
    }
    let hash = write_profile_blob(root, &item.uid, body.as_bytes())?;
    if let Some(existing) = item.companions.iter_mut().find(|c| c.kind == kind) {
        existing.hash = hash;
        existing.enabled = true;
    } else {
        item.companions.push(CompanionRef {
            kind: kind.to_owned(),
            hash,
            enabled: true,
        });
    }
    Ok(())
}

fn set_profile_pico_rules(root: &Path, item: &mut ProfileItem, rules: &[PicoRule]) -> Result<()> {
    for rule in rules {
        if rule.enabled {
            validate_rule_syntax(rule)?;
        }
    }
    if rules.is_empty() {
        item.pico_rules_hash = None;
        return Ok(());
    }
    let bytes = serde_json::to_vec(rules).map_err(|_| "storage")?;
    if bytes.len() > profile::LIMIT {
        return Err("too_large".into());
    }
    let hash = write_profile_blob(root, &item.uid, &bytes)?;
    item.pico_rules_hash = Some(hash);
    Ok(())
}

fn set_global_pico_rules(root: &Path, catalog: &mut Catalog, rules: &[PicoRule]) -> Result<()> {
    for rule in rules {
        if rule.enabled {
            validate_rule_syntax(rule)?;
        }
    }
    if rules.is_empty() {
        catalog.global.pico_rules_hash = None;
        catalog.global.pico_rules_count = 0;
        return Ok(());
    }
    let bytes = serde_json::to_vec(rules).map_err(|_| "storage")?;
    if bytes.len() > profile::LIMIT {
        return Err("too_large".into());
    }
    let hash = write_global_blob(root, "pico_rules.json", &bytes)?;
    catalog.global.pico_rules_hash = Some(hash);
    catalog.global.pico_rules_count = rules.len();
    Ok(())
}

fn set_global_merge(root: &Path, catalog: &mut Catalog, body: &str) -> Result<()> {
    if body.len() > profile::LIMIT {
        return Err("too_large".into());
    }
    if is_blank_yaml(body) {
        catalog.global.merge_hash = None;
        return Ok(());
    }
    parse_merge(body.as_bytes())?;
    let hash = write_global_blob(root, "merge.yaml", body.as_bytes())?;
    catalog.global.merge_hash = Some(hash);
    Ok(())
}

fn set_global_script(root: &Path, catalog: &mut Catalog, body: &str) -> Result<()> {
    if body.len() > profile::LIMIT {
        return Err("too_large".into());
    }
    if enhance::is_identity(body) {
        catalog.global.script_hash = None;
        return Ok(());
    }
    let hash = write_global_blob(root, "script.js", body.as_bytes())?;
    catalog.global.script_hash = Some(hash);
    Ok(())
}

/// Extract valid policy targets for a profile WITHOUT executing any scripts.
async fn targets_for_profile(root: &Path, item: &ProfileItem, catalog: &Catalog) -> Vec<String> {
    if let Ok(report) = render_item_report(root, item, catalog, ScriptPolicy::Skip).await {
        return report.valid_targets;
    }
    if let Ok(bytes) = item.original(root, &item.revision) {
        if let Ok(value) = parse(&bytes) {
            if let Some(map) = value.as_mapping() {
                return enhance::valid_targets(map);
            }
        }
    }
    enhance::BUILTIN_RULE_TARGETS
        .iter()
        .map(|s| (*s).to_owned())
        .collect()
}

pub async fn read_workspace(
    root: &Path,
    scope: &str,
    uid: Option<&str>,
) -> Result<EditorWorkspace> {
    let catalog = Catalog::load(root)?;
    match scope {
        "profile" => {
            let uid = uid.ok_or("missing_profile")?;
            let item = catalog.get(uid)?;
            let file = read_document(root, uid)?;
            let targets = targets_for_profile(root, item, &catalog).await;
            let saved_pico = load_pico_rules(root, Some(uid), item.pico_rules_hash.as_deref())?;
            let draft_pico = item
                .drafts
                .pico_rules
                .as_deref()
                .map(|h| load_pico_rules(root, Some(uid), Some(h)))
                .transpose()?;
            let saved_script = read_companion_text(root, item, "script")?;
            let draft_script = read_text_blob(root, uid, item.drafts.script.as_deref())?;
            let saved_digest = (!saved_script.trim().is_empty()
                && !enhance::is_identity(&saved_script))
            .then(|| digest(saved_script.as_bytes()));
            let active_body = draft_script.as_deref().unwrap_or(&saved_script);
            let active_identity = enhance::is_identity(active_body);
            let active_digest = (!active_identity).then(|| digest(active_body.as_bytes()));
            let saved_authorized = saved_digest
                .as_deref()
                .is_none_or(|d| catalog.granted("profile", Some(uid), d));
            let active_authorized = active_digest
                .as_deref()
                .is_none_or(|d| catalog.granted("profile", Some(uid), d));
            let has_any_grant = catalog
                .grants
                .iter()
                .any(|g| g.scope == "profile" && g.uid.as_deref() == Some(uid));

            Ok(EditorWorkspace {
                scope: "profile".into(),
                uid: Some(uid.to_owned()),
                version: item.version(),
                affected_count: 1,
                common_targets: targets.clone(),
                profile_targets: vec![ProfileTargetSummary {
                    uid: item.uid.clone(),
                    name: item.name.clone(),
                    active: catalog.current.as_deref() == Some(uid),
                    valid_targets: targets,
                }],
                file: Some(file),
                pico_rules: DraftPicoRules {
                    saved: saved_pico,
                    draft: draft_pico,
                },
                legacy_rules: Some(DraftText {
                    saved: read_companion_text(root, item, "rules")?,
                    draft: read_text_blob(root, uid, item.drafts.rules.as_deref())?,
                }),
                merge: DraftText {
                    saved: read_companion_text(root, item, "merge")?,
                    draft: read_text_blob(root, uid, item.drafts.merge.as_deref())?,
                },
                proxies_seq: Some(DraftText {
                    saved: read_companion_text(root, item, "proxies")?,
                    draft: read_text_blob(root, uid, item.drafts.proxies.as_deref())?,
                }),
                groups_seq: Some(DraftText {
                    saved: read_companion_text(root, item, "groups")?,
                    draft: read_text_blob(root, uid, item.drafts.groups.as_deref())?,
                }),
                script: ScriptWorkspaceDoc {
                    saved: if saved_script.is_empty() {
                        ITEM_SCRIPT.to_owned()
                    } else {
                        saved_script
                    },
                    draft: draft_script,
                    saved_digest,
                    active_digest,
                    saved_authorized,
                    active_authorized,
                    identity: active_identity,
                    has_any_grant,
                },
            })
        }
        "global" => {
            let mut profile_targets = Vec::with_capacity(catalog.items.len());
            let mut target_lists = Vec::with_capacity(catalog.items.len());
            for item in &catalog.items {
                let targets = targets_for_profile(root, item, &catalog).await;
                target_lists.push(targets.clone());
                profile_targets.push(ProfileTargetSummary {
                    uid: item.uid.clone(),
                    name: item.name.clone(),
                    active: catalog.current.as_deref() == Some(item.uid.as_str()),
                    valid_targets: targets,
                });
            }
            let common_targets = intersect_targets(&target_lists);
            let saved_pico =
                load_pico_rules(root, None, catalog.global.pico_rules_hash.as_deref())?;
            let draft_pico = catalog
                .global
                .drafts
                .pico_rules
                .as_deref()
                .map(|h| load_pico_rules(root, None, Some(h)))
                .transpose()?;
            let saved_merge =
                read_global_text(root, catalog.global.merge_hash.as_deref(), "merge.yaml")?
                    .unwrap_or_default();
            let draft_merge =
                read_global_text(root, catalog.global.drafts.merge.as_deref(), "merge.yaml")?;
            let saved_script =
                read_global_text(root, catalog.global.script_hash.as_deref(), "script.js")?
                    .unwrap_or_default();
            let draft_script =
                read_global_text(root, catalog.global.drafts.script.as_deref(), "script.js")?;
            let saved_digest = (!saved_script.trim().is_empty()
                && !enhance::is_identity(&saved_script))
            .then(|| digest(saved_script.as_bytes()));
            let active_body = draft_script.as_deref().unwrap_or(&saved_script);
            let active_identity = enhance::is_identity(active_body);
            let active_digest = (!active_identity).then(|| digest(active_body.as_bytes()));
            let saved_authorized = saved_digest
                .as_deref()
                .is_none_or(|d| catalog.granted("global", None, d));
            let active_authorized = active_digest
                .as_deref()
                .is_none_or(|d| catalog.granted("global", None, d));
            let has_any_grant = catalog
                .grants
                .iter()
                .any(|g| g.scope == "global" && g.uid.is_none());

            Ok(EditorWorkspace {
                scope: "global".into(),
                uid: None,
                version: catalog.global_version(),
                affected_count: catalog.items.len(),
                common_targets,
                profile_targets,
                file: None,
                pico_rules: DraftPicoRules {
                    saved: saved_pico,
                    draft: draft_pico,
                },
                legacy_rules: None,
                merge: DraftText {
                    saved: saved_merge,
                    draft: draft_merge,
                },
                proxies_seq: None,
                groups_seq: None,
                script: ScriptWorkspaceDoc {
                    saved: if saved_script.is_empty() {
                        ITEM_SCRIPT.to_owned()
                    } else {
                        saved_script
                    },
                    draft: draft_script,
                    saved_digest,
                    active_digest,
                    saved_authorized,
                    active_authorized,
                    identity: active_identity,
                    has_any_grant,
                },
            })
        }
        _ => Err("invalid_scope".into()),
    }
}

pub async fn save_workspace_draft(
    root: &Path,
    scope: &str,
    uid: Option<&str>,
    version: &str,
    doc_kind: &str,
    body: Option<String>,
    pico_rules: Option<Vec<PicoRule>>,
) -> Result<EditorWorkspace> {
    init_dirs(root)?;
    let mut catalog = Catalog::load(root)?;
    match scope {
        "profile" => {
            let uid = uid.ok_or("missing_profile")?;
            if doc_kind == "file" {
                save_draft(root, uid, version, body)?;
                return read_workspace(root, scope, Some(uid)).await;
            }
            let item = catalog.get_mut(uid)?;
            item.expect(version)?;
            match doc_kind {
                "picoRules" => {
                    item.drafts.pico_rules = if let Some(rules) = pico_rules {
                        let bytes = serde_json::to_vec(&rules).map_err(|_| "storage")?;
                        if bytes.len() > profile::LIMIT {
                            return Err("too_large".into());
                        }
                        Some(write_profile_blob(root, uid, &bytes)?)
                    } else {
                        None
                    };
                }
                "legacyRules" | "merge" | "proxiesSeq" | "groupsSeq" | "script" => {
                    let hash = if let Some(text) = body {
                        if text.len() > profile::LIMIT {
                            return Err("too_large".into());
                        }
                        Some(write_profile_blob(root, uid, text.as_bytes())?)
                    } else {
                        None
                    };
                    match doc_kind {
                        "legacyRules" => item.drafts.rules = hash,
                        "merge" => item.drafts.merge = hash,
                        "proxiesSeq" => item.drafts.proxies = hash,
                        "groupsSeq" => item.drafts.groups = hash,
                        "script" => item.drafts.script = hash,
                        _ => unreachable!(),
                    }
                }
                _ => return Err("invalid_doc_kind".into()),
            }
            catalog.commit_for(root, Some(uid))?;
            read_workspace(root, scope, Some(uid)).await
        }
        "global" => {
            if catalog.global_version() != version {
                return Err("stale".into());
            }
            match doc_kind {
                "picoRules" => {
                    catalog.global.drafts.pico_rules = if let Some(rules) = pico_rules {
                        let bytes = serde_json::to_vec(&rules).map_err(|_| "storage")?;
                        if bytes.len() > profile::LIMIT {
                            return Err("too_large".into());
                        }
                        Some(write_global_blob(root, "pico_rules.json", &bytes)?)
                    } else {
                        None
                    };
                }
                "merge" => {
                    catalog.global.drafts.merge = if let Some(text) = body {
                        if text.len() > profile::LIMIT {
                            return Err("too_large".into());
                        }
                        Some(write_global_blob(root, "merge.yaml", text.as_bytes())?)
                    } else {
                        None
                    };
                }
                "script" => {
                    catalog.global.drafts.script = if let Some(text) = body {
                        if text.len() > profile::LIMIT {
                            return Err("too_large".into());
                        }
                        Some(write_global_blob(root, "script.js", text.as_bytes())?)
                    } else {
                        None
                    };
                }
                _ => return Err("invalid_doc_kind".into()),
            }
            catalog.commit(root)?;
            read_workspace(root, scope, None).await
        }
        _ => Err("invalid_scope".into()),
    }
}

async fn previous_bytes_for_diff(root: &Path, catalog: &Catalog, item: &ProfileItem) -> Vec<u8> {
    if let Ok(report) = render_item_report(root, item, catalog, ScriptPolicy::Skip).await {
        if let Ok(yaml) = enhance::to_yaml(&report.config) {
            return yaml;
        }
    }
    item.original(root, &item.revision).unwrap_or_default()
}

pub async fn preview_workspace(
    state: &AppState,
    scope: &str,
    uid: Option<&str>,
    version: &str,
    payload: EditorPayload,
    generation: u64,
) -> Result<EditorPreview> {
    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(generation)?;
    let root = &state.app_data_dir;
    let force_always = force(state);
    let before_catalog = Catalog::load(root)?;
    let mut next_catalog = before_catalog.clone();

    let target_uids: Vec<String> = match scope {
        "profile" => {
            let uid = uid.ok_or("missing_profile")?;
            let item = next_catalog.get_mut(uid)?;
            item.expect(version)?;
            if let Some(body) = &payload.file {
                stage_edit(root, item, body)?;
            }
            if let Some(rules) = &payload.pico_rules {
                set_profile_pico_rules(root, item, rules)?;
                item.drafts.pico_rules = None;
            }
            if let Some(body) = &payload.legacy_rules {
                set_companion(root, item, "rules", body)?;
                item.drafts.rules = None;
            }
            if let Some(body) = &payload.merge {
                set_companion(root, item, "merge", body)?;
                item.drafts.merge = None;
            }
            if let Some(body) = &payload.proxies_seq {
                set_companion(root, item, "proxies", body)?;
                item.drafts.proxies = None;
            }
            if let Some(body) = &payload.groups_seq {
                set_companion(root, item, "groups", body)?;
                item.drafts.groups = None;
            }
            if let Some(body) = &payload.script {
                set_companion(root, item, "script", body)?;
                item.drafts.script = None;
            }
            if item.version() != version
                && before_catalog.current.as_deref() == Some(uid)
                && !managed(state, &before_catalog, uid)
            {
                item.runtime_outdated = true;
            }
            vec![uid.to_owned()]
        }
        "global" => {
            if before_catalog.global_version() != version {
                return Err("stale".into());
            }
            if let Some(rules) = &payload.pico_rules {
                set_global_pico_rules(root, &mut next_catalog, rules)?;
                next_catalog.global.drafts.pico_rules = None;
            }
            if let Some(body) = &payload.merge {
                set_global_merge(root, &mut next_catalog, body)?;
                next_catalog.global.drafts.merge = None;
            }
            if let Some(body) = &payload.script {
                set_global_script(root, &mut next_catalog, body)?;
                next_catalog.global.drafts.script = None;
            }
            let changed = before_catalog.global.merge_hash != next_catalog.global.merge_hash
                || before_catalog.global.script_hash != next_catalog.global.script_hash
                || before_catalog.global.pico_rules_hash != next_catalog.global.pico_rules_hash;
            if changed {
                if let Some(current) = before_catalog.current.as_deref() {
                    if !managed(state, &before_catalog, current) {
                        next_catalog.get_mut(current)?.runtime_outdated = true;
                    }
                }
            }
            next_catalog.items.iter().map(|i| i.uid.clone()).collect()
        }
        _ => return Err("invalid_scope".into()),
    };

    let apply_live_uid = match scope {
        "profile" => uid
            .filter(|id| managed(state, &before_catalog, id))
            .map(str::to_owned),
        "global" => before_catalog
            .current
            .as_deref()
            .filter(|id| managed(state, &before_catalog, id))
            .map(str::to_owned),
        _ => None,
    };

    let mut targets = Vec::with_capacity(target_uids.len());
    let mut live_candidate: Option<(Draft, Vec<u8>)> = None;
    let mut all_ok = !target_uids.is_empty();
    let mut any_scripts_skipped = false;

    for target_uid in &target_uids {
        let before_item = before_catalog.get(target_uid)?;
        let active = before_catalog.current.as_deref() == Some(target_uid.as_str());
        let previous_bytes = previous_bytes_for_diff(root, &before_catalog, before_item).await;
        match render_candidate(
            root,
            next_catalog.clone(),
            target_uid,
            force_always,
            generation,
            apply_live_uid.as_deref() == Some(target_uid.as_str()),
        )
        .await
        {
            Ok((candidate, mut preview)) => {
                if !previous_bytes.is_empty() {
                    if let Ok(diff) = diff_from(&previous_bytes, &preview) {
                        preview.diff = Some(diff);
                    }
                }
                let skipped = preview.scripts.iter().any(|s| !s.authorized);
                any_scripts_skipped |= skipped;
                let ok = preview.can_activate;
                if !ok {
                    all_ok = false;
                }
                let error = if skipped {
                    Some("script_unauthorized".into())
                } else if let Some(issue) = preview.draft.issue.clone() {
                    Some(issue)
                } else {
                    preview
                        .rule_diagnostics
                        .iter()
                        .find(|d| d.severity == "error")
                        .map(|diag| match diag.kind {
                            enhance::RuleDiagnosticKind::MissingTarget => {
                                format!("missing_target:{}", diag.target.as_deref().unwrap_or(""))
                            }
                            _ => "invalid_rule".into(),
                        })
                };
                if apply_live_uid.as_deref() == Some(target_uid.as_str()) {
                    live_candidate = Some((candidate.draft, candidate.bytes));
                }
                targets.push(EditorTargetPreview {
                    uid: target_uid.clone(),
                    name: before_item.name.clone(),
                    active,
                    ok,
                    error,
                    preview: Some(preview),
                });
            }
            Err(err) => {
                all_ok = false;
                targets.push(EditorTargetPreview {
                    uid: target_uid.clone(),
                    name: before_item.name.clone(),
                    active,
                    ok: false,
                    error: Some(err),
                    preview: None,
                });
            }
        }
    }

    let token = if all_ok {
        let token = unique_id();
        let set = CandidateSet {
            root: root.into(),
            uid: uid.map(str::to_owned),
            token: token.clone(),
            generation,
            force: force_always,
            serial: before_catalog.serial,
            created: Instant::now(),
            apply_live_uid: apply_live_uid.clone(),
            live_candidate,
            next_catalog,
        };
        let mut cache = EDITOR_CANDIDATES.lock().map_err(|_| "storage")?;
        cache.retain(|c| c.created.elapsed() < Duration::from_secs(300));
        while cache.len() >= 8 {
            cache.pop_front();
        }
        cache.push_back(set);
        token
    } else {
        String::new()
    };

    Ok(EditorPreview {
        scope: scope.to_owned(),
        uid: uid.map(str::to_owned),
        preview_token: token,
        can_apply: all_ok,
        scripts_skipped: any_scripts_skipped,
        apply_live: apply_live_uid.is_some(),
        targets,
    })
}

pub async fn apply_workspace(state: &AppState, token: &str, generation: u64) -> Result<Status> {
    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(generation)?;
    let root = &state.app_data_dir;
    let force_always = force(state);

    let candidate = {
        let mut cache = EDITOR_CANDIDATES.lock().map_err(|_| "storage")?;
        let idx = cache
            .iter()
            .position(|c| c.root == *root && c.token == token)
            .ok_or("stale")?;
        cache.remove(idx).ok_or("stale")?
    };

    let current_catalog = Catalog::load(root)?;
    if candidate.force != force_always
        || candidate.generation != generation
        || candidate.created.elapsed() >= Duration::from_secs(300)
        || candidate.serial != current_catalog.serial
    {
        return Err("stale".into());
    }

    let mut next_catalog = candidate.next_catalog;
    if let (Some(live_uid), Some((draft, bytes))) =
        (candidate.apply_live_uid, candidate.live_candidate)
    {
        if managed(state, &current_catalog, &live_uid) {
            if let Some(issue) = draft.issue {
                return Err(issue);
            }
            let id = draft.id.clone();
            profile::store(root, &draft, &bytes)?;
            atomic(
                &root.join("profiles").join(&id).join("catalog_uid"),
                live_uid.as_bytes(),
            )?;
            next_catalog.mark_applied(&live_uid, id.clone())?;
            state
                .activate_locked(
                    candidate.generation,
                    Some(id),
                    false,
                    None,
                    Some((draft, &mut next_catalog)),
                )
                .await?;
            restore_selections(state).await?;
            return Ok(state.core.status());
        }
    }

    next_catalog.commit_for(root, candidate.uid.as_deref())?;
    Ok(state.core.status())
}

pub async fn test_workspace_script(
    state: &AppState,
    scope: &str,
    uid: Option<&str>,
    sample_uid: &str,
    body: &str,
    generation: u64,
) -> Result<ScriptTestResult> {
    let _guard = state.mode_switch_lock.lock().await;
    state.expect_core(generation)?;
    let root = &state.app_data_dir;
    let force_always = force(state);
    let mut catalog = Catalog::load(root)?;

    let target_uid = if scope == "profile" {
        uid.ok_or("missing_profile")?
    } else {
        sample_uid
    };
    let sample_name = catalog.get(target_uid)?.name.clone();

    if !enhance::is_identity(body) {
        let body_digest = digest(body.as_bytes());
        let auth_uid = if scope == "global" {
            None
        } else {
            Some(target_uid)
        };
        if !catalog.granted(scope, auth_uid, &body_digest) {
            return Err("script_unauthorized".into());
        }
    }

    let previous_bytes = previous_bytes_for_diff(root, &catalog, catalog.get(target_uid)?).await;
    match scope {
        "profile" => set_companion(root, catalog.get_mut(target_uid)?, "script", body)?,
        "global" => set_global_script(root, &mut catalog, body)?,
        _ => return Err("invalid_scope".into()),
    }

    // Verify all scripts active on this sample are authorized before running
    let scripts = collect_scripts(root, catalog.get(target_uid)?, &catalog)?;
    if scripts.iter().any(|s| !s.authorized) {
        return Err("script_unauthorized".into());
    }

    let start = Instant::now();
    let (_, mut preview) =
        render_candidate(root, catalog, target_uid, force_always, generation, false).await?;
    let elapsed_ms = start.elapsed().as_millis() as u64;
    if !previous_bytes.is_empty() {
        if let Ok(diff) = diff_from(&previous_bytes, &preview) {
            preview.diff = Some(diff);
        }
    }
    Ok(ScriptTestResult {
        sample_uid: target_uid.to_owned(),
        sample_name,
        elapsed_ms,
        preview,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core_manager::storage::init_dirs;
    use crate::enhance::pico_rules::RulePosition;

    const SUB_A: &str = r#"
mode: rule
proxies:
- {name: n1, type: ss, server: 127.0.0.1, port: 1, cipher: aes-128-gcm, password: x}
proxy-groups:
- {name: Common, type: select, proxies: [n1]}
- {name: OnlyA, type: select, proxies: [n1]}
rules:
- DOMAIN,a.test,DIRECT
- MATCH,Common
"#;

    const SUB_B: &str = r#"
mode: rule
proxies:
- {name: n2, type: ss, server: 127.0.0.1, port: 2, cipher: aes-128-gcm, password: x}
proxy-groups:
- {name: Common, type: select, proxies: [n2]}
rules:
- DOMAIN,b.test,DIRECT
- MATCH,Common
"#;

    fn make_state() -> (tempfile::TempDir, Arc<AppState>) {
        let dir = tempfile::tempdir().unwrap();
        init_dirs(dir.path()).unwrap();
        let state = AppState::new(
            dir.path().to_path_buf(),
            crate::config::AppSettings::default(),
        );
        (dir, state)
    }

    #[tokio::test]
    async fn global_pico_rule_missing_target_blocks_entire_global_apply() {
        let (dir, state) = make_state();
        let a = import_local_bytes(dir.path(), "SubA", SUB_A.as_bytes()).unwrap();
        let b = import_local_bytes(dir.path(), "SubB", SUB_B.as_bytes()).unwrap();

        let ws = read_workspace(dir.path(), "global", None).await.unwrap();
        assert_eq!(ws.affected_count, 2);
        assert!(ws.common_targets.contains(&"Common".to_string()));
        assert!(!ws.common_targets.contains(&"OnlyA".to_string()));

        // Global rule targeting OnlyA (missing in SubB) must fail preview & block apply!
        let bad_rules = vec![PicoRule {
            id: "r1".into(),
            position: RulePosition::BeforeMatch,
            rule_type: "DOMAIN".into(),
            value: "only-a.test".into(),
            target: "OnlyA".into(),
            no_resolve: false,
            enabled: true,
        }];
        let preview = preview_workspace(
            &state,
            "global",
            None,
            &ws.version,
            EditorPayload {
                pico_rules: Some(bad_rules.clone()),
                ..Default::default()
            },
            state.core.generation(),
        )
        .await
        .unwrap();
        assert!(!preview.can_apply);
        assert!(preview.preview_token.is_empty());
        assert_eq!(preview.targets.len(), 2);
        assert!(preview.targets.iter().find(|t| t.uid == a.uid).unwrap().ok);
        assert!(!preview.targets.iter().find(|t| t.uid == b.uid).unwrap().ok);
        assert_eq!(
            preview
                .targets
                .iter()
                .find(|t| t.uid == b.uid)
                .unwrap()
                .error
                .as_deref(),
            Some("missing_target:OnlyA")
        );
        // Catalog global rules must remain untouched
        assert!(Catalog::load(dir.path())
            .unwrap()
            .global
            .pico_rules_hash
            .is_none());

        // Now use Common target -> succeeds on both and commits atomically!
        let good_rules = vec![PicoRule {
            id: "r2".into(),
            position: RulePosition::BeforeMatch,
            rule_type: "DOMAIN".into(),
            value: "both.test".into(),
            target: "Common".into(),
            no_resolve: false,
            enabled: true,
        }];
        let ok_preview = preview_workspace(
            &state,
            "global",
            None,
            &ws.version,
            EditorPayload {
                pico_rules: Some(good_rules),
                ..Default::default()
            },
            state.core.generation(),
        )
        .await
        .unwrap();
        assert!(ok_preview.can_apply);
        assert!(!ok_preview.preview_token.is_empty());
        apply_workspace(&state, &ok_preview.preview_token, state.core.generation())
            .await
            .unwrap();
        let cat = Catalog::load(dir.path()).unwrap();
        assert!(cat.global.pico_rules_hash.is_some());
        assert_eq!(cat.global.pico_rules_count, 1);
    }

    #[tokio::test]
    async fn draft_script_auth_and_revocation_preserve_zero_run_guarantee() {
        let (dir, state) = make_state();
        let a = import_local_bytes(dir.path(), "SubA", SUB_A.as_bytes()).unwrap();
        let ws = read_workspace(dir.path(), "profile", Some(&a.uid))
            .await
            .unwrap();

        let script = "function main(config, profileName) {\n  config.rules = ['DOMAIN,scripted.test,DIRECT', ...(config.rules || [])];\n  return config;\n}\n";
        crate::enhance::reset_script_runs();

        // Save draft script -> zero executions
        let ws2 = save_workspace_draft(
            dir.path(),
            "profile",
            Some(&a.uid),
            &ws.version,
            "script",
            Some(script.into()),
            None,
        )
        .await
        .unwrap();
        assert_eq!(crate::enhance::script_runs(), 0);
        assert!(!ws2.script.active_authorized);
        let draft_digest = ws2.script.active_digest.clone().unwrap();

        // Unauthorized preview -> zero executions, cannot apply
        let unauth_preview = preview_workspace(
            &state,
            "profile",
            Some(&a.uid),
            &ws2.version,
            EditorPayload {
                script: Some(script.into()),
                ..Default::default()
            },
            state.core.generation(),
        )
        .await
        .unwrap();
        assert_eq!(crate::enhance::script_runs(), 0);
        assert!(!unauth_preview.can_apply);
        assert!(unauth_preview.scripts_skipped);

        // Unauthorized test run is rejected
        assert_eq!(
            test_workspace_script(
                &state,
                "profile",
                Some(&a.uid),
                &a.uid,
                script,
                state.core.generation()
            )
            .await
            .unwrap_err(),
            "script_unauthorized"
        );
        assert_eq!(crate::enhance::script_runs(), 0);

        // Authorize draft digest -> test run and preview execute!
        authorize_script(dir.path(), "profile", Some(&a.uid), &draft_digest).unwrap();
        let test_res = test_workspace_script(
            &state,
            "profile",
            Some(&a.uid),
            &a.uid,
            script,
            state.core.generation(),
        )
        .await
        .unwrap();
        assert_eq!(test_res.preview.rules[0], "DOMAIN,scripted.test,DIRECT");

        let ws3 = read_workspace(dir.path(), "profile", Some(&a.uid))
            .await
            .unwrap();
        let auth_preview = preview_workspace(
            &state,
            "profile",
            Some(&a.uid),
            &ws3.version,
            EditorPayload {
                script: Some(script.into()),
                ..Default::default()
            },
            state.core.generation(),
        )
        .await
        .unwrap();
        assert!(auth_preview.can_apply);
        apply_workspace(&state, &auth_preview.preview_token, state.core.generation())
            .await
            .unwrap();

        // Revoke authorization -> next preview skips script again
        revoke_script_authorization(dir.path(), "profile", Some(&a.uid), None).unwrap();
        crate::enhance::reset_script_runs();
        let after_revoke = preview_saved(dir.path(), &a.uid, true, 0).await.unwrap();
        assert_eq!(crate::enhance::script_runs(), 0);
        assert!(!after_revoke.can_activate);
    }

    #[tokio::test]
    async fn empty_catalog_allows_global_drafts_but_blocks_global_apply() {
        let (dir, state) = make_state();
        let ws = read_workspace(dir.path(), "global", None).await.unwrap();
        assert_eq!(ws.affected_count, 0);
        let ws2 = save_workspace_draft(
            dir.path(),
            "global",
            None,
            &ws.version,
            "merge",
            Some("log-level: warning\n".into()),
            None,
        )
        .await
        .unwrap();
        assert_eq!(ws2.merge.draft.as_deref(), Some("log-level: warning\n"));
        let preview = preview_workspace(
            &state,
            "global",
            None,
            &ws2.version,
            EditorPayload {
                merge: Some("log-level: warning\n".into()),
                ..Default::default()
            },
            state.core.generation(),
        )
        .await
        .unwrap();
        assert!(!preview.can_apply);
        assert!(preview.targets.is_empty());
    }

    #[tokio::test]
    async fn stale_workspace_preview_cannot_commit_and_merge_reports_array_replacements() {
        let (dir, state) = make_state();
        let a = import_local_bytes(dir.path(), "SubA", SUB_A.as_bytes()).unwrap();
        let ws = read_workspace(dir.path(), "profile", Some(&a.uid))
            .await
            .unwrap();
        let preview = preview_workspace(
            &state,
            "profile",
            Some(&a.uid),
            &ws.version,
            EditorPayload {
                merge: Some("rules:\n  - MATCH,REJECT\n".into()),
                groups_seq: Some(
                    "append:\n  - {name: Extra, type: select, proxies: [n1]}\n".into(),
                ),
                ..Default::default()
            },
            state.core.generation(),
        )
        .await
        .unwrap();
        assert!(preview.can_apply);
        let target = &preview.targets[0].preview.as_ref().unwrap();
        assert!(target
            .merge_array_replacements
            .contains(&"rules".to_string()));
        assert!(target.affected_groups.contains(&"Extra".to_string()));

        // Mutate catalog after preview -> apply must fail with stale!
        update_meta(dir.path(), &a.uid, Some("Renamed".into()), None, None, None).unwrap();
        assert_eq!(
            apply_workspace(&state, &preview.preview_token, state.core.generation())
                .await
                .err()
                .as_deref(),
            Some("stale")
        );
    }

    #[tokio::test]
    async fn sync_legacy_import_registers_local_profile_and_binds_active() {
        let (dir, state) = make_state();
        let bytes = SUB_A.as_bytes();
        state
            .import(Some(SUB_A.into()), None, state.core.generation())
            .await
            .unwrap();
        sync_legacy_import(dir.path(), "from-settings", bytes).unwrap();
        // Idempotent on duplicate content
        sync_legacy_import(dir.path(), "from-settings", bytes).unwrap();
        let cat = Catalog::load(dir.path()).unwrap();
        assert_eq!(cat.items.len(), 1);
        assert_eq!(cat.items[0].name, "from-settings");
        assert_eq!(cat.items[0].kind, ProfileKind::Local);

        let rev = cat.items[0].revision.clone();
        bind_active(dir.path(), &rev).unwrap();
        let cat2 = Catalog::load(dir.path()).unwrap();
        assert_eq!(cat2.current.as_deref(), Some(cat.items[0].uid.as_str()));
    }

    #[test]
    fn clearing_a_legacy_companion_disables_the_revision_fallback() {
        let (dir, _) = make_state();
        let root = dir.path();
        let mut item = import_local_bytes(root, "test", SUB_A.as_bytes()).unwrap();
        let original = revision_dir(root, &item.uid, &item.revision).join("merge.yaml");
        atomic(&original, b"mode: direct").unwrap();
        assert!(load_companion(root, &item, "merge").unwrap().is_some());
        set_companion(root, &mut item, "merge", "mode: rule").unwrap();
        set_companion(root, &mut item, "merge", "# cleared").unwrap();
        assert!(load_companion(root, &item, "merge").unwrap().is_none());
        assert_eq!(fs::read(&original).unwrap(), b"mode: direct");
        set_companion(root, &mut item, "merge", "mode: rule").unwrap();
        assert_eq!(
            read_companion_text(root, &item, "merge").unwrap(),
            "mode: rule"
        );
    }

    #[tokio::test]
    async fn global_version_tracks_profile_inputs_and_empty_preview_is_not_a_change() {
        let (dir, state) = make_state();
        let root = dir.path();
        let a = import_local_bytes(root, "test", SUB_A.as_bytes()).unwrap();
        let gen = state.core.generation();
        let initial = Catalog::load(root).unwrap().global_version();
        let preview = preview_workspace(&state, "global", None, &initial, Default::default(), gen)
            .await
            .unwrap();
        apply_workspace(&state, &preview.preview_token, gen)
            .await
            .unwrap();
        assert!(
            !Catalog::load(root)
                .unwrap()
                .get(&a.uid)
                .unwrap()
                .runtime_outdated
        );
        update_meta(root, &a.uid, Some("new name".into()), None, None, None).unwrap();
        assert_eq!(
            preview_workspace(&state, "global", None, &initial, Default::default(), gen)
                .await
                .unwrap_err(),
            "stale"
        );
    }
}
