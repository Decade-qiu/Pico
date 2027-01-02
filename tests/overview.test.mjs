import { test } from "node:test";
import assert from "node:assert/strict";
import {
  coverageBarSpans,
  formatCoveragePercent,
  historyCoverageRuns,
  mergeUncollectedSegments,
} from "../src/utils/coverage.ts";
import {
  ConnectionsPage, ProxiesPage, PRELOAD_PRIORITY, createDebouncedFlusher, createIdlePreloadQueue,
  createNavigationScheduler, isPageLoaded, preloadPage, preloadTarget, scheduleAfterPaint, scheduleIdle,
} from "../src/utils/pageLoader.ts";
import { readAxisFont, readCachedChartTheme, readChartTheme, resetChartThemeCache } from "../src/utils/chartTheme.ts";
import { formatTrafficShare } from "../src/utils/format.ts";
import { csvCell } from "../src/utils/csv.ts";
import { appendPoint, cpuTime, createExclusiveTimeout, interfaceRates, memoryPercent, networkSeries, nextSort, processRows, reorder, sortInterfaces } from "../src/utils/systemMonitor.ts";
import {
  estimateCustomDataTier,
  formatCustomButtonLabel,
} from "../src/utils/timeRange.ts";
import {
  buildClashRuleLines,
  detectChainDivergences,
} from "../src/utils/clashRule.ts";
import {
  applyAppearanceToDom,
  isMacPlatform,
  normalizeAppearancePrefs,
  resolveAppearance,
  resolveAppearanceState,
  resolveEffectiveTheme,
  resolveVibrancyOn,
  themeSupportsAppearance,
} from "../src/utils/appearance.ts";
import {
  createThrottledBatcher,
  filterAndSortGroupMembers,
  formatRoutingModeDisplay,
  groupMatchesFilter,
  nextQuickToggleMode,
  normalizeRoutingMode,
  pageLimitForIndex,
} from "../src/utils/proxies.ts";

test("navigation commits after paint, cancels either frame stage and bounds throttled rAF", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const frames = new Map();
  let id = 0;
  globalThis.requestAnimationFrame = (fn) => { frames.set(++id, fn); return id; };
  globalThis.cancelAnimationFrame = (key) => frames.delete(key);
  t.after(() => {
    delete globalThis.requestAnimationFrame;
    delete globalThis.cancelAnimationFrame;
  });
  const paint = () => {
    const current = [...frames.values()];
    frames.clear();
    for (const fn of current) fn();
  };
  let commits = 0;
  const start = () => scheduleAfterPaint(() => commits++);
  start()();
  assert.equal(frames.size, 0);
  const cancel = start();
  paint();
  cancel();
  t.mock.timers.tick(100);
  assert.equal(commits, 0);

  start();
  paint();
  assert.equal(commits, 0);
  t.mock.timers.tick(0);
  assert.equal(commits, 1);
  start();
  t.mock.timers.tick(47);
  assert.equal(commits, 1);
  t.mock.timers.tick(1);
  assert.equal(commits, 2);
  assert.equal(frames.size, 0);
  t.mock.timers.tick(100);
  assert.equal(commits, 2);
});

test("the WebKit idle fallback waits beyond the next frame and can be paused", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  let frame;
  globalThis.requestAnimationFrame = (fn) => { frame = fn; return 1; };
  globalThis.cancelAnimationFrame = () => { frame = undefined; };
  t.after(() => {
    delete globalThis.requestAnimationFrame;
    delete globalThis.cancelAnimationFrame;
  });
  let calls = 0;
  const load = () => calls++;
  scheduleIdle(load)();
  assert.equal(frame, undefined);
  const pause = scheduleIdle(load);
  frame();
  pause();
  t.mock.timers.tick(200);
  assert.equal(calls, 0);
  scheduleIdle(load);
  t.mock.timers.tick(200);
  assert.equal(calls, 0);
  frame();
  t.mock.timers.tick(119);
  assert.equal(calls, 0);
  t.mock.timers.tick(1);
  assert.equal(calls, 1);
});

test("only the latest navigation commits, with direct hot, restored and hidden routes", () => {
  let active = "overview", committed = "overview", visible = true;
  const preloads = [], commits = [], frames = [];
  const scheduler = createNavigationScheduler({
    getActive: () => active,
    getCommitted: () => committed,
    isHot: page => page === "overview",
    isVisible: () => visible,
    onPreload: page => preloads.push(page),
    onStart: (page, _prev, immediate) => { if (!immediate) active = page; },
    onCommit: (page, prev) => { commits.push([prev, page]); active = committed = page; },
    scheduleAfterPaintFn: run => {
      const frame = { run, cancelled: false };
      frames.push(frame);
      return () => { frame.cancelled = true; };
    },
  });
  scheduler.navigate("audit");
  assert.deepEqual([active, committed], ["audit", "overview"]);
  scheduler.navigate("logs");
  assert.ok(frames[0].cancelled);
  frames[0].run(); // Even a stale callback already dispatched by the host is harmless.
  assert.deepEqual([active, committed], ["logs", "overview"]);
  scheduler.navigate("overview");
  assert.ok(frames[1].cancelled);
  frames[1].run();
  assert.deepEqual(commits, [["overview", "overview"]]);
  scheduler.navigate("profiles");
  frames[2].run();
  assert.equal(committed, "profiles");
  scheduler.navigate("settings", { immediate: true });
  assert.equal(committed, "settings");
  visible = false;
  scheduler.navigate("system");
  scheduler.navigate("system");
  assert.equal(committed, "system");
  assert.equal(frames.length, 3);
  assert.deepEqual(preloads, ["audit", "logs", "overview", "profiles", "settings", "system"]);
});

