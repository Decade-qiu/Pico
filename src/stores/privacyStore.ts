import { createMemo, createRoot } from "solid-js";
import { locale } from "../i18n";
import { appSettings, updateAppSettingsPatch } from "./appStore";

type MaskCategory =
  | "app"
  | "process"
  | "domain"
  | "subdomain"
  | "ip"
  | "node"
  | "group"
  | "rule"
  | "keyword"
  | "subscription";

const MAX_REGISTRY_PER_CATEGORY = 5000;

const registries: Record<MaskCategory, Map<string, number>> = {
  app: new Map(),
  process: new Map(),
  domain: new Map(),
  subdomain: new Map(),
  ip: new Map(),
  node: new Map(),
  group: new Map(),
  rule: new Map(),
  keyword: new Map(),
  subscription: new Map(),
};

const BUILTIN_PROXY_KEYWORDS = new Set([
  "DIRECT",
  "REJECT",
  "REJECT-DROP",
  "REJECT-TINYGIF",
  "REJECT-NO-DROP",
  "PASS",
  "COMPATIBLE",
  "GLOBAL",
]);

const MULTI_PART_TLDS = new Set([
  "co.uk",
  "org.uk",
  "ac.uk",
  "com.cn",
  "net.cn",
  "org.cn",
  "gov.cn",
  "com.hk",
  "com.tw",
  "co.jp",
  "ne.jp",
  "or.jp",
  "com.au",
  "com.sg",
  "com.br",
  "co.kr",
]);

export const privacyMode = createRoot((dispose) => {
  import.meta.hot?.dispose(dispose);
  return createMemo(() => Boolean(appSettings().privacyMode));
});

export async function setPrivacyMode(enabled: boolean): Promise<void> {
  try {
    await updateAppSettingsPatch({ privacyMode: enabled });
  } catch {
    // ignore persistence errors in browser preview mode
  }
}

export function togglePrivacyMode(): void {
  void updateAppSettingsPatch((prev) => ({
    privacyMode: !prev.privacyMode,
  })).catch(() => {
    // ignore persistence errors in browser preview mode
  });
}

function getOrdinal(category: MaskCategory, rawKey: string): number {
  const map = registries[category];
  const key = rawKey.trim().toLowerCase() || "__empty__";
  const existing = map.get(key);
  if (existing !== undefined) return existing;
  if (map.size >= MAX_REGISTRY_PER_CATEGORY) {
    // Bounded memory (BG07): deterministically hash into 1..9999 without unbounded growth
    let h = 2166136261;
    for (let i = 0; i < key.length; i++) {
      h ^= key.charCodeAt(i);
      h = Math.imul(h, 16777619) >>> 0;
    }
    return (h % 9999) + 1;
  }
  const next = map.size + 1;
  map.set(key, next);
  return next;
}

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

function isIpAddress(host: string): boolean {
  const s = host.trim();
  if (!s) return false;
  if (s.includes(":")) return /^[0-9a-f:.[\]]+$/i.test(s);
  return /^\d{1,3}(\.\d{1,3}){3}$/.test(s);
}

function splitDomainParts(host: string): { root: string; sub: string | null } {
  const clean = host.trim().toLowerCase().replace(/\.+$/, "");
  const parts = clean.split(".").filter(Boolean);
  if (parts.length <= 2) {
    return { root: clean, sub: null };
  }
  const lastTwo = `${parts[parts.length - 2]}.${parts[parts.length - 1]}`;
  if (MULTI_PART_TLDS.has(lastTwo) && parts.length >= 3) {
    const root = parts.slice(-3).join(".");
    const sub = parts.length > 3 ? parts.slice(0, -3).join(".") : null;
    return { root, sub };
  }
  const root = parts.slice(-2).join(".");
  const sub = parts.slice(0, -2).join(".");
  return { root, sub };
}

export function maskAppName(name: string, stableKey?: string, force?: boolean): string {
  const active = force ?? privacyMode();
  if (!active || !name) return name;
  const ord = getOrdinal("app", stableKey || name);
  return locale() === "zh" ? `应用 ${pad2(ord)}` : `App ${pad2(ord)}`;
}

