use serde::{Deserialize, Serialize};
use serde_yaml::{Mapping, Sequence, Value};
use std::collections::{HashMap, HashSet};

pub const BUILTIN_RULE_TARGETS: &[&str] = &["DIRECT", "REJECT", "REJECT-DROP", "PASS"];

const NO_RESOLVE_TYPES: &[&str] = &[
    "IP-CIDR",
    "IP-CIDR6",
    "GEOIP",
    "IP-ASN",
    "SRC-IP-CIDR",
    "SRC-IP-CIDR6",
];

fn default_true() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RulePosition {
    #[default]
    Top,
    BeforeMatch,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PicoRule {
    pub id: String,
    #[serde(default)]
    pub position: RulePosition,
    pub rule_type: String,
    pub value: String,
    pub target: String,
    #[serde(default)]
    pub no_resolve: bool,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RuleDiagnosticKind {
    InvalidRule,
    MissingTarget,
    Duplicate,
    Shadowed,
    ShadowedByMatch,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RuleDiagnostic {
    pub kind: RuleDiagnosticKind,
    pub severity: String, // "error" | "warning"
    pub scope: Option<String>,
    pub rule_id: Option<String>,
    pub line_number: usize,
    pub rule: String,
    pub target: Option<String>,
    pub shadowed_by_line: Option<usize>,
    pub shadowed_by_rule: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RulePlacement {
    pub id: String,
    pub scope: String, // "profile" | "global"
    pub line_number: usize,
    pub rule: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PicoRulesReport {
    pub placements: Vec<RulePlacement>,
    pub diagnostics: Vec<RuleDiagnostic>,
    pub first_match_line: Option<usize>,
}

impl PicoRulesReport {
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.severity == "error")
    }
}

pub fn normalize_rule_type(raw: &str) -> Option<String> {
    let clean = raw.trim().to_ascii_uppercase();
    if clean.is_empty()
        || clean.len() > 32
        || clean == "MATCH"
        || clean == "FINAL"
        || !clean
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
    {
        return None;
    }
    Some(clean)
}

pub fn supports_no_resolve(rule_type: &str) -> bool {
    NO_RESOLVE_TYPES.contains(&rule_type.to_ascii_uppercase().as_str())
}

pub fn validate_rule_syntax(rule: &PicoRule) -> Result<String, String> {
    let rule_type =
        normalize_rule_type(&rule.rule_type).ok_or_else(|| "invalid_rule".to_owned())?;
    let value = rule.value.trim();
    let target = rule.target.trim();
    if value.is_empty()
        || target.is_empty()
        || value.len() > 512
        || target.len() > 128
        || value.contains([',', '\n', '\r', '\0'])
        || target.contains([',', '\n', '\r', '\0'])
    {
        return Err("invalid_rule".into());
    }
    if rule.no_resolve && supports_no_resolve(&rule_type) {
        Ok(format!("{rule_type},{value},{target},no-resolve"))
    } else {
        Ok(format!("{rule_type},{value},{target}"))
    }
}

/// Extract all valid policy targets from a rendered Mihomo config mapping.
/// Builtins are always included; `PROXY` is NOT builtin and is included only
/// if it actually exists as a proxy or proxy-group.
pub fn valid_targets(config: &Mapping) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |name: &str| {
        let clean = name.trim();
        if !clean.is_empty() && seen.insert(clean.to_owned()) {
            out.push(clean.to_owned());
        }
    };

    for builtin in BUILTIN_RULE_TARGETS {
        push(builtin);
    }
    if let Some(Value::Sequence(groups)) = config.get("proxy-groups") {
        for group in groups {
            if let Some(name) = group
                .as_mapping()
                .and_then(|map| map.get("name"))
                .and_then(Value::as_str)
            {
                push(name);
            }
        }
    }
    if let Some(Value::Sequence(proxies)) = config.get("proxies") {
        for proxy in proxies {
            let name = match proxy {
                Value::Mapping(map) => map.get("name").and_then(Value::as_str),
                Value::String(name) => Some(name.as_str()),
                _ => None,
            };
            if let Some(name) = name {
                push(name);
            }
        }
    }
    out
}

pub fn intersect_targets(target_lists: &[Vec<String>]) -> Vec<String> {
    if target_lists.is_empty() {
        return BUILTIN_RULE_TARGETS
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
    }
    let mut common: Vec<String> = target_lists[0].clone();
    for list in &target_lists[1..] {
        let set: HashSet<&str> = list.iter().map(String::as_str).collect();
        common.retain(|item| set.contains(item.as_str()));
    }
    common
}

fn is_match_rule(line: &str) -> bool {
    let head = line.split(',').next().unwrap_or("").trim();
    head.eq_ignore_ascii_case("MATCH")
}

#[derive(Clone, Debug)]
struct ParsedRule<'a> {
    kind: String,
    value: String,
    raw: &'a str,
}

fn parse_rule_line(line: &str) -> Option<ParsedRule<'_>> {
    let mut parts = line.split(',');
    let kind = parts.next()?.trim().to_ascii_uppercase();
    if kind.is_empty() {
        return None;
    }
    let value = if kind == "MATCH" {
        String::new()
    } else {
        parts.next().unwrap_or("").trim().to_ascii_lowercase()
    };
    Some(ParsedRule {
        kind,
        value,
        raw: line,
    })
}