test("idle preload and direct navigation share in-flight imports and can retry failures", async (t) => {
  let finish;
  const preload = t.mock.method(ConnectionsPage, "preload", () =>
    new Promise(resolve => { finish = resolve; })
  );
  assert.equal(isPageLoaded("overview"), true);
  const queued = preloadTarget("connections");
  assert.equal(isPageLoaded("connections"), false);
  assert.equal(preloadPage("connections"), queued);
  finish({});
  await queued;
  await preloadPage("connections");
  assert.equal(isPageLoaded("connections"), true);
  assert.equal(preload.mock.callCount(), 1);

  const retry = t.mock.method(ProxiesPage, "preload", async () => ({}));
  retry.mock.mockImplementationOnce(async () => { throw new Error("unavailable"); });
  await assert.rejects(preloadPage("proxies"), /unavailable/);
  assert.equal(isPageLoaded("proxies"), false);
  await preloadPage("proxies");
  assert.equal(retry.mock.callCount(), 2);
  assert.equal(isPageLoaded("proxies"), true);
});

test("preloading is serial, pauses across in-flight work and skips manually loaded pages", async () => {
  assert.deepEqual(PRELOAD_PRIORITY, [
    "connections", "proxies", "audit", "profiles", "system", "logs", "settings", "entityProfileDrawer",
  ]);
  const loaded = new Set(["connections"]);
  const calls = [];
  let idle, finish, visible = true;
  const queue = createIdlePreloadQueue(PRELOAD_PRIORITY, key => {
    calls.push(key);
    return new Promise(resolve => { finish = resolve; });
  }, key => loaded.has(key), {
    initialDelayMs: 0,
    isVisible: () => visible,
    scheduleIdleFn(fn) {
      assert.equal(idle, undefined);
      idle = () => { idle = undefined; fn(); };
      return () => { idle = undefined; };
    },
  });
  queue.resume(); // Visibility alone must not start the reveal queue.
  assert.equal(idle, undefined);
  queue.start();
  loaded.add("proxies");
  idle();
  assert.deepEqual(calls, ["audit"]);
  queue.resume();
  assert.equal(idle, undefined);
  visible = false;
  queue.pause();
  finish();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(idle, undefined);
  visible = true;
  queue.resume();
  queue.pause();
  assert.equal(idle, undefined);
  queue.resume();
  idle();
  assert.deepEqual(calls, ["audit", "profiles"]);
  queue.stop();
  finish();
  await new Promise(resolve => setImmediate(resolve));
  queue.resume();
  assert.equal(idle, undefined);
});

test("session writes coalesce edits and park flushes exactly the latest controls once", (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const saved = [];
  const saver = createDebouncedFlusher(150, value => saved.push(value));
  saver.schedule("audit");
  t.mock.timers.tick(100);
  saver.schedule("logs");
  t.mock.timers.tick(149);
  assert.deepEqual(saved, []);
  t.mock.timers.tick(1);
  assert.deepEqual(saved, ["logs"]);
  saver.schedule("overview");
  saver.schedule("connections");
  saver.flush();
  saver.flush();
  assert.equal(saver.pending(), false);
  assert.deepEqual(saved, ["logs", "connections"]);
  saver.schedule("settings");
  saver.cancel();
  t.mock.timers.tick(200);
  assert.deepEqual(saved, ["logs", "connections"]);
});

test("chart themes share one CSS read per appearance epoch and document root", () => {
  const root = {};
  let reads = 0;
  const read = () => ({ ...readChartTheme(null), axisFont: String(++reads) });
  const first = readCachedChartTheme(1, root, read);
  assert.equal(readCachedChartTheme(1, root, read), first);
  assert.notEqual(readCachedChartTheme(2, root, read), first);
  assert.equal(readCachedChartTheme(2, {}, read).axisFont, "3");
  resetChartThemeCache();
});

test("canvas axes use the resolved typography tokens and preserve quoted font names", () => {
  const values = { "--text-micro": " 12px ", "--font-sans": ' "Test Sans", system-ui ' };
  const css = { getPropertyValue: (key) => values[key] ?? "" };
  assert.equal(readAxisFont(css), '12px "Test Sans", system-ui');
  assert.equal(readChartTheme(null).axisFont, "11px sans-serif");
});

test("routing mode helpers normalize case/whitespace and format display labels", () => {
  assert.equal(normalizeRoutingMode("Rule"), "rule");
  assert.equal(normalizeRoutingMode("  DIRECT "), "direct");
  assert.equal(normalizeRoutingMode("GLOBAL"), "global");
  assert.equal(normalizeRoutingMode(""), "rule");
  assert.equal(normalizeRoutingMode(undefined), "rule");
  assert.equal(normalizeRoutingMode("unknown"), "rule");

  assert.equal(formatRoutingModeDisplay("rule"), "Rule");
  assert.equal(formatRoutingModeDisplay("direct"), "Direct");
  assert.equal(formatRoutingModeDisplay("global"), "Global");

  assert.equal(nextQuickToggleMode("rule"), "direct");
  assert.equal(nextQuickToggleMode("direct"), "rule");
  assert.equal(nextQuickToggleMode("global"), "rule");
});

test("traffic shares preserve small nonzero exits and distinguish them from 100%", () => {
  assert.equal(formatTrafficShare(0, 0), "0%");
  assert.equal(formatTrafficShare(0, 100), "0%");
  assert.equal(formatTrafficShare(1, 5000), "<0.1%");
  assert.equal(formatTrafficShare(4999, 5000), ">99.9%");
  assert.equal(formatTrafficShare(985, 1000), "98.5%");
  assert.equal(formatTrafficShare(1000, 1000), "100%");
});

test("tiny coverage shares stay distinct from zero, full and the exact 0.1% boundary", () => {
  assert.equal(formatCoveragePercent(42, 86400), "<0.1%");
  assert.equal(formatCoveragePercent(86400 - 42, 86400), ">99.9%");
  assert.equal(formatCoveragePercent(1, 1000), "0.1%");
  assert.equal(formatCoveragePercent(999, 1000), "99.9%");
  assert.equal(formatCoveragePercent(0, 86400), "0.0%");
  assert.equal(formatCoveragePercent(86400, 86400), "100.0%");
  assert.equal(formatCoveragePercent(0, 0), "0.0%");
});

