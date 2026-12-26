import type {
  BucketCoverageState,
  CoverageDetailSegment,
  CoverageState,
  CoverageSummaryDto,
  ResolvedRangeMeta,
} from "../ipc/types";

export type BinaryBarState = "collected" | "uncollected" | "future";

export interface MergedUncollectedSegment {
  startTs: number;
  endTs: number;
  reasons: string[];
}

export function formatCoveragePercent(seconds: number, total: number): string {
  if (total <= 0 || seconds === 0) return "0.0%";
  if (seconds * 1000 < total) return "<0.1%";
  if (seconds < total && (total - seconds) * 1000 < total) return ">99.9%";
  return ((seconds / total) * 100).toFixed(1) + "%";
}

export function isCollectedSegment(state: CoverageState): boolean {
  return state === "active" || state === "estimated" || state === "partial";
}

// Merge contiguous non-collected segments into unified uncollected spans while preserving unique reasons.
export function mergeUncollectedSegments(
  segments: CoverageDetailSegment[]
): MergedUncollectedSegment[] {
  const merged: MergedUncollectedSegment[] = [];
  for (const seg of segments) {
    if (isCollectedSegment(seg.state) || seg.endTs <= seg.startTs) continue;
    const reasonKey = seg.reason?.trim() || seg.state;
    const last = merged[merged.length - 1];
    if (last && seg.startTs <= last.endTs) {
      last.endTs = Math.max(last.endTs, seg.endTs);
      if (reasonKey && !last.reasons.includes(reasonKey)) {
        last.reasons.push(reasonKey);
      }
    } else {
      merged.push({
        startTs: seg.startTs,
        endTs: seg.endTs,
        reasons: reasonKey ? [reasonKey] : [],
      });
    }
  }
  for (const seg of merged) {
    if (seg.reasons.length > 1) {
      const specific = seg.reasons.filter((r) => r !== "unknown");
      if (specific.length > 0) seg.reasons = specific;
    }
  }
  return merged;
}

// Compute positions before applying pixel minimums so short gaps never shift later ones.
export function coverageBarSpans(runs: { state: BinaryBarState; count: number }[]) {
  const total = runs.reduce((sum, run) => sum + run.count, 0);
  let elapsed = 0;
  return runs.map(({ state, count }) => {
    const left = (elapsed / total) * 100;
    elapsed += count;
    return { state, left, width: (count / total) * 100 };
  });
}

export function historyCoverageRuns(
  summary: CoverageSummaryDto | null | undefined,
  states: BucketCoverageState[],
  starts: number[],
  ends: number[] | undefined,
  step: number,
  range?: Pick<ResolvedRangeMeta, "effectiveStartTs" | "effectiveEndTs">
) {
  const runs: { state: BinaryBarState; count: number }[] = [];
  const append = (state: BinaryBarState, duration: number) => {
    if (duration <= 0) return;
    const last = runs[runs.length - 1];
    if (last?.state === state) last.count += duration;
    else runs.push({ state, count: duration });
  };

  // The backend resolves gaps and overlaps before returning these intervals.
  // A single partial chart bucket can contain several distinct outages.
  // Chart buckets are rounded outwards and may include an empty bucket at the cutoff.
  let cursor = range?.effectiveStartTs ?? starts[0];
  const limit = range?.effectiveEndTs ?? ends?.at(-1) ?? starts[starts.length - 1] + step;
  if (summary?.segments.length) {
    for (const seg of summary.segments) {
      append(isCollectedSegment(seg.state) ? "collected" : "uncollected", seg.endTs - seg.startTs);
      cursor = seg.endTs;
    }
    if (!summary.segmentsTruncated) {
      if (states.at(-1) === "future") append("future", limit - cursor);
      return runs;
    }
  }

  // Only use bucket estimates for the part not covered by detail segments.
  states.forEach((state, i) => {
    const end = ends?.[i] ?? starts[i] + step;
    const duration = Math.min(end, limit) - Math.max(starts[i], cursor);
    // A partial bucket alone cannot tell us when (or whether) a gap occurred.
    const collected = state === "collected" || state === "estimated" || state === "partial";
    append(state === "future" ? "future" : collected ? "collected" : "uncollected", duration);
  });
  return runs;
}
