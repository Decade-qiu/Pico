import { createMemo, For, Show } from "solid-js";
import { locale, t, type I18nKey } from "../../i18n";
import type { CoverageSummaryDto } from "../../ipc/types";
import {
  formatCoveragePercent,
  mergeUncollectedSegments,
  type MergedUncollectedSegment,
} from "../../utils/coverage";
import { formatCoverageDuration, formatRangeDisplay } from "../../utils/format";
import { CheckIcon } from "../common/Icons";

interface CoverageDetailsPanelProps {
  current: CoverageSummaryDto;
  compare?: CoverageSummaryDto | null;
  compareLabel?: string;
}

function precisionText(prec: string): string {
  if (prec === "hour_archived") return t("cov.precision.hour_archived");
  if (prec === "day_archived") return t("cov.precision.day_archived");
  return t("cov.precision.exact");
}

function formatSegmentReasons(reasons: string[]): string | null {
  const labels: string[] = [];
  for (const reason of reasons) {
    if (reason === "unknown") continue;
    const key = `cov.reason.${reason}` as I18nKey;
    const translated = t(key);
    if (translated !== (key as string) && !labels.includes(translated)) {
      labels.push(translated);
    }
  }
  return labels.length > 0 ? labels.join(" / ") : null;
}

function formatGapCount(count: number): string {
  if (count === 1) return t("cov.gapCountOne");
  return t("cov.gapCount").replace("{n}", String(count));
}

function CoverageProportionBar(props: {
  collectedSec: number;
  uncollectedSec: number;
  totalSec: number;
}) {
  return (
    <Show when={props.totalSec > 0}>
      <div
        class={`w-full h-[7px] rounded-full overflow-hidden flex ${
          props.collectedSec > 0 && props.uncollectedSec > 0 ? "gap-[1.5px]" : ""
        }`}
        style={{ background: "var(--rank-track)" }}
      >
        <Show when={props.collectedSec > 0}>
          <div
            class="h-full min-w-[3px] cov-seg-collected"
            style={{ flex: `${props.collectedSec} 1 0%` }}
          />
        </Show>
        <Show when={props.uncollectedSec > 0}>
          <div
            class="h-full min-w-[3px] cov-seg-uncollected"
            style={{ flex: `${props.uncollectedSec} 1 0%` }}
          />
        </Show>
      </div>
    </Show>
  );
}

function GapList(props: { segments: MergedUncollectedSegment[]; total: number }) {
  return (
    <section class="min-w-0">
      <div class="mb-1.5 flex items-center gap-2 text-[11.5px] font-medium">
        {t("cov.segmentsTitle")}
        <span class="text-[11px] text-[var(--status-warn)]">
          {formatGapCount(props.total)}
        </span>
        <Show when={props.total > props.segments.length}>
          <span class="ml-auto text-[10.5px] text-[var(--label-secondary)]">{t("cov.segmentsTruncated").replace("{n}", String(props.segments.length))}</span>
        </Show>
      </div>
      <div class="max-h-[93px] overflow-y-auto rounded-[9px] bg-[var(--surface-elevated)] px-3">
        <For each={props.segments}>
          {(seg) => {
            const duration = seg.endTs - seg.startTs;
            return (
              <div class="flex items-center gap-2.5 h-[31px] text-[11.5px] border-b border-[var(--separator-subtle)] last:border-0">
                <span class="shrink-0">
                  {formatRangeDisplay(seg.startTs, seg.endTs, locale(), duration < 120)}
                </span>
                <Show when={formatSegmentReasons(seg.reasons)}>
                  {(reason) => <span class="truncate text-[10.5px] text-[var(--label-secondary)]" title={reason()}>{reason()}</span>}
                </Show>
                <span class="ml-auto shrink-0 font-medium text-[var(--label-secondary)]">
                  {formatCoverageDuration(duration, locale())}
                </span>
              </div>
            );
          }}
        </For>
      </div>
    </section>
  );
}