test("eleven gaps totaling 42s keep their true 24h offsets inside partial buckets", () => {
  const start = 120;
  const offsets = [0, 400, 1210, 2100, 13200, 23200, 32400, 43200, 51800, 71900, 86398];
  const segments = [];
  let cursor = start;
  for (const offset of offsets) {
    const ts = start + offset;
    if (cursor < ts) segments.push({ startTs: cursor, endTs: ts, state: "active" });
    cursor = ts + (offset === 86398 ? 2 : 4);
    segments.push({ startTs: ts, endTs: cursor, state: "disconnected" });
  }
  const starts = Array.from({ length: 97 }, (_, i) => i * 900);
  const runs = historyCoverageRuns(
    { totalSec: 86400, segments },
    starts.map(ts => offsets.some(o => Math.floor((start + o) / 900) * 900 === ts) ? "partial" : "collected"),
    starts, starts.map(ts => ts + 900), 900,
    { effectiveStartTs: start, effectiveEndTs: start + 86400 }
  );
  const gaps = coverageBarSpans(runs).filter(s => s.state === "uncollected");
  assert.deepEqual(gaps.map(s => Math.round(s.left * 864)), offsets);
  assert.equal(Math.round(gaps.reduce((sum, gap) => sum + gap.width, 0) * 864), 42);
});

test("a rounded future bucket at the query cutoff does not shorten the coverage strip", () => {
  const segments = [
    { startTs: 120, endTs: 896, state: "active" },
    { startTs: 896, endTs: 900, state: "paused" },
  ];
  const runs = historyCoverageRuns(
    { segments }, ["partial", "future"], [0, 900], [900, 1800], 900,
    { effectiveStartTs: 120, effectiveEndTs: 900 }
  );
  assert.deepEqual(runs, [
    { state: "collected", count: 776 },
    { state: "uncollected", count: 4 },
  ]);
});

test("mixed buckets preserve the length and position of a sampling gap", () => {
  const segments = [
    { startTs: 0, endTs: 200, state: "active" },
    { startTs: 200, endTs: 300, state: "estimated" },
    { startTs: 300, endTs: 500, state: "paused" },
    { startTs: 500, endTs: 600, state: "unknown" },
    { startTs: 600, endTs: 900, state: "active" },
  ];
  assert.deepEqual(historyCoverageRuns({ segments }, ["partial"], [0], [900], 900), [
    { state: "collected", count: 300 },
    { state: "uncollected", count: 300 },
    { state: "collected", count: 300 },
  ]);
});

test("truncated details use only the uncovered bucket tail and preserve future time", () => {
  const summary = {
    totalSec: 120,
    segments: [
      { startTs: 0, endTs: 20, state: "partial" },
      { startTs: 20, endTs: 24, state: "paused" },
    ],
    segmentsTruncated: true,
  };
  const runs = historyCoverageRuns(summary, ["partial", "unknown", "future"], [0, 60, 120], [60, 120, 180], 60);
  assert.deepEqual(runs, [
    { state: "collected", count: 20 },
    { state: "uncollected", count: 4 },
    { state: "collected", count: 36 },
    { state: "uncollected", count: 60 },
    { state: "future", count: 60 },
  ]);
});

test("mergeUncollectedSegments merges contiguous gaps and prioritizes specific reasons", () => {
  const merged = mergeUncollectedSegments([
    { startTs: 0, endTs: 100, state: "active" },
    { startTs: 100, endTs: 105, state: "disconnected", reason: "ws_closed" },
    { startTs: 105, endTs: 112, state: "unknown" },
    { startTs: 112, endTs: 120, state: "disconnected", reason: "ws_closed" },
    { startTs: 120, endTs: 200, state: "estimated" },
    { startTs: 200, endTs: 208, state: "unknown" },
    { startTs: 210, endTs: 215, state: "paused" },
    { startTs: 215, endTs: 220, state: "disconnected", reason: "sampling_gap" },
    { startTs: 250, endTs: 250, state: "unknown" },
  ]);
  assert.deepEqual(merged, [
    { startTs: 100, endTs: 120, reasons: ["ws_closed"] },
    { startTs: 200, endTs: 208, reasons: ["unknown"] },
    { startTs: 210, endTs: 220, reasons: ["paused", "sampling_gap"] },
  ]);
});

test("CSV protects spreadsheet formula prefixes and still quotes delimiters", () => {
  for (const name of ["=1+1", "+1", "-1", "@node", " =1", "\tname"]) {
    assert.equal(csvCell(name), "'" + name);
  }
  assert.equal(csvCell('=SUM(1,2)'), '"\'=SUM(1,2)"');
  assert.equal(csvCell('a,"b"\nc'), '"a,""b""\nc"');
  assert.equal(csvCell("example.org"), "example.org");
});

test("estimateCustomDataTier mirrors minute, hour, and day retention cutoffs", () => {
  const nowMs = new Date(2026, 11, 26, 18, 0, 0).getTime();

  assert.equal(
    estimateCustomDataTier("2026-12-25", undefined, "2026-12-26", undefined, 7, 90, nowMs),
    "minute"
  );
  // Start > 7d ago with default 7d minute retention -> hour tier
  assert.equal(
    estimateCustomDataTier("2026-12-10", "09:00", "2026-12-10", "12:00", 7, 90, nowMs),
    "hour"
  );
  // Extended 30d minute retention keeps short recent-month windows in minute tier
  assert.equal(
    estimateCustomDataTier("2026-12-10", "09:00", "2026-12-10", "12:00", 30, 90, nowMs),
    "minute"
  );
  // Span > 7d still steps down to hour tier even with 30d minute retention
  assert.equal(
    estimateCustomDataTier("2026-12-10", undefined, "2026-12-26", undefined, 30, 90, nowMs),
    "hour"
  );
  // Start > 90d ago -> day tier
  assert.equal(
    estimateCustomDataTier("2026-08-01", undefined, "2026-08-05", undefined, 7, 90, nowMs),
    "day"
  );
  // Future or inverted ranges return null
  assert.equal(
    estimateCustomDataTier("2026-12-27", undefined, "2026-12-28", undefined, 7, 90, nowMs),
    null
  );
  assert.equal(
    estimateCustomDataTier("2026-12-25", "15:00", "2026-12-25", "14:00", 7, 90, nowMs),
    null
  );
});

