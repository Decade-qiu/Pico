import { test } from "node:test";
import assert from "node:assert/strict";
import {
  coverageBarSpans,
  formatCoveragePercent,
  historyCoverageRuns,
  mergeUncollectedSegments,
} from "../src/utils/coverage.ts";
import { formatTrafficShare } from "../src/utils/format.ts";
import { csvCell } from "../src/utils/csv.ts";
import {
  estimateCustomDataTier,
  formatCustomButtonLabel,
} from "../src/utils/timeRange.ts";
import {
  buildClashRuleLines,
  detectChainDivergences,
} from "../src/utils/clashRule.ts";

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