function CoveragePeriod(props: { cov: CoverageSummaryDto; title?: string }) {
  const collected = () => props.cov.activeSec + props.cov.estimatedSec + props.cov.partialSec;
  const missing = () => props.cov.missingSec + props.cov.unknownSec;
  const total = () => Math.max(props.cov.totalSec, collected() + missing());
  const gaps = createMemo(() => props.cov.gapDetails?.items ?? mergeUncollectedSegments(props.cov.segments));
  const metrics = [
    { label: "cov.state.collected", seconds: collected, color: "var(--status-ok)" },
    { label: "cov.state.uncollected", seconds: missing, color: "var(--status-warn)" },
  ] as const;

  return (
    <div class="min-w-0 px-4 py-3.5 tabular-nums">
      <Show when={props.title}>
        <div class="flex items-center gap-2 mb-3">
          <h3 class="text-xs font-semibold truncate">{props.title}</h3>
          <span class="text-[10.5px] text-[var(--label-secondary)]">{precisionText(props.cov.archivedPrecision)}</span>
        </div>
      </Show>
      <div class="grid gap-4 items-center" classList={{
        "md:grid-cols-[minmax(250px,38%)_1fr]": !props.title && gaps().length > 0,
      }}>
        <div class="space-y-3">
          <div class="grid grid-cols-2 gap-3">
            <For each={metrics}>
              {(metric) => (
                <div class="space-y-1">
                  <div class="flex items-center gap-1.5 text-[11px] text-[var(--label-secondary)]">
                    <span class="size-1.5 rounded-full" style={{ background: metric.color }} />
                    {t(metric.label)}
                  </div>
                  <div class="flex items-baseline gap-x-2 flex-wrap">
                    <span class="text-[15px] font-semibold tracking-tight">{formatCoverageDuration(metric.seconds(), locale())}</span>
                    <span class="text-[11px] font-medium" style={{ color: metric.color }}>
                      {formatCoveragePercent(metric.seconds(), total())}
                    </span>
                  </div>
                </div>
              )}
            </For>
          </div>
          <CoverageProportionBar collectedSec={collected()} uncollectedSec={missing()} totalSec={total()} />
          <div class="flex items-center justify-between gap-2 text-[11px] text-[var(--label-secondary)]">
            <span>{t("cov.totalDuration")} {formatCoverageDuration(total(), locale())}</span>
            <Show when={!gaps().length}>
              <Show when={missing() === 0 && total() > 0} fallback={t("cov.noSegmentDetails")}>
                <span class="inline-flex items-center gap-1 text-[var(--status-ok)]">
                  <CheckIcon class="size-3.5" />{t("cov.noGaps")}
                </span>
              </Show>
            </Show>
          </div>
        </div>
        <Show when={gaps().length}>
          <GapList segments={gaps()} total={props.cov.gapDetails?.totalCount ?? gaps().length} />
        </Show>
      </div>
    </div>
  );
}

export function CoverageDetailsPanel(props: CoverageDetailsPanelProps) {
  return (
    <section class="macos-card overflow-hidden">
      <div class="px-4 py-2.5 border-b border-[var(--separator)] flex items-center gap-2">
        <h2 class="text-[13px] font-semibold">{t("cov.title")}</h2>
        <Show when={!props.compare}>
          <span class="px-1.5 py-0.5 rounded-md text-[10px] bg-[var(--surface-control)] text-[var(--label-secondary)]">
            {precisionText(props.current.archivedPrecision)}
          </span>
        </Show>
      </div>
      <div class="grid" classList={{ "lg:grid-cols-2": Boolean(props.compare) }}>
        <CoveragePeriod cov={props.current} title={props.compare ? t("cov.currentPeriod") : undefined} />
        <Show when={props.compare}>
          {(compare) => (
            <div class="min-w-0 border-t lg:border-t-0 lg:border-l border-[var(--separator)]">
              <CoveragePeriod cov={compare()} title={props.compareLabel
                ? `${t("cov.comparePeriod")} · ${props.compareLabel}` : t("cov.comparePeriod")} />
            </div>
          )}
        </Show>
      </div>
    </section>
  );
}