test("formatCustomButtonLabel formats same-day, multi-day, timed, and cross-year spans", () => {
  assert.equal(formatCustomButtonLabel("2026-12-25", "2026-12-25", undefined, undefined, 2026), "12/25");
  assert.equal(
    formatCustomButtonLabel("2026-12-25", "2026-12-25", "09:00", "18:30", 2026),
    "12/25 09:00–18:30"
  );
  assert.equal(formatCustomButtonLabel("2026-12-20", "2026-12-25", undefined, undefined, 2026), "12/20–12/25");
  assert.equal(formatCustomButtonLabel("2025-12-20", "2026-01-05", undefined, undefined, 2026), "25/12/20–26/1/5");
});

test("buildClashRuleLines formats domains, IPv4, IPv6 IP-CIDR6, and real process names", () => {
  assert.equal(
    buildClashRuleLines({ kind: "domain_suffix", value: "example.net" }, "DIRECT", "yaml"),
    "- DOMAIN-SUFFIX,example.net,DIRECT"
  );
  assert.equal(
    buildClashRuleLines({ kind: "domain", value: "cdn.example.net" }, "PROXY", "plain"),
    "DOMAIN,cdn.example.net,PROXY"
  );
  assert.equal(
    buildClashRuleLines({ kind: "ip_single", value: "1.1.1.1" }, "DIRECT", "yaml"),
    "- IP-CIDR,1.1.1.1/32,DIRECT,no-resolve"
  );
  assert.equal(
    buildClashRuleLines({ kind: "ip_single", value: "2606:4700::1111" }, "DIRECT", "yaml"),
    "- IP-CIDR6,2606:4700::1111/128,DIRECT,no-resolve"
  );
  assert.equal(
    buildClashRuleLines({ kind: "ip_cidr", value: "2606:4700:4700::/48" }, "Proxy", "plain"),
    "IP-CIDR6,2606:4700:4700::/48,Proxy,no-resolve"
  );
  assert.equal(
    buildClashRuleLines(
      { kind: "process_list", values: ["Google Chrome Helper", "curl", "curl", ""] },
      "DIRECT",
      "yaml"
    ),
    "- PROCESS-NAME,Google Chrome Helper,DIRECT\n- PROCESS-NAME,curl,DIRECT"
  );
});

test("detectChainDivergences flags nested groups whose live selection changed", () => {
  const groups = [
    { name: "Proxy", nodeType: "Selector", now: "Auto", all: ["Auto"], udp: true },
    { name: "Auto", nodeType: "URLTest", now: "JP-02", all: ["HK-01", "JP-02"], udp: true },
  ];
  assert.deepEqual(detectChainDivergences("Proxy > Auto > HK-01", groups), [
    { group: "Auto", observedNext: "HK-01", currentNow: "JP-02" },
  ]);
  assert.deepEqual(detectChainDivergences("Proxy > Auto > JP-02", groups), []);
});

test("monitor charts deduplicate samples, respect gaps and discard clock reversals", () => {
  const points = appendPoint([], [[1000, 0, null], [1000, 2, null], [4500, 5, 0]]);
  assert.deepEqual(points, [[1000, 0, null], [2000, null, null], [4500, 5, 0]]);
  assert.deepEqual(appendPoint(points, [[10, 4, null]]), [[10, 4, null]]);
  assert.equal(appendPoint(points, [[360000, 5, null]]).length, 1);
  assert.equal(appendPoint([], Array.from({ length: 500 }, (_, i) => [i, 1, 2])).length, 300);
  const slow = [[1000, 1, null], [6002, 2, null], [11005, 3, null]];
  assert.deepEqual(appendPoint([], slow, 5800), slow);
  assert.deepEqual(appendPoint(slow, [[22000, 4, null]], 5800).at(-2), [12005, null, null]);
  assert.equal(memoryPercent({ value: { usedBytes: 0, totalBytes: 100 } }), 0);
  assert.equal(memoryPercent({ state: "denied" }), null);
});

test("physical rates exclude tunnels, indicate partial coverage and never substitute a missing interface", () => {
  const rows = [
    { key: "wifi", physical: true, down: 8, up: 0 },
    { key: "tun", physical: false, down: 7.5, up: 1 },
    { key: "wired", physical: true, down: null, up: null },
  ];
  assert.deepEqual(interfaceRates(rows, ""), { down: 8, up: 0, partial: true, missing: false });
  assert.equal(interfaceRates(rows, "tun").down, 7.5);
  assert.equal(interfaceRates(rows, "other").down, null);
  assert.equal(interfaceRates(rows.slice(1, 2), "").missing, true);
});

test("menu ordering retains disabled entries and leaves the previous settings intact", () => {
  const initial = ["cpu", "network", "temperature", "memory"];
  assert.deepEqual(reorder(initial, "cpu", "temperature"), ["network", "temperature", "cpu", "memory"]);
  assert.deepEqual(reorder(initial, "memory", "cpu"), ["memory", "cpu", "network", "temperature"]);
  assert.equal(initial[0], "cpu");
});

test("process list searches the full snapshot, sorts idle processes and keeps missing CPU last", () => {
  const rows = Array.from({ length: 600 }, (_, i) => ({
    name: "app " + i, pid: 100 + i, user: i % 2 ? "Guest" : "root",
    cpu: i === 5 ? null : i, memory: 600 - i, written: i * 10, read: i, threads: i % 12,
  }));
  const order = { key: "cpu", desc: true };
  assert.equal(processRows(rows, "  APP 597 ", order)[0].pid, 697);
  assert.equal(processRows(rows, "699", order)[0].name, "app 599");
  assert.equal(processRows(rows, "guest", order).length, 300);
  assert.equal(processRows(rows, "not available", order).length, 0);
  const ascending = processRows(rows, "", nextSort(order, "cpu"));
  assert.equal(ascending[0].cpu, 0);
  assert.equal(ascending.at(-1).cpu, null);
  assert.equal(processRows(rows, "", order).at(-1).cpu, null);
  assert.equal(processRows(rows, "", nextSort(order, "memory"))[0].memory, 600);
  assert.equal(processRows(rows, "", nextSort(order, "written"))[0].written, 5990);
  assert.equal(rows[0].pid, 100);
  assert.equal(cpuTime(3661999), "01:01:01");
  assert.equal(cpuTime(360000000), "100:00:00");
  assert.equal(processRows([{ name: "#01", cpu: 0 }], "undefined", order).length, 0);
});

