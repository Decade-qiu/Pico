import type { ProxyNodeDto } from "../ipc/types";

export type ClashRuleFormat = "yaml" | "plain";

export type ClashRuleSpec =
  | { kind: "domain_suffix"; value: string }
  | { kind: "domain"; value: string }
  | { kind: "ip_single"; value: string }
  | { kind: "ip_cidr"; value: string }
  | { kind: "process"; value: string }
  | { kind: "process_list"; values: string[] };

export interface ChainDivergence {
  group: string;
  observedNext: string;
  currentNow: string;
}

const RULE_FORMAT_STORAGE_KEY = "pico.clashRuleFormat";

export function loadRuleFormatPreference(): ClashRuleFormat {
  if (typeof localStorage === "undefined") return "yaml";
  return localStorage.getItem(RULE_FORMAT_STORAGE_KEY) === "plain" ? "plain" : "yaml";
}

export function saveRuleFormatPreference(fmt: ClashRuleFormat): void {
  if (typeof localStorage === "undefined") return;
  localStorage.setItem(RULE_FORMAT_STORAGE_KEY, fmt);
}

export function isIpv6Literal(value: string): boolean {
  const clean = value.trim().replace(/^\[|\]$/g, "");
  return clean.includes(":");
}

export function isIpLiteral(value: string): boolean {
  const clean = value.trim().replace(/^\[|\]$/g, "");
  if (!clean) return false;
  if (clean.includes(":")) {
    return /^[0-9a-f:]+$/i.test(clean);
  }
  return /^\d{1,3}(\.\d{1,3}){3}$/.test(clean);
}

function wrapLine(ruleBody: string, format: ClashRuleFormat): string {
  return format === "yaml" ? `- ${ruleBody}` : ruleBody;
}

export function buildClashRuleLines(
  spec: ClashRuleSpec,
  policyTarget: string,
  format: ClashRuleFormat = "yaml"
): string {
  const target = policyTarget.trim() || "DIRECT";

  switch (spec.kind) {
    case "domain_suffix": {
      const dom = spec.value.trim().replace(/^\.+|\.+$/g, "");
      if (!dom) return "";
      if (isIpLiteral(dom)) {
        return buildClashRuleLines({ kind: "ip_single", value: dom }, target, format);
      }
      return wrapLine(`DOMAIN-SUFFIX,${dom},${target}`, format);
    }
    case "domain": {
      const dom = spec.value.trim().replace(/^\.+|\.+$/g, "");
      if (!dom) return "";
      if (isIpLiteral(dom)) {
        return buildClashRuleLines({ kind: "ip_single", value: dom }, target, format);
      }
      return wrapLine(`DOMAIN,${dom},${target}`, format);
    }
    case "ip_single": {
      const ip = spec.value.trim().replace(/^\[|\]$/g, "");
      if (!ip) return "";
      if (isIpv6Literal(ip)) {
        const cidr = ip.includes("/") ? ip : `${ip}/128`;
        return wrapLine(`IP-CIDR6,${cidr},${target},no-resolve`, format);
      }
      const cidr = ip.includes("/") ? ip : `${ip}/32`;
      return wrapLine(`IP-CIDR,${cidr},${target},no-resolve`, format);
    }
    case "ip_cidr": {
      const cidr = spec.value.trim();
      if (!cidr) return "";
      if (isIpv6Literal(cidr)) {
        return wrapLine(`IP-CIDR6,${cidr},${target},no-resolve`, format);
      }
      return wrapLine(`IP-CIDR,${cidr},${target},no-resolve`, format);
    }
    case "process": {
      const proc = spec.value.trim();
      if (!proc) return "";
      return wrapLine(`PROCESS-NAME,${proc},${target}`, format);
    }
    case "process_list": {
      const seen = new Set<string>();
      const lines: string[] = [];
      for (const raw of spec.values) {
        const proc = raw.trim();
        if (!proc || seen.has(proc)) continue;
        seen.add(proc);
        lines.push(wrapLine(`PROCESS-NAME,${proc},${target}`, format));
      }
      return lines.join("\n");
    }
  }
}

export function buildPolicyTargetChoices(
  groups: ProxyNodeDto[] | undefined,
  extraEntryGroups: string[] = []
): string[] {
  const out: string[] = ["DIRECT", "PROXY"];
  const seen = new Set<string>(out.map((s) => s.toUpperCase()));
  const push = (name?: string | null) => {
    const clean = (name ?? "").trim();
    if (!clean) return;
    const upper = clean.toUpperCase();
    if (
      upper === "GLOBAL" ||
      upper === "__UNKNOWN__" ||
      upper === "REJECT" ||
      upper === "PASS" ||
      upper === "COMPATIBLE" ||
      seen.has(upper)
    ) {
      return;
    }
    seen.add(upper);
    out.push(clean);
  };

  for (const g of extraEntryGroups) push(g);
  if (groups) {
    for (const g of groups) {
      if (out.length >= 8) break;
      push(g.name);
    }
  }
  return out;
}

export function detectChainDivergences(
  chainFull: string,
  groups: ProxyNodeDto[] | undefined
): ChainDivergence[] {
  if (!chainFull || !groups || groups.length === 0) return [];
  const parts = chainFull
    .split(" > ")
    .map((s) => s.trim())
    .filter(Boolean);
  if (parts.length < 2) return [];

  const groupMap = new Map<string, ProxyNodeDto>();
  for (const g of groups) {
    groupMap.set(g.name, g);
  }

  const diffs: ChainDivergence[] = [];
  for (let i = 0; i < parts.length - 1; i++) {
    const g = groupMap.get(parts[i]);
    if (g && g.now && g.now !== parts[i + 1]) {
      diffs.push({
        group: g.name,
        observedNext: parts[i + 1],
        currentNow: g.now,
      });
    }
  }
  return diffs;
}

export function isUnknownToken(value?: string | null): boolean {
  return (value ?? "").trim() === "__UNKNOWN__";
}