fn domain_is_shadowed(
    earlier_kind: &str,
    earlier_val: &str,
    later_kind: &str,
    later_val: &str,
) -> bool {
    if earlier_val.is_empty() || later_val.is_empty() {
        return false;
    }
    let later_is_domain = matches!(later_kind, "DOMAIN" | "DOMAIN-SUFFIX");
    if !later_is_domain {
        return false;
    }
    match earlier_kind {
        "DOMAIN-SUFFIX" => {
            later_val == earlier_val
                || later_val
                    .strip_suffix(earlier_val)
                    .is_some_and(|prefix| prefix.ends_with('.'))
        }
        "DOMAIN-KEYWORD" => later_val.contains(earlier_val),
        _ => false,
    }
}

/// Apply independent Pico rules (local + global) after all other enhancements
/// and before managed-field normalization & final validation.
///
/// Exact ordering:
/// - `local_top` -> `global_top` -> `existing[..first_match]`
///   -> `local_before_match` -> `global_before_match` -> `existing[first_match..]`
///
/// If `existing` has no `MATCH`, `BeforeMatch` rules land at the end of `existing`.
pub fn apply_pico_rules(
    mut config: Mapping,
    local_rules: &[PicoRule],
    global_rules: &[PicoRule],
) -> (Mapping, PicoRulesReport) {
    let targets: HashSet<String> = valid_targets(&config).into_iter().collect();
    let mut report = PicoRulesReport::default();

    let existing: Vec<String> = config
        .get("rules")
        .and_then(Value::as_sequence)
        .map(|seq| {
            seq.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let mut local_top = Vec::new();
    let mut local_before = Vec::new();
    let mut global_top = Vec::new();
    let mut global_before = Vec::new();

    for (scope, rules, top_out, before_out) in [
        ("profile", local_rules, &mut local_top, &mut local_before),
        ("global", global_rules, &mut global_top, &mut global_before),
    ] {
        for rule in rules {
            if !rule.enabled {
                continue;
            }
            match validate_rule_syntax(rule) {
                Ok(line) => {
                    let entry = (scope, rule, line);
                    match rule.position {
                        RulePosition::Top => top_out.push(entry),
                        RulePosition::BeforeMatch => before_out.push(entry),
                    }
                }
                Err(_) => {
                    report.diagnostics.push(RuleDiagnostic {
                        kind: RuleDiagnosticKind::InvalidRule,
                        severity: "error".into(),
                        scope: Some(scope.into()),
                        rule_id: Some(rule.id.clone()),
                        line_number: 0,
                        rule: format!("{},{},{}", rule.rule_type, rule.value, rule.target),
                        target: Some(rule.target.clone()),
                        shadowed_by_line: None,
                        shadowed_by_rule: None,
                    });
                }
            }
        }
    }

    let first_match_in_existing = existing.iter().position(|line| is_match_rule(line));
    let split_at = first_match_in_existing.unwrap_or(existing.len());

    #[derive(Clone, Copy)]
    struct RuleOrigin<'a> {
        scope: &'a str,
        id: &'a str,
        target: &'a str,
    }

    // Build final rules list and track origin for each entry.
    let mut final_lines: Vec<(String, Option<RuleOrigin<'_>>)> = Vec::with_capacity(
        existing.len()
            + local_top.len()
            + global_top.len()
            + local_before.len()
            + global_before.len(),
    );

    for (scope, rule, line) in local_top.into_iter().chain(global_top) {
        final_lines.push((
            line,
            Some(RuleOrigin {
                scope,
                id: rule.id.as_str(),
                target: rule.target.trim(),
            }),
        ));
    }
    for line in &existing[..split_at] {
        final_lines.push((line.clone(), None));
    }
    for (scope, rule, line) in local_before.into_iter().chain(global_before) {
        final_lines.push((
            line,
            Some(RuleOrigin {
                scope,
                id: rule.id.as_str(),
                target: rule.target.trim(),
            }),
        ));
    }
    for line in &existing[split_at..] {
        final_lines.push((line.clone(), None));
    }

    // Check placements, target validity, duplicates, and shadowing across final rules.
    let mut first_match_line: Option<(usize, String)> = None;
    let mut seen_exact: HashMap<String, (usize, String)> = HashMap::new();
    let mut seen_key: HashMap<(String, String), (usize, String)> = HashMap::new();
    let mut broad_domain_rules: Vec<(usize, String, String, String)> = Vec::new(); // (line_no, kind, value, raw)

    for (idx, (line, origin)) in final_lines.iter().enumerate() {
        let line_no = idx + 1;
        if let Some(o) = origin {
            report.placements.push(RulePlacement {
                id: o.id.to_owned(),
                scope: o.scope.to_owned(),
                line_number: line_no,
                rule: line.clone(),
            });
            if !targets.contains(o.target) {
                report.diagnostics.push(RuleDiagnostic {
                    kind: RuleDiagnosticKind::MissingTarget,
                    severity: "error".into(),
                    scope: Some(o.scope.to_owned()),
                    rule_id: Some(o.id.to_owned()),
                    line_number: line_no,
                    rule: line.clone(),
                    target: Some(o.target.to_owned()),
                    shadowed_by_line: None,
                    shadowed_by_rule: None,
                });
            }
        }

        let Some(parsed) = parse_rule_line(line) else {
            continue;
        };

        // Check shadowed by earlier MATCH (applies to any rule, including legacy append after MATCH)
        if let Some((match_line, match_raw)) = &first_match_line {
            if parsed.kind != "MATCH" {
                report.diagnostics.push(RuleDiagnostic {
                    kind: RuleDiagnosticKind::ShadowedByMatch,
                    severity: "warning".into(),
                    scope: origin.map(|o| o.scope.to_owned()),
                    rule_id: origin.map(|o| o.id.to_owned()),
                    line_number: line_no,
                    rule: line.clone(),
                    target: origin.map(|o| o.target.to_owned()),
                    shadowed_by_line: Some(*match_line),
                    shadowed_by_rule: Some(match_raw.clone()),
                });
            }
        } else if parsed.kind == "MATCH" {
            first_match_line = Some((line_no, line.clone()));
            report.first_match_line = Some(line_no);
        }

        // Duplicate / same matcher check (report for Pico rules, or when a Pico rule shadows an existing one)
        let norm_line = line.trim().to_ascii_lowercase();
        let matcher_key = (parsed.kind.clone(), parsed.value.clone());

        if let Some((prev_line, prev_raw)) = seen_exact.get(&norm_line) {
            if origin.is_some()
                || report
                    .placements
                    .iter()
                    .any(|p| p.line_number == *prev_line)
            {
                report.diagnostics.push(RuleDiagnostic {
                    kind: RuleDiagnosticKind::Duplicate,
                    severity: "warning".into(),
                    scope: origin.map(|o| o.scope.to_owned()),
                    rule_id: origin.map(|o| o.id.to_owned()),
                    line_number: line_no,
                    rule: line.clone(),
                    target: origin.map(|o| o.target.to_owned()),
                    shadowed_by_line: Some(*prev_line),
                    shadowed_by_rule: Some(prev_raw.clone()),
                });
            }
        } else if !parsed.value.is_empty() {
            if let Some((prev_line, prev_raw)) = seen_key.get(&matcher_key) {
                if origin.is_some()
                    || report
                        .placements
                        .iter()
                        .any(|p| p.line_number == *prev_line)
                {
                    report.diagnostics.push(RuleDiagnostic {
                        kind: RuleDiagnosticKind::Shadowed,
                        severity: "warning".into(),
                        scope: origin.map(|o| o.scope.to_owned()),
                        rule_id: origin.map(|o| o.id.to_owned()),
                        line_number: line_no,
                        rule: line.clone(),
                        target: origin.map(|o| o.target.to_owned()),
                        shadowed_by_line: Some(*prev_line),
                        shadowed_by_rule: Some(prev_raw.clone()),
                    });
                }
            } else if origin.is_some() {
                // Only run O(broad) domain shadowing check for Pico rules so 10k+ rule configs stay fast.
                if let Some((prev_line, _, _, prev_raw)) = broad_domain_rules
                    .iter()
                    .find(|(_, ek, ev, _)| domain_is_shadowed(ek, ev, &parsed.kind, &parsed.value))
                {
                    report.diagnostics.push(RuleDiagnostic {
                        kind: RuleDiagnosticKind::Shadowed,
                        severity: "warning".into(),
                        scope: origin.map(|o| o.scope.to_owned()),
                        rule_id: origin.map(|o| o.id.to_owned()),
                        line_number: line_no,
                        rule: line.clone(),
                        target: origin.map(|o| o.target.to_owned()),
                        shadowed_by_line: Some(*prev_line),
                        shadowed_by_rule: Some(prev_raw.clone()),
                    });
                }
            }
        }

        seen_exact
            .entry(norm_line)
            .or_insert_with(|| (line_no, parsed.raw.to_owned()));
        if !parsed.value.is_empty() {
            seen_key
                .entry(matcher_key)
                .or_insert_with(|| (line_no, parsed.raw.to_owned()));
            if matches!(parsed.kind.as_str(), "DOMAIN-SUFFIX" | "DOMAIN-KEYWORD") {
                broad_domain_rules.push((
                    line_no,
                    parsed.kind,
                    parsed.value,
                    parsed.raw.to_owned(),
                ));
            }
        }
    }

    if !local_rules.is_empty() || !global_rules.is_empty() || config.contains_key("rules") {
        let seq: Sequence = final_lines
            .into_iter()
            .map(|(line, _)| Value::String(line))
            .collect();
        config.insert(Value::String("rules".into()), Value::Sequence(seq));
    }

    (config, report)
}

/// Detect top-level or nested keys where a Merge mapping replaces an existing array.
pub fn detect_merge_array_replacements(base: &Mapping, overlay: &Mapping) -> Vec<String> {
    let mut replaced = Vec::new();
    for (key, overlay_val) in overlay {
        let Some(key_str) = key.as_str() else {
            continue;
        };
        let lower_key = key_str.to_ascii_lowercase();
        let base_val = base.iter().find_map(|(bk, bv)| {
            bk.as_str()
                .filter(|s| s.eq_ignore_ascii_case(&lower_key))
                .map(|_| bv)
        });
        match (base_val, overlay_val) {
            (Some(Value::Sequence(_)), Value::Sequence(_)) => {
                replaced.push(lower_key);
            }
            (Some(Value::Mapping(base_map)), Value::Mapping(over_map)) => {
                for (sub_k, sub_v) in over_map {
                    let Some(sub_key) = sub_k.as_str() else {
                        continue;
                    };
                    if matches!(base_map.get(sub_k), Some(Value::Sequence(_)))
                        && matches!(sub_v, Value::Sequence(_))
                    {
                        replaced.push(format!("{lower_key}.{sub_key}"));
                    }
                }
            }
            _ => {}
        }
    }
    replaced.sort();
    replaced.dedup();
    replaced
}

/// Compute group names whose members or definitions changed between two configs.
pub fn diff_affected_groups(before: &Mapping, after: &Mapping) -> Vec<String> {
    let extract = |cfg: &Mapping| -> HashMap<String, Value> {
        cfg.get("proxy-groups")
            .and_then(Value::as_sequence)
            .into_iter()
            .flatten()
            .filter_map(|item| {
                let name = item
                    .as_mapping()
                    .and_then(|m| m.get("name"))
                    .and_then(Value::as_str)?;
                Some((name.to_owned(), item.clone()))
            })
            .collect()
    };
    let old = extract(before);
    let new = extract(after);
    let mut affected = Vec::new();
    for (name, val) in &new {
        if old.get(name) != Some(val) {
            affected.push(name.clone());
        }
    }
    for name in old.keys() {
        if !new.contains_key(name) {
            affected.push(name.clone());
        }
    }
    affected.sort();
    affected.dedup();
    affected
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: &str, pos: RulePosition, kind: &str, val: &str, target: &str) -> PicoRule {
        PicoRule {
            id: id.into(),
            position: pos,
            rule_type: kind.into(),
            value: val.into(),
            target: target.into(),
            no_resolve: false,
            enabled: true,
        }
    }

    #[test]
    fn exact_ordering_local_and_global_top_and_before_match() {
        let cfg: Mapping = serde_yaml::from_str(
            r#"
proxies:
  - {name: node1, type: ss}
proxy-groups:
  - {name: Auto, type: select, proxies: [node1]}
rules:
  - DOMAIN,a.test,DIRECT
  - MATCH,Auto
"#,
        )
        .unwrap();
        let local = vec![rule(
            "l1",
            RulePosition::Top,
            "DOMAIN",
            "local.test",
            "DIRECT",
        )];
        let global = vec![
            rule("g1", RulePosition::Top, "DOMAIN", "global.test", "DIRECT"),
            rule(
                "g2",
                RulePosition::BeforeMatch,
                "DOMAIN-SUFFIX",
                "before.test",
                "REJECT",
            ),
        ];
        let (out, report) = apply_pico_rules(cfg, &local, &global);
        let rules: Vec<&str> = out["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        // L -> G -> A -> B -> MATCH
        assert_eq!(
            rules,
            [
                "DOMAIN,local.test,DIRECT",
                "DOMAIN,global.test,DIRECT",
                "DOMAIN,a.test,DIRECT",
                "DOMAIN-SUFFIX,before.test,REJECT",
                "MATCH,Auto",
            ]
        );
        assert!(!report.has_errors());
        assert_eq!(report.first_match_line, Some(5));
        assert_eq!(report.placements[0].line_number, 1);
        assert_eq!(report.placements[1].line_number, 2);
        assert_eq!(report.placements[2].line_number, 4);
    }

    #[test]
    fn before_match_lands_at_end_when_no_match_and_ignores_final() {
        let cfg: Mapping =
            serde_yaml::from_str("rules:\n  - DOMAIN,a.test,DIRECT\n  - FINAL,DIRECT\n").unwrap();
        let global = vec![rule(
            "g1",
            RulePosition::BeforeMatch,
            "DOMAIN",
            "b.test",
            "REJECT",
        )];
        let (out, report) = apply_pico_rules(cfg, &[], &global);
        let rules: Vec<&str> = out["rules"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(
            rules,
            [
                "DOMAIN,a.test,DIRECT",
                "FINAL,DIRECT",
                "DOMAIN,b.test,REJECT",
            ]
        );
        assert_eq!(report.first_match_line, None);
        assert_eq!(report.placements[0].line_number, 3);
    }

    #[test]
    fn missing_target_rejects_fake_proxy_and_reports_error() {
        let cfg: Mapping = serde_yaml::from_str(
            "proxy-groups:\n  - {name: RealGroup, type: select, proxies: [DIRECT]}\nrules:\n  - MATCH,RealGroup\n",
        )
        .unwrap();
        // PROXY is NOT builtin!
        let global = vec![rule(
            "g1",
            RulePosition::BeforeMatch,
            "DOMAIN",
            "x.test",
            "PROXY",
        )];
        let (_, report) = apply_pico_rules(cfg, &[], &global);
        assert!(report.has_errors());
        assert_eq!(report.diagnostics.len(), 1);
        assert_eq!(
            report.diagnostics[0].kind,
            RuleDiagnosticKind::MissingTarget
        );
        assert_eq!(report.diagnostics[0].target.as_deref(), Some("PROXY"));
    }

    #[test]
    fn detects_duplicates_domain_shadowing_and_rules_after_match() {
        let cfg: Mapping = serde_yaml::from_str(
            r#"
rules:
  - DOMAIN-SUFFIX,example.org,DIRECT
  - MATCH,DIRECT
  - DOMAIN,after-match.test,REJECT
"#,
        )
        .unwrap();
        let local = vec![
            rule(
                "r1",
                RulePosition::BeforeMatch,
                "DOMAIN",
                "sub.example.org",
                "REJECT",
            ),
            rule(
                "r2",
                RulePosition::BeforeMatch,
                "DOMAIN-SUFFIX",
                "example.org",
                "DIRECT",
            ),
        ];
        let (_, report) = apply_pico_rules(cfg, &local, &[]);
        assert!(!report.has_errors());
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.kind == RuleDiagnosticKind::Shadowed && d.rule_id.as_deref() == Some("r1")));
        assert!(
            report
                .diagnostics
                .iter()
                .any(|d| d.kind == RuleDiagnosticKind::Duplicate
                    && d.rule_id.as_deref() == Some("r2"))
        );
        assert!(report
            .diagnostics
            .iter()
            .any(|d| d.kind == RuleDiagnosticKind::ShadowedByMatch));
    }

    #[test]
    fn detects_merge_array_replacements_and_target_intersection() {
        let base: Mapping =
            serde_yaml::from_str("rules: [a]\ndns:\n  nameserver: [1.1.1.1]\n  enable: true\n")
                .unwrap();
        let overlay: Mapping =
            serde_yaml::from_str("rules: [b]\ndns:\n  nameserver: [8.8.8.8]\n").unwrap();
        assert_eq!(
            detect_merge_array_replacements(&base, &overlay),
            vec!["dns.nameserver", "rules"]
        );
        let inter = intersect_targets(&[
            vec!["DIRECT".into(), "REJECT".into(), "Auto".into(), "HK".into()],
            vec!["DIRECT".into(), "REJECT".into(), "Auto".into(), "US".into()],
        ]);
        assert_eq!(inter, vec!["DIRECT", "REJECT", "Auto"]);
    }
}