test("network sorts all four numeric columns without losing 64-bit precision or moving unknown rates to the top", () => {
  const rows = [
    { key: "a", down: 0, up: 100, rx: "9007199254740992", tx: "800" },
    { key: "b", down: 10, up: 0, rx: "9007199254740993", tx: "20" },
    { key: "c", down: null, up: null, rx: "11", tx: "100" },
  ];
  for (const [key, expected] of [["down", "bac"], ["up", "abc"], ["rx", "bac"], ["tx", "acb"]]) {
    const order = { key, desc: true };
    assert.equal(sortInterfaces(rows, order).map(r => r.key).join(""), expected);
    const reversed = sortInterfaces(rows, nextSort(order, key));
    assert.equal(reversed[0].key, key === "rx" ? "c" : key === "down" ? "a" : "b");
  }
  assert.equal(rows[0].key, "a");
});

test("switching interfaces replays the selected rates and preserves genuine sampling gaps", () => {
  const rows = [[1000, { "": [8, 3], wired: [5, 2] }], [2000, { "": [7, 3] }], [5000, { wired: [1, 1] }]];
  assert.deepEqual(networkSeries(rows, "wired"), [[1000,5,2], [2000,null,null], [3000,null,null], [5000,1,1]]);
  assert.deepEqual(networkSeries(rows, "")[0], [1000,8,3]);
  assert.deepEqual(networkSeries(rows, "missing")[0], [1000,null,null]);
});

test("process search matches macOS app names and original helper names separately", () => {
  const rows = [
    { name: "Pico", pid: 1 },
    { name: "Pico Networking", executable: "com.apple.WebKit.Networking", pid: 2 },
    { name: "AutoFill (pico)", executable: "com.apple.SafariPlatformSupport", pid: 3 },
    { name: "pico Web Content", executable: "com.apple.WebKit.WebContent", pid: 4 },
    { name: "pico Graphics and Media", executable: "com.apple.WebKit.GPU", pid: 5 },
    { name: "Other Networking", executable: "com.apple.WebKit.Networking", pid: 6 },
  ];
  const lookup = term => processRows(rows, term, { key: "pid", desc: false }).map(row => row.pid);
  assert.deepEqual(lookup(" PICO "), [1, 2, 3, 4, 5]);
  assert.deepEqual(lookup("webkit.networking"), [2, 6]);
  assert.deepEqual(lookup("autofill"), [3]);
  assert.deepEqual(lookup("com.apple.webkit.gpu"), [5]);
});

test("exclusive timeout keeps only the latest callback and ignores a cleared fire", async () => {
  const timer = createExclusiveTimeout();
  const seen = [];
  timer.start(20, () => seen.push("first"));
  timer.start(20, () => seen.push("second"));
  await new Promise((resolve) => setTimeout(resolve, 50));
  assert.deepEqual(seen, ["second"]);
  timer.start(20, () => seen.push("cleared"));
  timer.clear();
  await new Promise((resolve) => setTimeout(resolve, 50));
  assert.deepEqual(seen, ["second"]);
  assert.equal(timer.pending(), false);
});

test("appearance prefs fall back to system native defaults and resolve constrained themes", () => {
  assert.deepEqual(normalizeAppearancePrefs({ mode: "sepia", themeId: "nord" }), {
    mode: "system",
    themeId: "native",
    accentId: "blue",
    chartPaletteId: "classic",
    vibrancy: "auto",
  });
  assert.equal(resolveAppearance("system", true), "dark");
  assert.equal(resolveAppearance("light", true), "light");
  assert.equal(themeSupportsAppearance("oled", "light"), false);
  assert.equal(resolveEffectiveTheme("oled", "light"), "native");
  assert.equal(resolveEffectiveTheme("paper", "dark"), "native");
  assert.equal(isMacPlatform({ platform: "MacIntel", userAgent: "" }), true);
  assert.equal(isMacPlatform({ platform: "Win32", userAgent: "Mozilla/5.0 (Windows NT 10.0)" }), false);
  assert.equal(isMacPlatform({ platform: "Linux x86_64", userAgent: "Mozilla/5.0 (X11; Linux)" }), false);
  assert.equal(resolveVibrancyOn("auto", "oled", "dark", true), false);
  assert.equal(resolveVibrancyOn("on", "oled", "dark", true), true);
  assert.equal(resolveVibrancyOn("auto", "native", "dark", true), true);
  assert.equal(resolveVibrancyOn("auto", "native", "dark", false), false);
  assert.equal(resolveVibrancyOn("on", "native", "light", false), false);
  assert.equal(resolveAppearanceState({
    mode: "system",
    themeId: "oled",
    accentId: "blue",
    chartPaletteId: "classic",
    vibrancy: "auto",
  }, false, true).appearance, "light");
  assert.equal(resolveAppearanceState({
    mode: "dark",
    themeId: "native",
    accentId: "blue",
    chartPaletteId: "classic",
    vibrancy: "auto",
  }, true, false).vibrancyOn, false);
  assert.equal(normalizeAppearancePrefs({ accentId: "sky" }).accentId, "sky");
  assert.equal(normalizeAppearancePrefs({ chartPaletteId: "tealRose" }).chartPaletteId, "tealRose");
});

