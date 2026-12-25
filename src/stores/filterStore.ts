import { createMemo, createSignal } from "solid-js";
import type { DomainMode, ProxyMode, TrafficFilter, TrafficScope } from "../ipc/types";

export type TimePreset = "1m" | "1h" | "today" | "7d" | "30d";
export type ChartScaleMode = "log" | "linear";

export interface FilterChip {
  kind: "app" | "process" | "domain" | "exitNode" | "entryGroup" | "rule";
  mode?: "include" | "exclude";
  id?: number;
  value: string;
  label: string;
}

const [preset, setPreset] = createSignal<TimePreset>("today");
const [trafficScope, setTrafficScope] = createSignal<TrafficScope>("proxy");
const [domainMode, setDomainMode] = createSignal<DomainMode>("root");
const [proxyMode, setProxyMode] = createSignal<ProxyMode>("exit");
const [chartScale, setChartScale] = createSignal<ChartScaleMode>("log");
const [livePaused, setLivePaused] = createSignal<boolean>(false);
const [chips, setChips] = createSignal<FilterChip[]>([]);
const [customRange, setCustomRange] = createSignal<[number, number] | null>(null);
const [refreshTick, setRefreshTick] = createSignal<number>(0);

function computeRange(p: TimePreset): [number, number] {
  const now = Math.floor(Date.now() / 1000);
  if (p === "1m") return [now - 59, now];
  const currentMin = now - (now % 60);
  // Half-open [start, end) upper bound so SQLite `bucket_ts < end_ts` includes the live minute
  // without leaking into the next whole minute/hour/day bucket on boundary seconds.
  const endExclusive = now + 1;
  if (p === "1h") return [currentMin - 59 * 60, endExclusive];
  if (p === "today") {
    const d = new Date();
    d.setHours(0, 0, 0, 0);
    return [Math.floor(d.getTime() / 1000), endExclusive];
  }
  if (p === "30d") return [currentMin - (30 * 86400 - 60), endExclusive];
  return [currentMin - (7 * 86400 - 60), endExclusive];
}

export function selectPreset(p: TimePreset) {
  setCustomRange(null);
  setPreset(p);
}

export function selectZoomRange(startTs: number, endTs: number) {
  if (endTs - startTs >= 15) {
    setCustomRange([Math.floor(startTs), Math.floor(endTs)]);
  }
}

export function toggleChip(chip: FilterChip) {
  const mode = chip.mode ?? "include";
  setChips((prev) => {
    const exactIdx = prev.findIndex(
      (c) => c.kind === chip.kind && c.value === chip.value && (c.mode ?? "include") === mode
    );
    if (exactIdx >= 0) {
      return prev.filter((_, idx) => idx !== exactIdx);
    }
    // Replace any opposite-mode chip on the same entity so include/exclude never conflict
    const cleaned = prev.filter((c) => !(c.kind === chip.kind && c.value === chip.value));
    return [...cleaned, { ...chip, mode }];
  });
}

export function addExcludeChip(chip: Omit<FilterChip, "mode">) {
  toggleChip({ ...chip, mode: "exclude" });
}

export function removeChip(chip: FilterChip) {
  const mode = chip.mode ?? "include";
  setChips((prev) =>
    prev.filter(
      (c) => !(c.kind === chip.kind && c.value === chip.value && (c.mode ?? "include") === mode)
    )
  );
}

export function clearAllChips() {
  setChips([]);
  setCustomRange(null);
}

export function bumpRefresh() {
  setRefreshTick((n) => n + 1);
}

export const activeTrafficFilter = createMemo<TrafficFilter>(() => {
  void refreshTick();
  const range = customRange() ?? computeRange(preset());
  const currentChips = chips();
  const scope = trafficScope();

  return {
    startTs: range[0],
    endTs: range[1],
    onlyProxy: scope === "proxy",
    trafficScope: scope,
    includeApps: currentChips
      .filter((c) => c.kind === "app" && (c.mode ?? "include") === "include" && c.id !== undefined)
      .map((c) => c.id!),
    excludeApps: currentChips
      .filter((c) => c.kind === "app" && c.mode === "exclude" && c.id !== undefined)
      .map((c) => c.id!),
    includeProcesses: currentChips
      .filter(
        (c) => c.kind === "process" && (c.mode ?? "include") === "include" && c.id !== undefined
      )
      .map((c) => c.id!),
    excludeProcesses: currentChips
      .filter((c) => c.kind === "process" && c.mode === "exclude" && c.id !== undefined)
      .map((c) => c.id!),
    includeDomains: currentChips
      .filter((c) => c.kind === "domain" && (c.mode ?? "include") === "include")
      .map((c) => c.value),
    excludeDomains: currentChips
      .filter((c) => c.kind === "domain" && c.mode === "exclude")
      .map((c) => c.value),
    includeExitNodes: currentChips
      .filter((c) => c.kind === "exitNode" && (c.mode ?? "include") === "include")
      .map((c) => c.value),
    excludeExitNodes: currentChips
      .filter((c) => c.kind === "exitNode" && c.mode === "exclude")
      .map((c) => c.value),
    includeEntryGroups: currentChips
      .filter((c) => c.kind === "entryGroup" && (c.mode ?? "include") === "include")
      .map((c) => c.value),
    includeRules: currentChips
      .filter((c) => c.kind === "rule" && (c.mode ?? "include") === "include" && c.id !== undefined)
      .map((c) => c.id!),
  };
});

export {
  chartScale,
  chips,
  customRange,
  domainMode,
  livePaused,
  preset,
  proxyMode,
  setChartScale,
  setDomainMode,
  setLivePaused,
  setProxyMode,
  setTrafficScope,
  trafficScope,
};
