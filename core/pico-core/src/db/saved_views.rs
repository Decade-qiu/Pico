use crate::db::query::escape_like;
use crate::db::time_range::RangeIntent;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAX_SAVED_VIEWS: usize = 200;
pub const MAX_QUICK_SEARCH_LIMIT: u32 = 30;
const MAX_TAGS_PER_VIEW: usize = 12;

fn default_chip_mode() -> String {
    "include".to_string()
}

fn default_compare_mode() -> String {
    "off".to_string()
}

fn default_traffic_scope() -> String {
    "proxy".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SavedFilterChip {
    /// "app" | "process" | "domain" | "exitNode" | "entryGroup" | "rule" | "keyword"
    pub kind: String,
    /// "include" | "exclude"
    #[serde(default = "default_chip_mode")]
    pub mode: String,
    pub stable_key: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SavedCompareCustomStart {
    pub date: String,
    #[serde(default)]
    pub time: Option<String>,
    #[serde(default)]
    pub utc_offset_sec: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedViewConfig {
    pub range_intent: RangeIntent,
    #[serde(default)]
    pub is_fixed_date: bool,
    #[serde(default = "default_compare_mode")]
    pub compare_mode: String,
    #[serde(default)]
    pub compare_custom_start: Option<SavedCompareCustomStart>,
    #[serde(default = "default_traffic_scope")]
    pub traffic_scope: String,
    #[serde(default)]
    pub protocol: Option<String>,
    #[serde(default)]
    pub chips: Vec<SavedFilterChip>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedViewDto {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default = "default_true")]
    pub pinned: bool,
    pub config: SavedViewConfig,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedSavedChipDto {
    pub kind: String,
    pub mode: String,
    pub id: Option<u32>,
    pub value: String,
    pub stable_key: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedSavedViewChipsDto {
    pub resolved: Vec<ResolvedSavedChipDto>,
    pub expired: Vec<SavedFilterChip>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickSearchItemDto {
    /// "app" | "process" | "domain" | "rule" | "exitNode" | "entryGroup"
    pub kind: String,
    pub id: Option<u32>,
    pub stable_key: String,
    pub name: String,
    pub sub_label: Option<String>,
    pub icon_cache: Option<String>,
}

pub fn intent_is_fixed_date(intent: &RangeIntent) -> bool {
    match intent {
        RangeIntent::Rolling { .. } => false,
        RangeIntent::Calendar { preset } => {
            matches!(preset.as_str(), "yesterday" | "last_week" | "last_month")
        }
        RangeIntent::CustomLocal { .. } | RangeIntent::Explicit { .. } => true,
    }
}

pub fn list_saved_views(conn: &Connection) -> Result<Vec<SavedViewDto>, String> {
    let mut stmt = conn
        .prepare_cached(
            "SELECT id, name, group_name, tags_json, pinned, config_json, created_at, updated_at
             FROM saved_views
             ORDER BY pinned DESC, updated_at DESC, created_at DESC
             LIMIT ?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![MAX_SAVED_VIEWS as i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
            ))
        })
        .map_err(|e| e.to_string())?;

    let mut out = Vec::new();
    for row in rows.flatten() {
        let (id, name, group, tags_json, pinned_i, config_json, created_at, updated_at) = row;
        let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
        let Ok(mut config) = serde_json::from_str::<SavedViewConfig>(&config_json) else {
            continue;
        };
        config.is_fixed_date = intent_is_fixed_date(&config.range_intent);
        out.push(SavedViewDto {
            id,
            name,
            group,
            tags,
            pinned: pinned_i != 0,
            config,
            created_at,
            updated_at,
        });
    }
    Ok(out)
}

pub fn upsert_saved_view(
    conn: &Connection,
    mut view: SavedViewDto,
    now_ts: i64,
) -> Result<SavedViewDto, String> {
    let trimmed_name = view.name.trim().to_string();
    if trimmed_name.is_empty() {
        return Err("saved_view_name_required".to_string());
    }
    view.name = trimmed_name;
    view.group = view.group.trim().to_string();

    // Clean & deduplicate tags (case-insensitive)
    let mut seen_tags: HashSet<String> = HashSet::new();
    let mut clean_tags: Vec<String> = Vec::new();
    for tag in view.tags {
        let t = tag.trim().to_string();
        if t.is_empty() {
            continue;
        }
        let lower = t.to_ascii_lowercase();
        if seen_tags.insert(lower) {
            clean_tags.push(t);
            if clean_tags.len() >= MAX_TAGS_PER_VIEW {
                break;
            }
        }
    }
    view.tags = clean_tags;

    if view.id.trim().is_empty() {
        view.id = format!("sv_{}_{}", now_ts, rand_hex_suffix(now_ts));
    } else {
        view.id = view.id.trim().to_string();
    }

    let existing_created: Option<i64> = conn
        .query_row(
            "SELECT created_at FROM saved_views WHERE id = ?1",
            params![&view.id],
            |r| r.get(0),
        )
        .ok();

    if existing_created.is_none() {
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM saved_views", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if count as usize >= MAX_SAVED_VIEWS {
            return Err("saved_views_limit_reached".to_string());
        }
    }

    view.config.is_fixed_date = intent_is_fixed_date(&view.config.range_intent);
    view.created_at = existing_created.unwrap_or(if view.created_at > 0 {
        view.created_at
    } else {
        now_ts
    });
    view.updated_at = now_ts;

    let tags_json = serde_json::to_string(&view.tags).map_err(|e| e.to_string())?;
    let config_json = serde_json::to_string(&view.config).map_err(|e| e.to_string())?;

    conn.execute(
        "INSERT INTO saved_views (id, name, group_name, tags_json, pinned, config_json, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(id) DO UPDATE SET
           name = excluded.name,
           group_name = excluded.group_name,
           tags_json = excluded.tags_json,
           pinned = excluded.pinned,
           config_json = excluded.config_json,
           updated_at = excluded.updated_at",
        params![
            &view.id,
            &view.name,
            &view.group,
            &tags_json,
            i64::from(view.pinned),
            &config_json,
            view.created_at,
            view.updated_at,
        ],
    )
    .map_err(|e| e.to_string())?;

    Ok(view)
}

fn rand_hex_suffix(seed: i64) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mixed = (seed as u64)
        .wrapping_mul(6364136223846793005)
        .wrapping_add(seq);
    format!("{:08x}", mixed as u32)
}

pub fn delete_saved_view(conn: &Connection, id: &str) -> Result<bool, String> {
    let rows = conn
        .execute("DELETE FROM saved_views WHERE id = ?1", params![id])
        .map_err(|e| e.to_string())?;
    Ok(rows > 0)
}

/// Resolves stable-key saved filter chips against live SQLite dimension dictionaries.
/// Valid items get fresh integer IDs; missing/GC'd items are reported in `expired`
/// so the UI can prompt the user to re-select them rather than silently dropping or breaking filters.
pub fn resolve_saved_view_chips(
    conn: &Connection,
    chips: &[SavedFilterChip],
) -> Result<ResolvedSavedViewChipsDto, String> {
    let mut resolved = Vec::with_capacity(chips.len());
    let mut expired = Vec::new();

    for chip in chips {
        let mode = if chip.mode == "exclude" {
            "exclude".to_string()
        } else {
            "include".to_string()
        };
        let key = chip.stable_key.trim();
        if key.is_empty() {
            expired.push(chip.clone());
            continue;
        }

        match chip.kind.as_str() {
            "app" => {
                let row: Option<(u32, String)> = conn
                    .query_row(
                        "SELECT id, display_name FROM dim_apps WHERE app_key = ?1",
                        params![key],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .ok();
                if let Some((id, display_name)) = row {
                    resolved.push(ResolvedSavedChipDto {
                        kind: "app".to_string(),
                        mode,
                        id: Some(id),
                        value: key.to_string(),
                        stable_key: key.to_string(),
                        label: display_name,
                    });
                } else {
                    expired.push(chip.clone());
                }
            }
            "process" => {
                let Some((app_key, proc_name)) = key.split_once('\0') else {
                    expired.push(chip.clone());
                    continue;
                };
                let row: Option<(u32, String, String)> = conn
                    .query_row(
                        "SELECT p.id, a.display_name, p.process_name
                         FROM dim_processes p
                         JOIN dim_apps a ON p.app_id = a.id
                         WHERE a.app_key = ?1 AND p.process_name = ?2",
                        params![app_key, proc_name],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .ok();
                if let Some((proc_id, app_name, pname)) = row {
                    resolved.push(ResolvedSavedChipDto {
                        kind: "process".to_string(),
                        mode,
                        id: Some(proc_id),
                        value: proc_id.to_string(),
                        stable_key: key.to_string(),
                        label: format!("{app_name} · {pname}"),
                    });
                } else {
                    expired.push(chip.clone());
                }
            }
            "domain" => {
                let row: Option<(u32, String)> = conn
                    .query_row(
                        "SELECT id, domain FROM dim_domains WHERE domain = ?1",
                        params![key],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .ok();
                if let Some((id, domain)) = row {
                    resolved.push(ResolvedSavedChipDto {
                        kind: "domain".to_string(),
                        mode,
                        id: Some(id),
                        value: domain.clone(),
                        stable_key: domain.clone(),
                        label: domain,
                    });
                } else {
                    expired.push(chip.clone());
                }
            }
            "exitNode" => {
                let exists: Option<u32> = conn
                    .query_row(
                        "SELECT id FROM dim_proxies WHERE exit_node = ?1 LIMIT 1",
                        params![key],
                        |r| r.get(0),
                    )
                    .ok();
                if exists.is_some() {
                    resolved.push(ResolvedSavedChipDto {
                        kind: "exitNode".to_string(),
                        mode,
                        id: None,
                        value: key.to_string(),
                        stable_key: key.to_string(),
                        label: key.to_string(),
                    });
                } else {
                    expired.push(chip.clone());
                }
            }
            "entryGroup" => {
                let exists: Option<u32> = conn
                    .query_row(
                        "SELECT id FROM dim_proxies WHERE entry_group = ?1 LIMIT 1",
                        params![key],
                        |r| r.get(0),
                    )
                    .ok();
                if exists.is_some() {
                    resolved.push(ResolvedSavedChipDto {
                        kind: "entryGroup".to_string(),
                        mode,
                        id: None,
                        value: key.to_string(),
                        stable_key: key.to_string(),
                        label: key.to_string(),
                    });
                } else {
                    expired.push(chip.clone());
                }
            }
            "rule" => {
                let row: Option<(u32, String)> = conn
                    .query_row(
                        "SELECT id, rule_full FROM dim_rules WHERE rule_full = ?1",
                        params![key],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .ok();
                if let Some((id, rule_full)) = row {
                    resolved.push(ResolvedSavedChipDto {
                        kind: "rule".to_string(),
                        mode,
                        id: Some(id),
                        value: rule_full.clone(),
                        stable_key: rule_full.clone(),
                        label: rule_full,
                    });
                } else {
                    expired.push(chip.clone());
                }
            }
            "keyword" => {
                let normalized = key.to_ascii_lowercase();
                let label = if chip.label.trim().is_empty() {
                    key.to_string()
                } else {
                    chip.label.trim().to_string()
                };
                resolved.push(ResolvedSavedChipDto {
                    kind: "keyword".to_string(),
                    mode,
                    id: None,
                    value: normalized.clone(),
                    stable_key: normalized,
                    label,
                });
            }
            _ => {
                expired.push(chip.clone());
            }
        }
    }

    Ok(ResolvedSavedViewChipsDto { resolved, expired })
}

fn match_rank(candidate: &str, needle_lower: &str) -> u8 {
    if needle_lower.is_empty() {
        return 1;
    }
    let lower = candidate.to_ascii_lowercase();
    if lower == needle_lower {
        0
    } else if lower.starts_with(needle_lower) {
        1
    } else {
        2
    }
}

/// On-demand SQLite entity search for `⌘K` Command Palette & expired-chip re-selection.
/// Hard-capped at `MAX_QUICK_SEARCH_LIMIT` (30) rows; never preloads entire dimension tables.
pub fn quick_search_entities(
    conn: &Connection,
    query: &str,
    kind_filter: Option<&str>,
    limit: u32,
) -> Result<Vec<QuickSearchItemDto>, String> {
    let cap = limit.clamp(1, MAX_QUICK_SEARCH_LIMIT) as usize;
    let needle = query.trim();
    let needle_lower = needle.to_ascii_lowercase();
    let escaped = escape_like(&needle_lower);
    let contains_pat = format!("%{escaped}%");
    let prefix_pat = format!("{escaped}%");

    let target_kind = kind_filter.map(str::trim).filter(|s| !s.is_empty());
    let per_cat_limit = if target_kind.is_some() {
        cap as i64
    } else {
        // Query up to 10 per category across 6 categories, then fairly interleave & cap at `cap` (<= 30)
        (cap.min(10)) as i64
    };

    let want = |k: &str| target_kind.is_none() || target_kind == Some(k);

    let mut buckets: Vec<Vec<QuickSearchItemDto>> = Vec::new();

    if want("app") {
        let mut items = Vec::new();
        let sql = if needle.is_empty() {
            "SELECT id, app_key, display_name, icon_cache
             FROM dim_apps
             ORDER BY id DESC
             LIMIT ?1"
        } else {
            "SELECT id, app_key, display_name, icon_cache
             FROM dim_apps
             WHERE LOWER(display_name) LIKE ?1 ESCAPE '\\' OR LOWER(app_key) LIKE ?1 ESCAPE '\\'
             ORDER BY
               CASE
                 WHEN LOWER(display_name) = ?2 OR LOWER(app_key) = ?2 THEN 0
                 WHEN LOWER(display_name) LIKE ?3 ESCAPE '\\' OR LOWER(app_key) LIKE ?3 ESCAPE '\\' THEN 1
                 ELSE 2
               END,
               LENGTH(display_name) ASC,
               display_name ASC
             LIMIT ?4"
        };
        let mut stmt = conn.prepare_cached(sql).map_err(|e| e.to_string())?;
        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<QuickSearchItemDto> {
            let id: u32 = r.get(0)?;
            let app_key: String = r.get(1)?;
            let display_name: String = r.get(2)?;
            let icon_cache: Option<String> = r.get(3)?;
            let sub = (!app_key.eq_ignore_ascii_case(&display_name)).then_some(app_key.clone());
            Ok(QuickSearchItemDto {
                kind: "app".to_string(),
                id: Some(id),
                stable_key: app_key,
                name: display_name,
                sub_label: sub,
                icon_cache,
            })
        };
        if needle.is_empty() {
            let rows = stmt
                .query_map(params![per_cat_limit], map_row)
                .map_err(|e| e.to_string())?;
            items.extend(rows.flatten());
        } else {
            let rows = stmt
                .query_map(
                    params![&contains_pat, &needle_lower, &prefix_pat, per_cat_limit],
                    map_row,
                )
                .map_err(|e| e.to_string())?;
            items.extend(rows.flatten());
        }
        buckets.push(items);
    }

    if want("process") {
        let mut items = Vec::new();
        let sql = if needle.is_empty() {
            "SELECT p.id, a.app_key, a.display_name, p.process_name, a.icon_cache
             FROM dim_processes p
             JOIN dim_apps a ON p.app_id = a.id
             ORDER BY p.id DESC
             LIMIT ?1"
        } else {
            "SELECT p.id, a.app_key, a.display_name, p.process_name, a.icon_cache
             FROM dim_processes p
             JOIN dim_apps a ON p.app_id = a.id
             WHERE LOWER(p.process_name) LIKE ?1 ESCAPE '\\' OR LOWER(a.display_name) LIKE ?1 ESCAPE '\\'
             ORDER BY
               CASE
                 WHEN LOWER(p.process_name) = ?2 THEN 0
                 WHEN LOWER(p.process_name) LIKE ?3 ESCAPE '\\' THEN 1
                 ELSE 2
               END,
               p.process_name ASC
             LIMIT ?4"
        };
        let mut stmt = conn.prepare_cached(sql).map_err(|e| e.to_string())?;
        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<QuickSearchItemDto> {
            let id: u32 = r.get(0)?;
            let app_key: String = r.get(1)?;
            let app_name: String = r.get(2)?;
            let proc_name: String = r.get(3)?;
            let icon_cache: Option<String> = r.get(4)?;
            Ok(QuickSearchItemDto {
                kind: "process".to_string(),
                id: Some(id),
                stable_key: format!("{app_key}\0{proc_name}"),
                name: format!("{app_name} · {proc_name}"),
                sub_label: Some(proc_name),
                icon_cache,
            })
        };
        if needle.is_empty() {
            let rows = stmt
                .query_map(params![per_cat_limit], map_row)
                .map_err(|e| e.to_string())?;
            items.extend(rows.flatten());
        } else {
            let rows = stmt
                .query_map(
                    params![&contains_pat, &needle_lower, &prefix_pat, per_cat_limit],
                    map_row,
                )
                .map_err(|e| e.to_string())?;
            items.extend(rows.flatten());
        }
        buckets.push(items);
    }

    if want("domain") {
        let mut items = Vec::new();
        let sql = if needle.is_empty() {
            "SELECT id, domain, (id = root_id) AS is_root
             FROM dim_domains
             ORDER BY is_root DESC, id DESC
             LIMIT ?1"
        } else {
            "SELECT id, domain, (id = root_id) AS is_root
             FROM dim_domains
             WHERE LOWER(domain) LIKE ?1 ESCAPE '\\'
             ORDER BY
               CASE
                 WHEN LOWER(domain) = ?2 THEN 0
                 WHEN LOWER(domain) LIKE ?3 ESCAPE '\\' THEN 1
                 ELSE 2
               END,
               is_root DESC,
               LENGTH(domain) ASC,
               domain ASC
             LIMIT ?4"
        };
        let mut stmt = conn.prepare_cached(sql).map_err(|e| e.to_string())?;
        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<QuickSearchItemDto> {
            let id: u32 = r.get(0)?;
            let dom: String = r.get(1)?;
            let is_root: i64 = r.get(2)?;
            Ok(QuickSearchItemDto {
                kind: "domain".to_string(),
                id: Some(id),
                stable_key: dom.clone(),
                name: dom,
                sub_label: (is_root == 0).then(|| "subdomain".to_string()),
                icon_cache: None,
            })
        };
        if needle.is_empty() {
            let rows = stmt
                .query_map(params![per_cat_limit], map_row)
                .map_err(|e| e.to_string())?;
            items.extend(rows.flatten());
        } else {
            let rows = stmt
                .query_map(
                    params![&contains_pat, &needle_lower, &prefix_pat, per_cat_limit],
                    map_row,
                )
                .map_err(|e| e.to_string())?;
            items.extend(rows.flatten());
        }
        buckets.push(items);
    }

    if want("exitNode") {
        let mut items = Vec::new();
        let sql = if needle.is_empty() {
            "SELECT exit_node, MIN(proxy_type)
             FROM dim_proxies
             GROUP BY exit_node
             ORDER BY MAX(id) DESC
             LIMIT ?1"
        } else {
            "SELECT exit_node, MIN(proxy_type)
             FROM dim_proxies
             WHERE LOWER(exit_node) LIKE ?1 ESCAPE '\\'
             GROUP BY exit_node
             ORDER BY
               CASE
                 WHEN LOWER(exit_node) = ?2 THEN 0
                 WHEN LOWER(exit_node) LIKE ?3 ESCAPE '\\' THEN 1
                 ELSE 2
               END,
               LENGTH(exit_node) ASC,
               exit_node ASC
             LIMIT ?4"
        };
        let mut stmt = conn.prepare_cached(sql).map_err(|e| e.to_string())?;
        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<QuickSearchItemDto> {
            let node: String = r.get(0)?;
            let ptype: i32 = r.get(1)?;
            let sub = match ptype {
                0 => Some("DIRECT".to_string()),
                2 => Some("REJECT".to_string()),
                3 => Some("UNKNOWN".to_string()),
                _ => None,
            };
            Ok(QuickSearchItemDto {
                kind: "exitNode".to_string(),
                id: None,
                stable_key: node.clone(),
                name: node,
                sub_label: sub,
                icon_cache: None,
            })
        };
        if needle.is_empty() {
            let rows = stmt
                .query_map(params![per_cat_limit], map_row)
                .map_err(|e| e.to_string())?;
            items.extend(rows.flatten());
        } else {
            let rows = stmt
                .query_map(
                    params![&contains_pat, &needle_lower, &prefix_pat, per_cat_limit],
                    map_row,
                )
                .map_err(|e| e.to_string())?;
            items.extend(rows.flatten());
        }
        buckets.push(items);
    }

    if want("entryGroup") {
        let mut items = Vec::new();
        let sql = if needle.is_empty() {
            "SELECT entry_group
             FROM dim_proxies
             WHERE entry_group != '' AND entry_group != exit_node
             GROUP BY entry_group
             ORDER BY MAX(id) DESC
             LIMIT ?1"
        } else {
            "SELECT entry_group
             FROM dim_proxies
             WHERE entry_group != '' AND LOWER(entry_group) LIKE ?1 ESCAPE '\\'
             GROUP BY entry_group
             ORDER BY
               CASE
                 WHEN LOWER(entry_group) = ?2 THEN 0
                 WHEN LOWER(entry_group) LIKE ?3 ESCAPE '\\' THEN 1
                 ELSE 2
               END,
               LENGTH(entry_group) ASC,
               entry_group ASC
             LIMIT ?4"
        };
        let mut stmt = conn.prepare_cached(sql).map_err(|e| e.to_string())?;
        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<QuickSearchItemDto> {
            let grp: String = r.get(0)?;
            Ok(QuickSearchItemDto {
                kind: "entryGroup".to_string(),
                id: None,
                stable_key: grp.clone(),
                name: grp,
                sub_label: None,
                icon_cache: None,
            })
        };
        if needle.is_empty() {
            let rows = stmt
                .query_map(params![per_cat_limit], map_row)
                .map_err(|e| e.to_string())?;
            items.extend(rows.flatten());
        } else {
            let rows = stmt
                .query_map(
                    params![&contains_pat, &needle_lower, &prefix_pat, per_cat_limit],
                    map_row,
                )
                .map_err(|e| e.to_string())?;
            items.extend(rows.flatten());
        }
        buckets.push(items);
    }

    if want("rule") {
        let mut items = Vec::new();
        let sql = if needle.is_empty() {
            "SELECT id, rule_full, rule_type
             FROM dim_rules
             ORDER BY id DESC
             LIMIT ?1"
        } else {
            "SELECT id, rule_full, rule_type
             FROM dim_rules
             WHERE LOWER(rule_full) LIKE ?1 ESCAPE '\\'
             ORDER BY
               CASE
                 WHEN LOWER(rule_full) = ?2 THEN 0
                 WHEN LOWER(rule_full) LIKE ?3 ESCAPE '\\' THEN 1
                 ELSE 2
               END,
               LENGTH(rule_full) ASC,
               rule_full ASC
             LIMIT ?4"
        };
        let mut stmt = conn.prepare_cached(sql).map_err(|e| e.to_string())?;
        let map_row = |r: &rusqlite::Row<'_>| -> rusqlite::Result<QuickSearchItemDto> {
            let id: u32 = r.get(0)?;
            let full: String = r.get(1)?;
            let rtype: String = r.get(2)?;
            Ok(QuickSearchItemDto {
                kind: "rule".to_string(),
                id: Some(id),
                stable_key: full.clone(),
                name: full,
                sub_label: Some(rtype),
                icon_cache: None,
            })
        };
        if needle.is_empty() {
            let rows = stmt
                .query_map(params![per_cat_limit], map_row)
                .map_err(|e| e.to_string())?;
            items.extend(rows.flatten());
        } else {
            let rows = stmt
                .query_map(
                    params![&contains_pat, &needle_lower, &prefix_pat, per_cat_limit],
                    map_row,
                )
                .map_err(|e| e.to_string())?;
            items.extend(rows.flatten());
        }
        buckets.push(items);
    }

    // Fairly interleave buckets so one large dimension (e.g. domains) cannot crowd out apps/nodes/rules,
    // while prioritizing stronger text matches when a search term is present.
    let mut merged: Vec<QuickSearchItemDto> = Vec::with_capacity(cap);
    let mut cursors = vec![0usize; buckets.len()];
    while merged.len() < cap {
        let mut progressed = false;
        for (idx, bucket) in buckets.iter().enumerate() {
            if cursors[idx] < bucket.len() {
                merged.push(bucket[cursors[idx]].clone());
                cursors[idx] += 1;
                progressed = true;
                if merged.len() >= cap {
                    break;
                }
            }
        }
        if !progressed {
            break;
        }
    }

    if !needle.is_empty() {
        merged.sort_by(|a, b| {
            match_rank(&a.name, &needle_lower)
                .cmp(&match_rank(&b.name, &needle_lower))
                .then_with(|| a.name.len().cmp(&b.name.len()))
        });
    }

    merged.truncate(cap);
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::dict_cache::{DictCache, LazyDictTx};
    use crate::db::migrations::run_migrations;

    #[test]
    fn saved_view_crud_and_stable_key_resolution_detects_expired_objects() {
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        let mut cache = DictCache::load(&conn).unwrap();

        let (app_id, proc_id, dom_id, rule_id) = {
            let mut tx = LazyDictTx::new(&conn);
            let app = cache
                .get_or_insert_app(&mut tx, "com.apple.Safari", "Safari", None, None, None)
                .unwrap();
            let proc_id = cache
                .get_or_insert_process(&mut tx, app.id, "WebKit.Networking")
                .unwrap();
            let dom_id = cache
                .get_or_insert_domain(&mut tx, "api.github.com", "github.com", false)
                .unwrap();
            let _ = cache
                .get_or_insert_proxy(&mut tx, "Proxy > HK-01", "HK-01", "Proxy", 1)
                .unwrap();
            let rule_id = cache
                .get_or_insert_rule(
                    &mut tx,
                    "DOMAIN-SUFFIX,github.com",
                    "DOMAIN-SUFFIX",
                    "github.com",
                )
                .unwrap();
            tx.commit().unwrap();
            (app.id, proc_id, dom_id, rule_id)
        };

        let view = SavedViewDto {
            id: String::new(),
            name: "GitHub 排查".to_string(),
            group: "开发".to_string(),
            tags: vec!["AI".to_string(), "  git ".to_string(), "ai".to_string()],
            pinned: true,
            config: SavedViewConfig {
                range_intent: RangeIntent::Calendar {
                    preset: "today".to_string(),
                },
                is_fixed_date: false,
                compare_mode: "previous_period".to_string(),
                compare_custom_start: None,
                traffic_scope: "proxy".to_string(),
                protocol: Some("tcp".to_string()),
                chips: vec![
                    SavedFilterChip {
                        kind: "app".to_string(),
                        mode: "include".to_string(),
                        stable_key: "com.apple.Safari".to_string(),
                        label: "Safari".to_string(),
                    },
                    SavedFilterChip {
                        kind: "process".to_string(),
                        mode: "include".to_string(),
                        stable_key: "com.apple.Safari\0WebKit.Networking".to_string(),
                        label: "Safari · WebKit.Networking".to_string(),
                    },
                    SavedFilterChip {
                        kind: "domain".to_string(),
                        mode: "include".to_string(),
                        stable_key: "api.github.com".to_string(),
                        label: "api.github.com".to_string(),
                    },
                    SavedFilterChip {
                        kind: "domain".to_string(),
                        mode: "exclude".to_string(),
                        stable_key: "gc-expired.example.com".to_string(),
                        label: "gc-expired.example.com".to_string(),
                    },
                    SavedFilterChip {
                        kind: "exitNode".to_string(),
                        mode: "include".to_string(),
                        stable_key: "HK-01".to_string(),
                        label: "HK-01".to_string(),
                    },
                    SavedFilterChip {
                        kind: "rule".to_string(),
                        mode: "include".to_string(),
                        stable_key: "DOMAIN-SUFFIX,github.com".to_string(),
                        label: "DOMAIN-SUFFIX,github.com".to_string(),
                    },
                    SavedFilterChip {
                        kind: "keyword".to_string(),
                        mode: "exclude".to_string(),
                        stable_key: "Google".to_string(),
                        label: "Google".to_string(),
                    },
                ],
            },
            created_at: 0,
            updated_at: 0,
        };

        let procs = quick_search_entities(&conn, "WebKit.Networking", None, 30).unwrap();
        assert!(procs
            .iter()
            .any(|item| item.kind == "process" && item.id == Some(proc_id)));

        let saved = upsert_saved_view(&conn, view, 1_750_000_000).unwrap();
        assert!(!saved.id.is_empty());
        assert_eq!(saved.tags, vec!["AI".to_string(), "git".to_string()]);
        assert!(!saved.config.is_fixed_date);

        let all = list_saved_views(&conn).unwrap();
        assert_eq!(all.len(), 1);

        let res = resolve_saved_view_chips(&conn, &saved.config.chips).unwrap();
        assert_eq!(res.resolved.len(), 6);
        assert_eq!(res.expired.len(), 1);
        assert_eq!(res.expired[0].stable_key, "gc-expired.example.com");

        assert_eq!(res.resolved[0].id, Some(app_id));
        assert_eq!(res.resolved[1].id, Some(proc_id));
        assert_eq!(res.resolved[2].id, Some(dom_id));
        assert_eq!(res.resolved[4].id, Some(rule_id));
        assert_eq!(res.resolved[5].kind, "keyword");
        assert_eq!(res.resolved[5].mode, "exclude");
        assert_eq!(res.resolved[5].value, "google");
        assert_eq!(res.resolved[5].label, "Google");

        assert!(delete_saved_view(&conn, &saved.id).unwrap());
        assert!(list_saved_views(&conn).unwrap().is_empty());
    }

    #[test]
    fn quick_search_respects_30_item_cap_and_escapes_like_wildcards() {
        let conn = Connection::open_in_memory().unwrap();
        run_migrations(&conn).unwrap();
        let mut cache = DictCache::load(&conn).unwrap();

        {
            let mut tx = LazyDictTx::new(&conn);
            for i in 0..50 {
                let dom = format!("sub{i}.example.com");
                cache
                    .get_or_insert_domain(&mut tx, &dom, "example.com", false)
                    .unwrap();
            }
            cache
                .get_or_insert_app(&mut tx, "com.test.app", "100%_RealApp", None, None, None)
                .unwrap();
            tx.commit().unwrap();
        }

        // Requesting 100 must still clamp strictly to 30
        let broad = quick_search_entities(&conn, "example", None, 100).unwrap();
        assert!(broad.len() <= 30);
        assert_eq!(
            broad.len(),
            10,
            "single-category cap during multi-category search"
        );

        let domain_only = quick_search_entities(&conn, "example", Some("domain"), 100).unwrap();
        assert_eq!(domain_only.len(), 30);

        // Literal `%` and `_` in query must not act as wildcards
        let special = quick_search_entities(&conn, "100%_", Some("app"), 30).unwrap();
        assert_eq!(special.len(), 1);
        assert_eq!(special[0].name, "100%_RealApp");
    }
}