test("applyAppearanceToDom batches non-destructive button restyles and skips identical updates", () => {
  let layoutReads = 0;
  const makeButton = (initialTransform = "", hidden = false) => {
    const writes = [];
    return {
      isConnected: true,
      closest: (selector) => hidden && selector === '[data-page-hidden="true"]' ? {} : null,
      writes,
      style: {
        _transform: initialTransform,
        display: "inline-flex",
        get transform() {
          return this._transform;
        },
        set transform(v) {
          writes.push(v);
          this._transform = v;
        },
      },
    };
  };
  const buttons = [makeButton(), makeButton("translateZ(0)"), makeButton("", true)];
  const root = {
    dataset: {},
    style: { colorScheme: "" },
    get offsetHeight() {
      layoutReads += 1;
      return 600;
    },
    querySelectorAll() {
      return buttons;
    },
  };
  const state = resolveAppearanceState(
    { mode: "dark", themeId: "graphite", accentId: "purple", chartPaletteId: "tealRose", vibrancy: "off" },
    true,
    true
  );
  applyAppearanceToDom(state, root);
  assert.equal(root.dataset.appearance, "dark");
  assert.equal(root.dataset.theme, "graphite");
  assert.equal(root.dataset.accent, "purple");
  assert.equal(root.dataset.chart, "tealRose");
  assert.equal(root.dataset.vibrancy, "off");
  assert.equal(layoutReads, 1);
  assert.deepEqual(buttons[0].writes, ["translateZ(0)", ""]);
  assert.deepEqual(buttons[1].writes, ["scale(1)", "translateZ(0)"]);
  assert.deepEqual(buttons[2].writes, []);
  assert.equal(buttons[0].style.display, "inline-flex");
  assert.equal(buttons[1].style.display, "inline-flex");

  // Re-applying identical state is a no-op with zero layout flushes.
  applyAppearanceToDom(state, root);
  assert.equal(layoutReads, 1);
  assert.deepEqual(buttons[0].writes, ["translateZ(0)", ""]);
});

test("throttled proxy delay batcher flushes first update immediately and coalesces bursts", async () => {
  const flushes = [];
  const batcher = createThrottledBatcher(40, (entries) => {
    flushes.push(Object.fromEntries(entries));
  });

  // Isolated update flushes immediately on the leading edge.
  batcher.enqueue("HK-01", 42);
  assert.deepEqual(flushes, [{ "HK-01": 42 }]);

  // Rapid burst within interval coalesces into one trailing batch with latest value per key.
  batcher.enqueue("JP-01", 90);
  batcher.enqueue("SG-01", 55);
  batcher.enqueue("JP-01", 75);
  assert.equal(flushes.length, 1);
  assert.equal(batcher.pendingCount(), 2);

  await new Promise((resolve) => setTimeout(resolve, 65));
  assert.deepEqual(flushes, [{ "HK-01": 42 }, { "JP-01": 75, "SG-01": 55 }]);

  // Clearing cancels queued updates before flush.
  batcher.enqueue("US-01", 180);
  batcher.clear();
  await new Promise((resolve) => setTimeout(resolve, 60));
  assert.equal(flushes.length, 2);
});

test("per-group proxy filtering, delay sorting, and pagination preserve active selection", () => {
  const nodes = {
    Proxy: { name: "Proxy", nodeType: "Selector", now: "SG-01", all: ["HK-01", "JP-01", "SG-01", "DIRECT"], udp: true },
    "HK-01": { name: "HK-01", nodeType: "Shadowsocks", all: [], udp: true },
    "JP-01": { name: "JP-01", nodeType: "Trojan", all: [], udp: true },
    "SG-01": { name: "SG-01", nodeType: "VMess", all: [], udp: false },
    DIRECT: { name: "DIRECT", nodeType: "Direct", all: [], udp: true },
  };
  const delays = { "HK-01": 120, "JP-01": 45 };
  const timedOut = { "SG-01": true };

  // Delay sort puts valid latencies first and hides timed-out non-selected nodes while keeping active `now`.
  const sorted = filterAndSortGroupMembers({
    group: nodes.Proxy,
    nodes,
    needle: "",
    hideUnavailable: true,
    favoritesOnly: false,
    favoriteNodesSet: new Set(),
    sortMode: "delay_asc",
    getDelay: (n) => delays[n],
    isTimedOut: (n) => Boolean(timedOut[n]),
  });
  assert.deepEqual(sorted, ["JP-01", "HK-01", "SG-01", "DIRECT"]);

  // Short-circuit group matcher checks protocol and favorites accurately.
  assert.equal(
    groupMatchesFilter({
      group: nodes.Proxy,
      nodes,
      needle: "trojan",
      hideUnavailable: false,
      favoritesOnly: false,
      favoriteNodesSet: new Set(),
      getDelay: (n) => delays[n],
      isTimedOut: (n) => Boolean(timedOut[n]),
    }),
    true
  );
  assert.equal(
    groupMatchesFilter({
      group: nodes.Proxy,
      nodes,
      needle: "wireguard",
      hideUnavailable: false,
      favoritesOnly: false,
      favoriteNodesSet: new Set(),
      getDelay: (n) => delays[n],
      isTimedOut: (n) => Boolean(timedOut[n]),
    }),
    false
  );

  // Locating an active node expands page limit to the page covering that index.
  assert.equal(pageLimitForIndex(10, 48, 48), 48);
  assert.equal(pageLimitForIndex(48, 48, 48), 96);
  assert.equal(pageLimitForIndex(143, 48, 48), 144);
});