export function maskProcessName(proc: string, stableKey?: string, force?: boolean): string {
  const active = force ?? privacyMode();
  if (!active || !proc) return proc;
  // Handle combined "App · Process" labels cleanly
  if (proc.includes(" · ")) {
    const [appPart, procPart] = proc.split(" · ", 2);
    const keyParts = stableKey?.includes("\0") ? stableKey.split("\0", 2) : undefined;
    return `${maskAppName(appPart, keyParts?.[0], active)} · ${maskProcessName(
      procPart,
      stableKey || procPart,
      active
    )}`;
  }
  const ord = getOrdinal("process", stableKey || proc);
  return `proc-${pad2(ord)}`;
}

export function maskDomain(domain: string, force?: boolean): string {
  const active = force ?? privacyMode();
  if (!active || !domain) return domain;
  const trimmed = domain.trim();
  if (!trimmed || trimmed.toLowerCase() === "unknown") return trimmed;
  if (trimmed === "198.18.0.0/15") return trimmed;
  const slashIdx = trimmed.indexOf("/");
  if (slashIdx > 0) {
    const base = trimmed.slice(0, slashIdx);
    const prefixLen = trimmed.slice(slashIdx + 1);
    if (isIpAddress(base)) {
      const ord = getOrdinal("ip", trimmed);
      if (base.includes(":")) {
        return `2001:db8:${ord.toString(16)}::/${prefixLen}`;
      }
      const third = 100 + (ord % 150);
      return `198.51.${third}.0/${prefixLen}`;
    }
  }
  if (isIpAddress(trimmed)) {
    const ord = getOrdinal("ip", trimmed);
    if (trimmed.includes(":")) {
      return `2001:db8::${ord.toString(16)}`;
    }
    const last = ((ord - 1) % 250) + 1;
    const third = 100 + Math.floor((ord - 1) / 250);
    return `198.51.${third}.${last}`;
  }
  const { root, sub } = splitDomainParts(trimmed);
  const rootOrd = getOrdinal("domain", root);
  const maskedRoot = `domain-${pad2(rootOrd)}.example`;
  if (!sub) return maskedRoot;
  const subOrd = getOrdinal("subdomain", `${root}\0${sub}`);
  return `sub-${subOrd}.${maskedRoot}`;
}

export function maskProxyNode(name: string, force?: boolean): string {
  if (!name) return name;
  if (name.trim() === "__UNKNOWN__") {
    return locale() === "zh" ? "未知出口" : "Unknown Exit";
  }
  const active = force ?? privacyMode();
  if (!active) return name;
  const upper = name.trim().toUpperCase();
  if (BUILTIN_PROXY_KEYWORDS.has(upper)) return name;
  const ord = getOrdinal("node", name);
  return locale() === "zh" ? `节点 ${pad2(ord)}` : `Node ${pad2(ord)}`;
}

export function maskProxyGroup(name: string, force?: boolean): string {
  if (!name) return name;
  if (name.trim() === "__UNKNOWN__") {
    return locale() === "zh" ? "未知出口" : "Unknown Exit";
  }
  const active = force ?? privacyMode();
  if (!active) return name;
  const upper = name.trim().toUpperCase();
  if (BUILTIN_PROXY_KEYWORDS.has(upper)) return name;
  const ord = getOrdinal("group", name);
  return locale() === "zh" ? `策略组 ${pad2(ord)}` : `Group ${pad2(ord)}`;
}

export function maskProxyChain(chain: string, force?: boolean): string {
  if (!chain) return chain;
  if (chain.trim() === "__UNKNOWN__") {
    return locale() === "zh" ? "未知出口" : "Unknown Exit";
  }
  const active = force ?? privacyMode();
  if (!active) return chain;
  const parts = chain.split(" > ");
  return parts
    .map((seg, idx) =>
      idx === parts.length - 1
        ? maskProxyNode(seg.trim(), active)
        : maskProxyGroup(seg.trim(), active)
    )
    .join(" > ");
}

