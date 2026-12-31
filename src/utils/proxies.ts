import type { ProxyNodeDto, ProxySortMode, RoutingMode } from "../ipc/types";

export const GROUP_PAGE_SIZE = 48;
export const DELAY_BATCH_MS = 180;
export const ROUTING_MODES: readonly RoutingMode[] = ["rule", "direct", "global"] as const;

export function normalizeRoutingMode(raw?: string | null): RoutingMode {
  const lower = (raw ?? "").trim().toLowerCase();
  if (lower === "direct") return "direct";
  if (lower === "global") return "global";
  return "rule";
}

export function formatRoutingModeDisplay(mode: RoutingMode): "Rule" | "Direct" | "Global" {
  if (mode === "direct") return "Direct";
  if (mode === "global") return "Global";
  return "Rule";
}

export function nextQuickToggleMode(current: RoutingMode): RoutingMode {
  return current === "rule" ? "direct" : "rule";
}

const BUILTIN_NODES = new Set(["DIRECT", "REJECT", "REJECT-DROP", "PASS", "COMPATIBLE"]);

export function isBuiltinNode(name: string): boolean {
  return BUILTIN_NODES.has(name.toUpperCase());
}

export function isNestedGroup(name: string, nodes: Record<string, ProxyNodeDto>): boolean {
  return (nodes[name]?.all.length ?? 0) > 0;
}

export function resolveFinalNodeName(
  name: string,
  nodes: Record<string, ProxyNodeDto>,
  depth = 0
): string | undefined {
  const entry = nodes[name];
  if (!entry?.now || entry.now === name) return undefined;
  if (depth < 4 && isNestedGroup(entry.now, nodes)) {
    return resolveFinalNodeName(entry.now, nodes, depth + 1) ?? entry.now;
  }
  return entry.now;
}

export function resolveNodeDelay(
  name: string,
  nodes: Record<string, ProxyNodeDto>,
  getDelay: (nodeName: string) => number | undefined,
  depth = 0
): number | undefined {
  const entry = nodes[name];
  if (!entry) return undefined;
  // For nested policy groups whose active target exists in `nodes`, delegate to
  // the active leaf so latency and timeout state stay in sync without stale group cache.
  if (depth < 4 && entry.all.length > 0 && entry.now && entry.now !== name && nodes[entry.now]) {
    return resolveNodeDelay(entry.now, nodes, getDelay, depth + 1);
  }
  const d = getDelay(name);
  return d && d > 0 ? d : undefined;
}

export interface GroupFilterOptions {
  group: ProxyNodeDto;
  nodes: Record<string, ProxyNodeDto>;
  needle: string;
  hideUnavailable: boolean;
  favoritesOnly: boolean;
  favoriteNodesSet: ReadonlySet<string>;
  sortMode: ProxySortMode;
  getDelay: (nodeName: string) => number | undefined;
  isTimedOut: (nodeName: string) => boolean;
}

function memberPredicate(opts: Omit<GroupFilterOptions, "sortMode">) {
  const { group, nodes, needle, hideUnavailable, favoritesOnly, favoriteNodesSet, isTimedOut } = opts;
  const groupMatches = group.name.toLowerCase().includes(needle);
  return (name: string) => {
    if (favoritesOnly && !favoriteNodesSet.has(name)) return false;
    const nested = isNestedGroup(name, nodes);
    // No measurement is different from a failed one. Keep the current choice
    // reachable, including when a group test times out.
    if (hideUnavailable && name !== group.now && !nested && !isBuiltinNode(name) && isTimedOut(name)) {
      return false;
    }
    return groupMatches || name.toLowerCase().includes(needle)
      || (nodes[name]?.nodeType ?? "").toLowerCase().includes(needle)
      || (nested && (resolveFinalNodeName(name, nodes) ?? "").toLowerCase().includes(needle));
  };
}

export function groupMatchesFilter(opts: Omit<GroupFilterOptions, "sortMode">): boolean {
  return (!opts.needle && !opts.favoritesOnly) || opts.group.all.some(memberPredicate(opts));
}

export function filterAndSortGroupMembers(opts: GroupFilterOptions): string[] {
  const { group, nodes, needle, hideUnavailable, favoritesOnly, sortMode, getDelay } = opts;
  let members = needle || favoritesOnly || hideUnavailable
    ? group.all.filter(memberPredicate(opts))
    : group.all;

  if (sortMode === "delay_asc") {
    const indexMap = new Map(members.map((m, i) => [m, i]));
    const delayMap = new Map<string, number | undefined>();
    for (const m of members) {
      delayMap.set(m, resolveNodeDelay(m, nodes, getDelay));
    }
    members = [...members].sort((a, b) => {
      const da = delayMap.get(a);
      const db = delayMap.get(b);
      const aValid = da !== undefined && da > 0;
      const bValid = db !== undefined && db > 0;
      if (aValid && bValid) return da - db;
      if (aValid) return -1;
      if (bValid) return 1;
      return (indexMap.get(a) ?? 0) - (indexMap.get(b) ?? 0);
    });
  } else if (sortMode === "name_asc") {
    members = [...members].sort((a, b) => a.localeCompare(b));
  }

  return members;
}

export function pageLimitForIndex(
  index: number,
  currentLimit: number,
  pageSize = GROUP_PAGE_SIZE
): number {
  if (index < 0 || index < currentLimit) return currentLimit;
  return Math.ceil((index + 1) / pageSize) * pageSize;
}

/**
 * Leading-plus-trailing throttled batcher: flushes an isolated update immediately
 * (0ms perceived latency) and coalesces rapid bursts within `intervalMs` into one
 * single reactive store commit.
 */
export function createThrottledBatcher<K, V>(
  intervalMs: number,
  onFlush: (batch: Map<K, V>) => void
) {
  let pending = new Map<K, V>();
  let timer: ReturnType<typeof setTimeout> | undefined;
  let lastFlushAt = 0;

  const flushNow = () => {
    if (timer !== undefined) {
      clearTimeout(timer);
      timer = undefined;
    }
    if (pending.size === 0) return;
    const batch = pending;
    pending = new Map<K, V>();
    lastFlushAt = Date.now();
    onFlush(batch);
  };

  const schedule = () => {
    if (pending.size === 0) return;
    const elapsed = Date.now() - lastFlushAt;
    if (timer === undefined && elapsed >= intervalMs) {
      flushNow();
      return;
    }
    if (timer === undefined) {
      timer = setTimeout(flushNow, Math.max(1, intervalMs - elapsed));
    }
  };

  return {
    enqueue(key: K, value: V) {
      pending.set(key, value);
      schedule();
    },
    enqueueMany(entries: Iterable<[K, V]>) {
      for (const [k, v] of entries) {
        pending.set(k, v);
      }
      schedule();
    },
    clear() {
      if (timer !== undefined) {
        clearTimeout(timer);
        timer = undefined;
      }
      pending.clear();
    },
    pendingCount() {
      return pending.size;
    },
  };
}