test("a rebuilt window restores only user controls without results, secrets or process activation", async (t) => {
  // Use the project's module resolver for the real stores, without starting a web server.
  const { createServer } = await import("vite");
  const server = await createServer({
    configFile: false,
    server: { middlewareMode: true, hmr: false, watch: null },
    optimizeDeps: { noDiscovery: true },
  });
  const storage = Object.getOwnPropertyDescriptor(globalThis, "localStorage");
  const writes = new Map();
  Object.defineProperty(globalThis, "localStorage", {
    configurable: true,
    value: { getItem: () => null, setItem: (key, value) => writes.set(key, value) },
  });
  try {
    const { captureWindowControls, restoreWindowControls } =
      await server.ssrLoadModule("/src/stores/windowSession.ts");
    const initial = captureWindowControls();
    const saved = structuredClone(initial);
    saved.page = "connections";
    saved.settingsTab = "storage";
    Object.assign(saved.overview, {
      range: { kind: "rolling", preset: "5m" },
      zoom: { startTs: 120, endTs: 300 },
      compare: "custom", custom: { date: "2026-01-02" }, overlay: true,
      scope: "all", protocol: "udp", anchor: 300, paused: true, scale: "linear",
      chips: [{ kind: "domain", mode: "exclude", value: "test.invalid", label: "Test" }],
      appSort: "down", proxyMode: "group",
    });
    Object.assign(saved.audit, { search: "filter", minBytes: 512, group: true, hidePrivate: false });
    Object.assign(saved.connections, { search: "test", tab: "closed", protocol: "tcp", sort: "time", onlyProxy: true });
    Object.assign(saved.proxies, { search: "test", favorites: true });
    Object.assign(saved.system, { network: "test", seconds: 300, search: "worker" });
    restoreWindowControls(JSON.parse(JSON.stringify({
      ...saved, secret: "not a control", rows: [{}], processesActive: true,
    })));
    assert.deepEqual(captureWindowControls(), saved);
    assert.ok([...writes.keys()].every(key => ["pico.conn.tab", "pico.conn.onlyProxy", "pico.conn.protocol", "pico.conn.sortBy"].includes(key)));

    await t.test("restoring the logs page never restores capture, entries or the search text", () => {
      const logsPage = { ...saved, page: "logs" };
      restoreWindowControls(structuredClone({
        ...logsPage, logs: { enabled: true, search: "private", entries: [{ seq: 1 }] },
      }));
      assert.deepEqual(captureWindowControls(), logsPage);
      restoreWindowControls(saved);
    });

    await t.test("an expired zoom falls back to the base range without clearing other filters", async () => {
      const filters = await server.ssrLoadModule("/src/stores/filterStore.ts");
      const expired = "inverted_or_empty_zoom";
      filters.toggleLivePaused();
      const restored = captureWindowControls().overview;
      const zoom = filters.zoomRange();
      assert.equal(filters.resetExpiredZoom(zoom, "database is locked"), false);
      assert.equal(filters.resetExpiredZoom(zoom, expired), true);
      assert.deepEqual(captureWindowControls().overview, { ...restored, zoom: null });
      filters.selectZoomRange(240, 270);
      assert.equal(filters.resetExpiredZoom(zoom, expired), false);
      assert.deepEqual(filters.zoomRange(), { startTs: 240, endTs: 270 });
    });

    restoreWindowControls(initial);
    assert.deepEqual(captureWindowControls(), initial);

    await t.test("restoring a switch check only surfaces a still-active snapshot", async () => {
      const proxies = await server.ssrLoadModule("/src/stores/proxiesStore.ts");
      const summary = { id: 42 };
      let status = "expired";
      const original = globalThis.window;
      globalThis.window = {
        __TAURI_INTERNALS__: { invoke: async () => ({ status, summary }) },
      };
      try {
        await proxies.handleInspectSwitchConnections();
        assert.equal(proxies.switchCheckSummary(), null);
        status = "active";
        await proxies.handleInspectSwitchConnections();
        assert.equal(proxies.switchCheckSummary(), summary);
        assert.equal(proxies.switchCheckOpen(), false);
        assert.deepEqual(captureWindowControls(), initial);
      } finally {
        if (original === undefined) delete globalThis.window;
        else globalThis.window = original;
      }
    });
  } finally {
    if (storage) Object.defineProperty(globalThis, "localStorage", storage);
    else delete globalThis.localStorage;
    await server.close();
  }
});

import {
  computeSimpleLineDiff,
  filterIndexedRules,
  formatPicoRuleLine,
  hasFileConflict,
  isDownloadRecoverableError,
  isProxyDownloadError,
  isValidPicoRuleDraft,
  profileNames,
  profileQuota,
  reorderList,
  supportsNoResolve,
  validProfileUrl,
} from "../src/utils/profiles.ts";

test("a download held by an open editor conflicts only with actual file edits", () => {
  const file = { saved: "original", baseline: null, draft: null, incoming: "new" };
  assert.equal(hasFileConflict(file, "original"), false);
  assert.equal(hasFileConflict(file, "unsaved"), true);
  assert.equal(hasFileConflict({ ...file, draft: "draft" }, "draft"), true);
  assert.equal(hasFileConflict({ ...file, baseline: "before" }, "original"), true);
  assert.equal(hasFileConflict({ ...file, incoming: null }, "unsaved"), false);
});

