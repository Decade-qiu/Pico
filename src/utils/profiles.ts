import type { PicoRule, ProfileDocument, ProfileQuota, ProfileSummary } from "../ipc/types";

export const COMMON_RULE_TYPES = [
  "DOMAIN",
  "DOMAIN-SUFFIX",
  "DOMAIN-KEYWORD",
  "DOMAIN-REGEX",
  "IP-CIDR",
  "IP-CIDR6",
  "GEOIP",
  "GEOSITE",
  "PROCESS-NAME",
  "PROCESS-PATH",
  "DST-PORT",
  "SRC-PORT",
  "SRC-IP-CIDR",
  "RULE-SET",
  "NETWORK",
] as const;

const NO_RESOLVE_RULE_TYPES = new Set([
  "IP-CIDR",
  "IP-CIDR6",
  "GEOIP",
  "IP-ASN",
  "SRC-IP-CIDR",
  "SRC-IP-CIDR6",
]);

export function profileNames(items: Pick<ProfileSummary, "name" | "uid">[]) {
  const totals = new Map<string, number>();
  const names = new Map<string, string>();
  const counts = new Map<string, number>();
  for (const { name } of items) totals.set(name, (totals.get(name) ?? 0) + 1);
  for (const { uid, name } of items) {
    const n = (counts.get(name) ?? 0) + 1;
    counts.set(name, n);
    names.set(uid, totals.get(name) === 1 ? name : name + " · " + n);
  }
  return names;
}

export function profileQuota(quota?: ProfileQuota | null) {
  if (!quota || quota.total <= 0) return null;
  const used = quota.upload + quota.download;
  const percent = Math.max(0, Math.min(100, (used / quota.total) * 100));
  return {
    used,
    total: quota.total,
    percent,
    color:
      percent >= 95 ? "var(--status-danger)" : percent >= 80 ? "var(--status-warn)" : "var(--accent)",
  };
}

// Only edits to the downloaded file compete with a fresh subscription.
// Separate Rules, Merge and Script drafts survive a refresh independently.
export function hasFileConflict(file: ProfileDocument | null | undefined, text: string) {
  if (file?.incoming == null) return false;
  return file.baseline != null || file.draft != null || text !== file.saved;
}

export function validProfileUrl(value: string) {
  if (!/^https?:\/\/[^/\s]/i.test(value.trim()) || /\s/.test(value.trim())) return false;
  try {
    const url = new URL(value.trim());
    return !!url.hostname && !url.username && !url.password;
  } catch {
    return false;
  }
}

export function supportsNoResolve(ruleType: string): boolean {
  return NO_RESOLVE_RULE_TYPES.has(ruleType.trim().toUpperCase());
}

export function formatPicoRuleLine(rule: Pick<PicoRule, "ruleType" | "value" | "target" | "noResolve">): string {
  const type = rule.ruleType.trim().toUpperCase();
  const value = rule.value.trim();
  const target = rule.target.trim();
  if (rule.noResolve && supportsNoResolve(type)) {
    return `${type},${value},${target},no-resolve`;
  }
  return `${type},${value},${target}`;
}

export function isValidPicoRuleDraft(rule: Pick<PicoRule, "ruleType" | "value" | "target">): boolean {
  const type = rule.ruleType.trim().toUpperCase();
  const value = rule.value.trim();
  const target = rule.target.trim();
  if (!type || type === "MATCH" || type === "FINAL" || !/^[A-Z0-9-]+$/.test(type)) return false;
  if (!value || !target || value.length > 512 || target.length > 128) return false;
  if (/[,\r\n\0]/.test(value) || /[,\r\n\0]/.test(target)) return false;
  return true;
}

export function reorderList<T>(items: readonly T[], fromIndex: number, toIndex: number): T[] {
  if (
    fromIndex < 0 ||
    toIndex < 0 ||
    fromIndex >= items.length ||
    toIndex >= items.length ||
    fromIndex === toIndex
  ) {
    return [...items];
  }
  const next = [...items];
  const [moved] = next.splice(fromIndex, 1);
  next.splice(toIndex, 0, moved);
  return next;
}

export interface IndexedRuleRow {
  line: number;
  text: string;
}

export function filterIndexedRules(rules: readonly string[], query: string): IndexedRuleRow[] {
  const needle = query.trim().toLowerCase();
  const out: IndexedRuleRow[] = [];
  for (let i = 0; i < rules.length; i++) {
    const text = rules[i];
    if (!needle || text.toLowerCase().includes(needle)) {
      out.push({ line: i + 1, text });
    }
  }
  return out;
}

export interface LineDiffItem {
  kind: "add" | "del";
  text: string;
}

/**
 * Lightweight line-level delta summary for conflict previews (capped so huge files stay instant).
 */
export function computeSimpleLineDiff(before: string, after: string, maxItems = 200): LineDiffItem[] {
  const beforeLines = before.split(/\r?\n/);
  const afterLines = after.split(/\r?\n/);
  const beforeCounts = new Map<string, number>();
  const afterCounts = new Map<string, number>();
  for (const line of beforeLines) beforeCounts.set(line, (beforeCounts.get(line) ?? 0) + 1);
  for (const line of afterLines) afterCounts.set(line, (afterCounts.get(line) ?? 0) + 1);

  const out: LineDiffItem[] = [];
  for (const line of beforeLines) {
    const count = afterCounts.get(line) ?? 0;
    if (count > 0) {
      afterCounts.set(line, count - 1);
    } else if (line.trim().length > 0) {
      out.push({ kind: "del", text: line });
      if (out.length >= maxItems) return out;
    }
  }
  for (const line of afterLines) {
    const count = beforeCounts.get(line) ?? 0;
    if (count > 0) {
      beforeCounts.set(line, count - 1);
    } else if (line.trim().length > 0) {
      out.push({ kind: "add", text: line });
      if (out.length >= maxItems) return out;
    }
  }
  return out;
}

export function isProxyDownloadError(code: string): boolean {
  return ["system_proxy_unavailable", "pico_proxy_unavailable", "proxy_download"].includes(code);
}

export function isDownloadRecoverableError(code: string): boolean {
  return code === "download" || isProxyDownloadError(code);
}
