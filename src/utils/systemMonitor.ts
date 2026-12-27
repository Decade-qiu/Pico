import type {
  InterfaceSample,
  Metric,
  MonitorPoint,
  NetworkPoint,
  ProcessRow,
  SystemSamples,
} from "../ipc/types";

export type Point = MonitorPoint;

export function appendPoint(data: Point[], point: Point[], maxGapMs = 1800): Point[] {
  if (!point.length) return data;
  const next = data.slice();
  for (const p of point) {
    const previous = next.at(-1)?.[0];
    if (previous !== undefined) {
      if (p[0] === previous) continue;
      if (p[0] < previous) next.length = 0;
      if (p[0] - previous > maxGapMs) next.push([previous + 1000, null, null]);
    }
    next.push(p);
  }
  const end = next.at(-1)?.[0] ?? 0;
  return next.slice(-300).filter(([ts]) => end - ts < 300000);
}

export function interfaceRates(rows: InterfaceSample[], key: string) {
  const selected = rows.filter((row) => (key ? row.key === key : row.physical));
  const valid = selected.filter((r) => r.up != null && r.down != null);
  return {
    missing: !selected.length,
    partial: valid.length > 0 && valid.length !== selected.length,
    down: valid.length ? valid.reduce((n, row) => n + row.down!, 0) : null,
    up: valid.length ? valid.reduce((n, row) => n + row.up!, 0) : null,
  };
}

export function memoryPercent(m: SystemSamples["memory"]) {
  const v = m?.value;
  return v && v.totalBytes > 0 ? (v.usedBytes / v.totalBytes) * 100 : null;
}

export function reorder(items: Metric[], from: Metric, to: Metric) {
  const copy = [...items];
  const a = copy.indexOf(from),
    b = copy.indexOf(to);
  if (a >= 0 && b >= 0) copy.splice(b, 0, ...copy.splice(a, 1));
  return copy;
}

export function networkSeries(rows: NetworkPoint[], key: string, maxGapMs = 1800) {
  return appendPoint(
    [],
    rows.map(([ts, rates]) => {
      const values = rates[key];
      return [ts, values?.[0] ?? null, values?.[1] ?? null];
    }),
    maxGapMs,
  );
}

export type Sort<K> = { key: K; desc: boolean };
export function nextSort<K>(prev: Sort<K>, key: K): Sort<K> {
  return { key, desc: prev.key === key ? !prev.desc : !["name", "user", "pid", "key"].includes(String(key)) };
}

export type InterfaceColumn = "key" | "up" | "down" | "rx" | "tx";
export function sortInterfaces(rows: InterfaceSample[], { key, desc }: Sort<InterfaceColumn>) {
  return rows.slice().sort((a, b) => {
    const x = a[key],
      y = b[key];
    if (x == null || y == null) return Number(x == null) - Number(y == null);
    // 64-bit interface counters arrive as unsigned decimal strings.
    let diff: number;
    if (key === "rx" || key === "tx") {
      const left = a[key],
        right = b[key];
      diff = left.length - right.length || left.localeCompare(right);
    } else if (key === "key") diff = a.key.localeCompare(b.key);
    else diff = Number(x) - Number(y);
    return (desc ? -diff : diff) || a.key.localeCompare(b.key);
  });
}

const processNames = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });
export function processRows(rows: ProcessRow[], query: string, { key, desc }: Sort<keyof ProcessRow>) {
  const term = query.trim().toLowerCase();
  return rows
    .filter(
      (r) =>
        !term ||
        r.name.toLowerCase().includes(term) ||
        r.executable?.toLowerCase().includes(term) ||
        r.user?.toLowerCase().includes(term) ||
        String(r.pid ?? "").includes(term),
    )
    .sort((a, b) => {
      const x = a[key],
        y = b[key];
      if (x == null || y == null) return Number(x == null) - Number(y == null);
      const diff = typeof x === "string" ? processNames.compare(x, String(y)) : x - Number(y);
      return (desc ? -diff : diff) || (a.pid ?? 0) - (b.pid ?? 0) || processNames.compare(a.name, b.name);
    });
}

export const PROCESS_GRACE_MS = 60_000;

// One outstanding timeout only. clear() invalidates in-flight callbacks so a late
// fire cannot collapse the process list after the user has already returned.
export function createExclusiveTimeout() {
  let id: ReturnType<typeof setTimeout> | undefined;
  let gen = 0;
  return {
    start(ms: number, fn: () => void) {
      this.clear();
      const token = gen;
      id = setTimeout(() => {
        if (token !== gen) return;
        id = undefined;
        fn();
      }, ms);
    },
    clear() {
      gen += 1;
      if (id !== undefined) {
        clearTimeout(id);
        id = undefined;
      }
    },
    pending() {
      return id !== undefined;
    },
  };
}

export function cpuTime(ms: number) {
  const two = (n: number) => String(n).padStart(2, "0");
  return [Math.floor(ms / 3600000), Math.floor(ms / 60000) % 60, Math.floor(ms / 1000) % 60]
    .map(two)
    .join(":");
}