test("profile identity and quota remain stable for namesakes, missing totals and overage", () => {
  const rows = [{uid:"a", name:"Demo"}, {uid:"b", name:"Backup"}, {uid:"c", name:"Demo"}];
  assert.deepEqual([...profileNames(rows).values()], ["Demo · 1", "Backup", "Demo · 2"]);
  assert.equal(profileQuota({upload:0,download:1,total:0}),null);
  assert.equal(profileQuota({upload:40,download:40,total:100}).color,"var(--status-warn)");
  assert.deepEqual(profileQuota({upload:40,download:90,total:100}),{
    used:130,total:100,percent:100,color:"var(--status-danger)",
  });
});
test("quick import accepts direct HTTP(S) links only", () => {
  for(const url of ["https://example.test/sub?token=one", " HTTP://example.test/two "])assert.ok(validProfileUrl(url));
  for(const url of ["file:///sub","https://","https:///test","https://user@example.test","sub://install?url=https://example.test","https://bad link"])assert.ok(!validProfileUrl(url));
});
test("Pico rule helpers format, validate, reorder, and filter 10k+ rules with 1-based line numbers", () => {
  assert.equal(supportsNoResolve("IP-CIDR"), true);
  assert.equal(supportsNoResolve("DOMAIN-SUFFIX"), false);
  assert.equal(
    formatPicoRuleLine({ ruleType: "ip-cidr", value: "10.0.0.0/8", target: "DIRECT", noResolve: true }),
    "IP-CIDR,10.0.0.0/8,DIRECT,no-resolve"
  );
  assert.equal(
    formatPicoRuleLine({ ruleType: "domain", value: "example.test", target: "REJECT", noResolve: true }),
    "DOMAIN,example.test,REJECT"
  );
  assert.equal(isValidPicoRuleDraft({ ruleType: "DOMAIN", value: "a.test", target: "DIRECT" }), true);
  assert.equal(isValidPicoRuleDraft({ ruleType: "MATCH", value: "", target: "DIRECT" }), false);
  assert.equal(isValidPicoRuleDraft({ ruleType: "FINAL", value: "x", target: "DIRECT" }), false);
  assert.equal(isValidPicoRuleDraft({ ruleType: "DOMAIN", value: "a,b", target: "DIRECT" }), false);
  assert.equal(isValidPicoRuleDraft({ ruleType: "DOMAIN", value: "a.test", target: "" }), false);

  assert.deepEqual(reorderList(["a", "b", "c"], 2, 0), ["c", "a", "b"]);
  assert.deepEqual(reorderList(["a", "b", "c"], 0, 2), ["b", "c", "a"]);

  const big = Array.from({ length: 12000 }, (_, i) => `DOMAIN,host-${i}.example.test,DIRECT`);
  big.push("MATCH,Auto");
  const hits = filterIndexedRules(big, "host-11999");
  assert.deepEqual(hits, [{ line: 12000, text: "DOMAIN,host-11999.example.test,DIRECT" }]);
  assert.equal(filterIndexedRules(big, "").length, 12001);

  const diff = computeSimpleLineDiff("a\nb\nc", "a\nc\nd");
  assert.deepEqual(diff, [{ kind: "del", text: "b" }, { kind: "add", text: "d" }]);
  assert.equal(isProxyDownloadError("pico_proxy_unavailable"), true);
  assert.equal(isProxyDownloadError("download"), false);
  assert.equal(isDownloadRecoverableError("download"), true);
  assert.equal(isDownloadRecoverableError("invalid_url"), false);
});

test("hide timeouts preserves untested nodes and keeps group search consistent", () => {
  const group = { name: "Example", now: "active", all: ["known", "untested", "failed", "active", "DIRECT"] };
  const nodes = Object.fromEntries(group.all.map(name => [name, { name, nodeType: "Test", all: [] }]));
  const options = {
    group, nodes, needle: "", hideUnavailable: true, favoritesOnly: false,
    favoriteNodesSet: new Set(), sortMode: "delay_asc",
    getDelay: name => name === "known" ? 42 : undefined,
    isTimedOut: name => ["failed", "active"].includes(name),
  };
  assert.deepEqual(filterAndSortGroupMembers(options), ["known", "untested", "active", "DIRECT"]);
  for (const needle of ["fail", "untested", "active", "example"]) {
    const filtered = { ...options, needle };
    assert.equal(groupMatchesFilter(filtered), filterAndSortGroupMembers(filtered).length > 0);
  }
  assert.deepEqual(group.all, ["known", "untested", "failed", "active", "DIRECT"]);
});

import { startupDiagnostics } from "../src/utils/coreDiagnostics.ts";
import { filterLogs, formatLogsForCopy, mergeLogBatch } from "../src/utils/logs.ts";

test("startup diagnostics preserve newest-first order and discard unknown or raw fields", () => {
  const codes = ["port_conflict", "mixed_ready", "ipc", "warning", "error", "fatal"];
  const recent = Array.from({ length: 15 }, (_, i) => `${100 - i} ${codes[i % codes.length]}`);
  assert.deepEqual(startupDiagnostics(recent).map((item) => item.code), codes.concat(codes));
  assert.equal(startupDiagnostics(recent)[0].date.getTime(), 100000);
  assert.deepEqual(startupDiagnostics(["1 error secret", "2 unknown", "raw", "3 constructor"]), []);
  assert.deepEqual(startupDiagnostics([]), []);
});

test("log view handles overlapping replies, sequence gaps, clear, filters and stale views", () => {
  const row = (seq) => ({ seq, time: 1700000000123 + seq, level: seq % 2 ? "warning" : "info", kind: "TCP", payload: `[TCP] 127.0.0.1:0 --> host-${seq}.invalid:443`, reason: null });
  const snapshot = {
    cursor: { view: 4, seq: 3, revision: 7 }, status: "live", first: 1, snapshot: true,
    dropped: 0, truncated: 0, entries: [row(1), row(2), row(3)],
  };
  const delta = {
    ...snapshot, snapshot: false, first: 2, cursor: { view: 4, seq: 4, revision: 9 },
    entries: [row(3), row(4)],
  };
  const result = mergeLogBatch(snapshot, delta);
  assert.deepEqual(result.entries, [row(2), row(3), row(4)]);
  assert.equal(mergeLogBatch(result, snapshot), result);
  assert.equal(mergeLogBatch(result, { ...snapshot, cursor: { view: 1, seq: 40, revision: 41 } }), result);
  assert.equal(mergeLogBatch(snapshot, { ...delta, entries: [] }), undefined);
  assert.deepEqual(filterLogs(result.entries, "warning", " Host-3 "), [row(3)]);
  assert.deepEqual(filterLogs(result.entries, "all", "tcp"), result.entries);
  const copied = formatLogsForCopy([row(3), { ...row(4), payload: null, reason: "using DIRECT" }], (l) => l.toUpperCase(), "Type only");
  assert.equal(copied.split("\n").length, 2);
  assert.ok(copied.includes("\tWARNING\t[TCP] 127.0.0.1:0 --> host-3.invalid:443"));
  assert.ok(copied.includes("\tINFO\t[TCP] using DIRECT"));
  const cleared = mergeLogBatch(result, { ...delta, first: 5, cursor: { ...delta.cursor, revision: 10 }, entries: [] });
  assert.deepEqual(cleared.entries, []);
  assert.equal(cleared.status, "live");
});
