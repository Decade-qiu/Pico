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
    const key = `cov.reason.${reason}` as I18nKey;
    const translated = t(key);
    if (translated !== (key as string) && !labels.includes(translated)) {
      labels.push(translated);
    }
  }
  return labels.length > 0 ? labels.join(" / ") : null;
}

function formatGapCount(count: number, truncated: boolean): string {
  if (truncated) {
    return t("cov.gapCountTruncated").replace("{n}", String(count));
  }
  if (count === 1) return t("cov.gapCountOne");
  return t("cov.gapCount").replace("{n}", String(count));
}

function CoverageProportionBar(props: {
  collectedSec: number;
  uncollectedSec: number;
  totalSec: number;
  heightClass?: string;
}) {
  return (
    <Show when={props.totalSec > 0}>
      <div
        class={`w-full ${props.heightClass ?? "h-[6px]"} rounded-full overflow-hidden flex ${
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

function UncollectedSegmentsList(props: {
  segments: MergedUncollectedSegment[];
  truncated: boolean;
}) {
  return (
    <div class="flex flex-col gap-2 min-w-0">
      <div class="flex items-center justify-between gap-2 text-[11px]">
        <div class="flex items-center gap-1.5 min-w-0">
          <span class="font-medium" style={{ color: "var(--label-secondary)" }}>
            {t("cov.segmentsTitle")}
          </span>
          <span
            class="px-1.5 rounded-full text-[10px] font-medium tabular-nums"
            style={{
              background: "var(--status-warn-soft)",
              color: "var(--status-warn)",
            }}
          >
            {props.segments.length}
          </span>
        </div>
        <Show when={props.truncated}>
          <span class="text-[10.5px] shrink-0" style={{ color: "var(--label-tertiary)" }}>
            {t("cov.segmentsTruncated")}
          </span>
        </Show>
      </div>

      <div
        class="rounded-[10px] border overflow-hidden"
        style={{
          background: "var(--surface-elevated)",
          "border-color": "var(--separator-subtle)",
        }}
      >
        <div
          class="max-h-[126px] overflow-y-auto divide-y"
          style={{ "border-color": "var(--separator-subtle)" }}
        >
          <For each={props.segments}>
            {(seg) => {
              const dur = seg.endTs - seg.startTs;
              const reasonLabel = () => formatSegmentReasons(seg.reasons);
              return (
                <div
                  class="flex items-center justify-between gap-3 px-3 py-1.5 text-[11.5px] tabular-nums transition-colors hover:bg-black/[0.02] dark:hover:bg-white/[0.03]"
                  style={{ "border-color": "var(--separator-subtle)" }}
                >
                  <div class="flex items-center gap-2 min-w-0">
                    <span
                      class="w-1.5 h-1.5 rounded-full shrink-0"
                      style={{ background: "var(--status-warn)" }}
                    />
                    <span
                      class="font-medium shrink-0"
                      style={{ color: "var(--label-primary)" }}
                    >
                      {formatRangeDisplay(seg.startTs, seg.endTs, locale(), dur < 120)}
                    </span>
                    <Show when={reasonLabel()}>
                      {(reason) => (
                        <span
                          class="truncate text-[10.5px]"
                          style={{ color: "var(--label-tertiary)" }}
                          title={reason()}
                        >
                          · {reason()}
                        </span>
                      )}
                    </Show>
                  </div>
                  <span
                    class="text-[11px] font-medium shrink-0"
                    style={{ color: "var(--label-secondary)" }}
                  >
                    {formatCoverageDuration(dur, locale())}
                  </span>
                </div>
              );
            }}
          </For>
        </div>
      </div>
    </div>
  );
}

function ComparePeriodColumn(props: { title: string; cov: CoverageSummaryDto }) {
  const collectedSec = createMemo(
    () => props.cov.activeSec + props.cov.estimatedSec + props.cov.partialSec
  );
  const uncollectedSec = createMemo(
    () => props.cov.missingSec + props.cov.unknownSec
  );
  const totalSec = createMemo(() =>
    Math.max(props.cov.totalSec, collectedSec() + uncollectedSec())
  );
  const uncollectedSegments = createMemo(() =>
    mergeUncollectedSegments(props.cov.segments)
  );

  return (
    <div class="px-4 py-3.5 space-y-3 min-w-0">
      {/* Period Sub-Header */}
      <div class="flex items-center justify-between gap-2">
        <span
          class="text-[12px] font-semibold truncate"
          style={{ color: "var(--label-primary)" }}
        >
          {props.title}
        </span>
        <span
          class="px-1.5 py-0.5 rounded-md text-[10px] font-medium shrink-0"
          style={{
            background: "var(--surface-control)",
            color: "var(--label-secondary)",
          }}
        >
          {precisionText(props.cov.archivedPrecision)}
        </span>
      </div>

      {/* Inline Binary Summary Strip */}
      <div class="flex flex-wrap items-center gap-x-5 gap-y-1.5 tabular-nums">
        <div class="flex items-baseline gap-1.5">
          <span
            class="w-1.5 h-1.5 rounded-full self-center shrink-0"
            style={{ background: "var(--status-ok)" }}
          />
          <span class="text-[11px] font-medium" style={{ color: "var(--label-secondary)" }}>
            {t("cov.state.collected")}
          </span>
          <span
            class="text-[14px] font-semibold tracking-tight"
            style={{ color: "var(--label-primary)" }}
          >
            {formatCoverageDuration(collectedSec(), locale())}
          </span>
          <span class="text-[11px] font-medium" style={{ color: "var(--status-ok)" }}>
            {formatCoveragePercent(collectedSec(), totalSec())}
          </span>
        </div>

        <div class="flex items-baseline gap-1.5">
          <span
            class="w-1.5 h-1.5 rounded-full self-center shrink-0"
            style={{
              background:
                uncollectedSec() > 0 ? "var(--status-warn)" : "var(--label-tertiary)",
            }}
          />
          <span class="text-[11px] font-medium" style={{ color: "var(--label-secondary)" }}>
            {t("cov.state.uncollected")}
          </span>
          <span
            class="text-[14px] font-semibold tracking-tight"
            style={{
              color:
                uncollectedSec() > 0 ? "var(--status-warn)" : "var(--label-secondary)",
            }}
          >
            {formatCoverageDuration(uncollectedSec(), locale())}
          </span>
          <span
            class="text-[11px] font-medium"
            style={{
              color:
                uncollectedSec() > 0 ? "var(--status-warn)" : "var(--label-tertiary)",
            }}
          >
            {formatCoveragePercent(uncollectedSec(), totalSec())}
          </span>
        </div>
      </div>

      <CoverageProportionBar
        collectedSec={collectedSec()}
        uncollectedSec={uncollectedSec()}
        totalSec={totalSec()}
        heightClass="h-[5px]"
      />

      <Show
        when={uncollectedSegments().length > 0}
        fallback={
          <Show
            when={uncollectedSec() === 0 && totalSec() > 0}
            fallback={
              <div class="text-[11px]" style={{ color: "var(--label-tertiary)" }}>
                {t("cov.noSegmentDetails")}
              </div>
            }
          >
            <div
              class="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-[11px] font-medium"
              style={{
                background: "var(--status-ok-soft)",
                color: "var(--status-ok)",
              }}
            >
              <CheckIcon class="w-3.5 h-3.5 shrink-0" />
              <span>{t("cov.noGaps")}</span>
            </div>
          </Show>
        }
      >
        <UncollectedSegmentsList
          segments={uncollectedSegments()}
          truncated={props.cov.segmentsTruncated}
        />
      </Show>
    </div>
  );
}

export function CoverageDetailsPanel(props: CoverageDetailsPanelProps) {
  const collectedSec = createMemo(
    () => props.current.activeSec + props.current.estimatedSec + props.current.partialSec
  );
  const uncollectedSec = createMemo(
    () => props.current.missingSec + props.current.unknownSec
  );
  const totalSec = createMemo(() =>
    Math.max(props.current.totalSec, collectedSec() + uncollectedSec())
  );
  const uncollectedSegments = createMemo(() =>
    mergeUncollectedSegments(props.current.segments)
  );

  return (
    <section class="macos-card overflow-hidden">
      {/* Header matching Overview dimension cards */}
      <div
        class="px-4 py-2.5 border-b flex items-center justify-between gap-2"
        style={{ "border-color": "var(--separator)" }}
      >
        <div class="flex items-center gap-2 min-w-0">
          <h2
            class="text-[13px] font-semibold tracking-tight truncate"
            style={{ color: "var(--label-primary)" }}
          >
            {t("cov.title")}
          </h2>
          <Show when={!props.compare}>
            <span
              class="px-1.5 py-0.5 rounded-md text-[10px] font-medium shrink-0"
              style={{
                background: "var(--surface-control)",
                color: "var(--label-secondary)",
              }}
            >
              {precisionText(props.current.archivedPrecision)}
            </span>
          </Show>
        </div>
      </div>

      {/* Body: Compare 2-Column vs Single Period Split / Compact Strip */}
      <Show
        when={props.compare}
        fallback={
          <Show
            when={uncollectedSegments().length > 0}
            fallback={
              /* Single Period Compact Strip (0 gaps or archived summary without segments) */
              <div class="px-4 py-3.5 space-y-2.5">
                <div class="flex flex-wrap items-center justify-between gap-3">
                  <div class="flex flex-wrap items-center gap-x-5 gap-y-1.5 tabular-nums">
                    <div class="flex items-baseline gap-1.5">
                      <span
                        class="w-1.5 h-1.5 rounded-full self-center shrink-0"
                        style={{ background: "var(--status-ok)" }}
                      />
                      <span
                        class="text-[11px] font-medium"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("cov.state.collected")}
                      </span>
                      <span
                        class="text-[15px] font-semibold tracking-tight"
                        style={{ color: "var(--label-primary)" }}
                      >
                        {formatCoverageDuration(collectedSec(), locale())}
                      </span>
                      <span
                        class="text-[11px] font-medium"
                        style={{ color: "var(--status-ok)" }}
                      >
                        {formatCoveragePercent(collectedSec(), totalSec())}
                      </span>
                    </div>

                    <span
                      class="hidden sm:block w-px h-3.5"
                      style={{ background: "var(--separator)" }}
                    />

                    <div class="flex items-baseline gap-1.5">
                      <span
                        class="w-1.5 h-1.5 rounded-full self-center shrink-0"
                        style={{
                          background:
                            uncollectedSec() > 0
                              ? "var(--status-warn)"
                              : "var(--label-tertiary)",
                        }}
                      />
                      <span
                        class="text-[11px] font-medium"
                        style={{ color: "var(--label-secondary)" }}
                      >
                        {t("cov.state.uncollected")}
                      </span>
                      <span
                        class="text-[15px] font-semibold tracking-tight"
                        style={{
                          color:
                            uncollectedSec() > 0
                              ? "var(--status-warn)"
                              : "var(--label-secondary)",
                        }}
                      >
                        {formatCoverageDuration(uncollectedSec(), locale())}
                      </span>
                      <span
                        class="text-[11px] font-medium"
                        style={{
                          color:
                            uncollectedSec() > 0
                              ? "var(--status-warn)"
                              : "var(--label-tertiary)",
                        }}
                      >
                        {formatCoveragePercent(uncollectedSec(), totalSec())}
                      </span>
                    </div>
                  </div>

                  <Show
                    when={uncollectedSec() === 0 && totalSec() > 0}
                    fallback={
                      <span class="text-[11px]" style={{ color: "var(--label-tertiary)" }}>
                        {t("cov.noSegmentDetails")}
                      </span>
                    }
                  >
                    <div
                      class="inline-flex items-center gap-1.5 px-2.5 py-1 rounded-lg text-[11px] font-medium"
                      style={{
                        background: "var(--status-ok-soft)",
                        color: "var(--status-ok)",
                      }}
                    >
                      <CheckIcon class="w-3.5 h-3.5 shrink-0" />
                      <span>{t("cov.noGaps")}</span>
                    </div>
                  </Show>
                </div>

                <CoverageProportionBar
                  collectedSec={collectedSec()}
                  uncollectedSec={uncollectedSec()}
                  totalSec={totalSec()}
                />
              </div>
            }
          >
            {/* Single Period Horizontal 2-Column Split (Summary | Uncollected Segments) */}
            <div class="grid grid-cols-1 md:grid-cols-[minmax(244px,36%)_1fr] xl:grid-cols-[310px_1fr]">
              {/* Left Summary Column */}
              <div
                class="px-4 py-3.5 flex flex-col justify-between gap-3 md:border-r"
                style={{ "border-color": "var(--separator)" }}
              >
                <div class="grid grid-cols-2 gap-3.5 tabular-nums">
                  <div class="min-w-0">
                    <div
                      class="flex items-center gap-1.5 text-[11px] font-medium"
                      style={{ color: "var(--label-secondary)" }}
                    >
                      <span
                        class="w-1.5 h-1.5 rounded-full shrink-0"
                        style={{ background: "var(--status-ok)" }}
                      />
                      <span>{t("cov.state.collected")}</span>
                    </div>
                    <div
                      class="mt-1 text-[15px] font-semibold tracking-tight leading-snug whitespace-nowrap"
                      style={{ color: "var(--label-primary)" }}
                    >
                      {formatCoverageDuration(collectedSec(), locale())}
                    </div>
                    <div
                      class="mt-0.5 text-[11px] font-medium"
                      style={{ color: "var(--status-ok)" }}
                    >
                      {formatCoveragePercent(collectedSec(), totalSec())}
                    </div>
                  </div>

                  <div class="min-w-0">
                    <div
                      class="flex items-center gap-1.5 text-[11px] font-medium"
                      style={{ color: "var(--label-secondary)" }}
                    >
                      <span
                        class="w-1.5 h-1.5 rounded-full shrink-0"
                        style={{ background: "var(--status-warn)" }}
                      />
                      <span>{t("cov.state.uncollected")}</span>
                    </div>
                    <div
                      class="mt-1 text-[15px] font-semibold tracking-tight leading-snug whitespace-nowrap"
                      style={{ color: "var(--status-warn)" }}
                    >
                      {formatCoverageDuration(uncollectedSec(), locale())}
                    </div>
                    <div
                      class="mt-0.5 text-[11px] font-medium"
                      style={{ color: "var(--status-warn)" }}
                    >
                      {formatCoveragePercent(uncollectedSec(), totalSec())}
                    </div>
                  </div>
                </div>

                <div class="space-y-1.5">
                  <CoverageProportionBar
                    collectedSec={collectedSec()}
                    uncollectedSec={uncollectedSec()}
                    totalSec={totalSec()}
                  />
                  <div
                    class="flex items-center justify-between gap-2 text-[10.5px] tabular-nums"
                    style={{ color: "var(--label-tertiary)" }}
                  >
                    <span>
                      {t("cov.totalDuration")}{" "}
                      {formatCoverageDuration(totalSec(), locale())}
                    </span>
                    <span>
                      {formatGapCount(
                        uncollectedSegments().length,
                        props.current.segmentsTruncated
                      )}
                    </span>
                  </div>
                </div>
              </div>

              {/* Right Uncollected Segments List */}
              <div
                class="px-4 py-3.5 border-t md:border-t-0 min-w-0"
                style={{ "border-color": "var(--separator)" }}
              >
                <UncollectedSegmentsList
                  segments={uncollectedSegments()}
                  truncated={props.current.segmentsTruncated}
                />
              </div>
            </div>
          </Show>
        }
      >
        {(cmp) => (
          <div class="grid grid-cols-1 lg:grid-cols-2">
            <ComparePeriodColumn title={t("cov.currentPeriod")} cov={props.current} />
            <div
              class="border-t lg:border-t-0 lg:border-l min-w-0"
              style={{ "border-color": "var(--separator)" }}
            >
              <ComparePeriodColumn
                title={
                  props.compareLabel
                    ? `${t("cov.comparePeriod")} · ${props.compareLabel}`
                    : t("cov.comparePeriod")
                }
                cov={cmp()}
              />
            </div>
          </div>
        )}
      </Show>
    </section>
  );
}