export function maskTargetGroups(groups: string, force?: boolean): string {
  const active = force ?? privacyMode();
  if (!active || !groups) return groups;
  return groups
    .split(" · ")
    .map((g) => maskProxyGroup(g.trim(), active))
    .join(" · ");
}

export function maskRule(ruleFull: string, force?: boolean): string {
  if (!ruleFull) return ruleFull;
  const trimmed = ruleFull.trim();
  if (trimmed === "__UNKNOWN__") {
    return locale() === "zh" ? "未知规则" : "Unknown Rule";
  }
  const active = force ?? privacyMode();
  if (!active) return ruleFull;
  const upper = trimmed.toUpperCase();
  if (upper === "MATCH" || upper === "FINAL") return trimmed;
  const commaIdx = trimmed.indexOf(",");
  if (commaIdx < 0) {
    const ord = getOrdinal("rule", trimmed);
    return `RULE-${pad2(ord)}`;
  }
  const ruleType = trimmed.slice(0, commaIdx).trim();
  const payload = trimmed.slice(commaIdx + 1).trim();
  const typeUpper = ruleType.toUpperCase();

  if (typeUpper === "GEOIP" && /^[A-Za-z]{2,4}$/.test(payload)) {
    return `${ruleType},${payload}`;
  }
  if (typeUpper.includes("DOMAIN")) {
    return `${ruleType},${maskDomain(payload, active)}`;
  }
  if (typeUpper.includes("IP-CIDR") || typeUpper.includes("IP_CIDR")) {
    const [ipPart, maskPart] = payload.split("/", 2);
    const maskedIp = maskDomain(ipPart, active);
    return maskPart ? `${ruleType},${maskedIp}/${maskPart}` : `${ruleType},${maskedIp}`;
  }
  if (typeUpper.includes("PROCESS")) {
    return `${ruleType},${maskProcessName(payload, payload, active)}`;
  }
  const ord = getOrdinal("rule", trimmed);
  return `${ruleType},target-${pad2(ord)}`;
}

export function maskSubscriptionName(name: string, force?: boolean): string {
  const active = force ?? privacyMode();
  if (!active || !name) return name;
  const ord = getOrdinal("subscription", name);
  return locale() === "zh" ? `订阅 ${pad2(ord)}` : `Subscription ${pad2(ord)}`;
}

export function maskUrl(rawUrl: string, force?: boolean): string {
  const active = force ?? privacyMode();
  if (!active || !rawUrl) return rawUrl;
  try {
    const u = new URL(rawUrl);
    if (u.hostname === "127.0.0.1" || u.hostname === "localhost") {
      return `${u.protocol}//${u.hostname}:****`;
    }
    return `${u.protocol}//masked.example/****`;
  } catch {
    return "http://masked.example:****";
  }
}

export function maskKeyword(keyword: string, force?: boolean): string {
  const active = force ?? privacyMode();
  if (!active || !keyword) return keyword;
  const ord = getOrdinal("keyword", keyword);
  return locale() === "zh" ? `关键词 ${pad2(ord)}` : `Keyword ${pad2(ord)}`;
}

export function maskChipDisplay(
  chip: {
    kind: "app" | "process" | "domain" | "exitNode" | "entryGroup" | "rule" | "keyword";
    value?: string;
    stableKey?: string;
    label: string;
  },
  force?: boolean
): string {
  const active = force ?? privacyMode();
  if (!active) return chip.label;
  switch (chip.kind) {
    case "app":
      return maskAppName(chip.label, chip.stableKey ?? chip.value, active);
    case "process":
      return maskProcessName(chip.label, chip.stableKey ?? chip.value, active);
    case "domain":
      return maskDomain(chip.label, active);
    case "exitNode":
      return maskProxyNode(chip.label, active);
    case "entryGroup":
      return maskProxyGroup(chip.label, active);
    case "rule":
      return maskRule(chip.label, active);
    case "keyword":
      return maskKeyword(chip.label, active);
  }
}
