import { createMemo, For, onCleanup, onMount, Show } from "solid-js";
import { locale, t } from "../../i18n";
import type { CoverageSummaryDto } from "../../ipc/types";
import { formatCoveragePercent, isCollectedSegment } from "../../utils/coverage";
import { formatCoverageDuration, formatRangeDisplay } from "../../utils/format";
import { CheckIcon, CloseIcon } from "../common/Icons";

interface CoverageDetailsPopoverProps {
  current: CoverageSummaryDto;
  compare?: CoverageSummaryDto | null;
  compareLabel?: string;
  anchorRect?: DOMRect | null;
  onClose: () => void;
}

function precisionText(prec: string): string {
  if (prec === "hour_archived") return t("cov.precision.hour_archived");
  if (prec === "day_archived") return t("cov.precision.day_archived");
  return t("cov.precision.exact");
}

function PeriodCoverageBlock(props: { title: string; cov: CoverageSummaryDto }) {
  const collectedSec = createMemo(
    () => props.cov.activeSec + props.cov.estimatedSec + props.cov.partialSec
  );
  const uncollectedSec = createMemo(
    () => props.cov.missingSec + props.cov.unknownSec
  );
  const totalSec = createMemo(() =>
    Math.max(props.cov.totalSec, collectedSec() + uncollectedSec())
  );

  // Merge contiguous non-collected segments into unified yellow "uncollected" spans
  const uncollectedSegments = createMemo(() => {
    const raw = props.cov.segments.filter((s) => !isCollectedSegment(s.state));
    const merged: { startTs: number; endTs: number }[] = [];
    for (const seg of raw) {
      const last = merged[merged.length - 1];
      if (last && seg.startTs <= last.endTs) {
        last.endTs = Math.max(last.endTs, seg.endTs);
      } else {
        merged.push({ startTs: seg.startTs, endTs: seg.endTs });
      }
    }
    return merged;
  });

  return (
    <div class="space-y-3 min-w-0">
      {/* Period Header */}
      <div class="flex items-center justify-between gap-2">
        <span
          class="text-[12px] font-semibold truncate"
          style={{ color: "var(--label-primary)" }}
        >
          {props.title}
        </span>
        <span
          class="px-2 py-0.5 rounded-md text-[10px] font-medium shrink-0"
          style={{
            background: "var(--surface-control)",
            color: "var(--label-secondary)",
          }}
        >
          {precisionText(props.cov.archivedPrecision)}
        </span>
      </div>

      {/* Binary 2-Card Summary (Green = Collected / Yellow = Uncollected) */}
      <div class="grid grid-cols-2 gap-2.5 tabular-nums">
        <div
          class="rounded-xl border px-3 py-2.5 space-y-1"
          style={{
            background: "var(--surface-elevated)",
            "border-color": "var(--separator)",
          }}
        >
          <div class="flex items-center justify-between gap-1.5 text-[10.5px]">
            <span
              class="inline-flex items-center gap-1.5 font-medium"
              style={{ color: "var(--label-secondary)" }}
            >
              <span
                class="w-2 h-2 rounded-full shrink-0"
                style={{ background: "var(--status-ok)" }}
              />
              {t("cov.state.collected")}
            </span>
            <span class="font-medium" style={{ color: "var(--label-tertiary)" }}>
              {formatCoveragePercent(collectedSec(), totalSec())}
            </span>
          </div>
          <div
            class="text-[14px] font-semibold tracking-tight"
            style={{ color: "var(--status-ok)" }}
          >
            {formatCoverageDuration(collectedSec(), locale())}
          </div>
        </div>

        <div
          class="rounded-xl border px-3 py-2.5 space-y-1"
          style={{
            background: "var(--surface-elevated)",
            "border-color": "var(--separator)",
          }}
        >
          <div class="flex items-center justify-between gap-1.5 text-[10.5px]">
            <span
              class="inline-flex items-center gap-1.5 font-medium"
              style={{ color: "var(--label-secondary)" }}
            >
              <span
                class="w-2 h-2 rounded-full shrink-0"
                style={{
                  background:
                    uncollectedSec() > 0
                      ? "var(--status-warn)"
                      : "var(--label-tertiary)",
                }}
              />
              {t("cov.state.uncollected")}
            </span>
            <span class="font-medium" style={{ color: "var(--label-tertiary)" }}>
              {formatCoveragePercent(uncollectedSec(), totalSec())}
            </span>
          </div>
          <div
            class="text-[14px] font-semibold tracking-tight"
            style={{
              color:
                uncollectedSec() > 0
                  ? "var(--status-warn)"
                  : "var(--label-secondary)",
            }}
          >
            {formatCoverageDuration(uncollectedSec(), locale())}
          </div>
        </div>
      </div>

      {/* Two-Tone Coverage Proportion Bar */}
      <Show when={totalSec() > 0}>
        <div
          class="w-full h-[6px] rounded-full overflow-hidden flex"
          style={{ background: "var(--rank-track)" }}
        >
          <Show when={collectedSec() > 0}>
            <div
              class="h-full min-w-[3px] cov-seg-collected"
              style={{ flex: `${collectedSec()} 1 0%` }}
            />
          </Show>
          <Show when={uncollectedSec() > 0}>
            <div
              class="h-full min-w-[3px] cov-seg-uncollected"
              style={{ flex: `${uncollectedSec()} 1 0%` }}
            />
          </Show>
        </div>
      </Show>

      {/* Uncollected Segments List or Complete Notice */}
      <Show
        when={uncollectedSegments().length > 0}
        fallback={
          <Show
            when={uncollectedSec() === 0 && totalSec() > 0}
            fallback={
              <div class="px-3 py-2 text-[11.5px]" style={{ color: "var(--label-secondary)" }}>
                {t("cov.noSegmentDetails")}
              </div>
            }
          >
            <div
              class="flex items-center gap-2 px-3 py-2 rounded-xl text-[11.5px] font-medium"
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
        <div class="space-y-1.5">
          <div
            class="flex items-center justify-between text-[10.5px] px-0.5"
            style={{ color: "var(--label-tertiary)" }}
          >
            <span>
              {t("cov.segmentsTitle")} ({uncollectedSegments().length})
            </span>
            <Show when={props.cov.segmentsTruncated}>
              <span>{t("cov.segmentsTruncated")}</span>
            </Show>
          </div>

          <div
            class="rounded-xl border overflow-hidden"
            style={{
              background: "var(--surface-elevated)",
              "border-color": "var(--separator)",
            }}
          >
            <div
              class="max-h-[188px] overflow-y-auto divide-y"
              style={{ "border-color": "var(--separator-subtle)" }}
            >
              <For each={uncollectedSegments()}>
                {(seg) => {
                  const dur = seg.endTs - seg.startTs;
                  return (
                    <div
                      class="flex items-center justify-between gap-2.5 px-3 py-2 text-[11px] tabular-nums"
                      style={{ "border-color": "var(--separator-subtle)" }}
                    >
                      <div class="flex items-center gap-2 min-w-0">
                        <span
                          class="px-1.5 py-0.5 rounded text-[10px] font-medium shrink-0"
                          style={{
                            background: "var(--status-warn-soft)",
                            color: "var(--status-warn)",
                          }}
                        >
                          {t("cov.state.uncollected")}
                        </span>
                        <span
                          class="truncate"
                          style={{ color: "var(--label-primary)" }}
                        >
                          {formatRangeDisplay(seg.startTs, seg.endTs, locale(), dur < 120)}
                        </span>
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
      </Show>
    </div>
  );
}

export function CoverageDetailsPopover(props: CoverageDetailsPopoverProps) {
  let panelRef: HTMLDivElement | undefined;

  onMount(() => {
    const onMouseDown = (e: MouseEvent) => {
      const target = e.target as HTMLElement | null;
      if (panelRef && panelRef.contains(target)) return;
      if (target?.closest("[data-cov-trigger]")) return;
      props.onClose();
    };
    window.addEventListener("mousedown", onMouseDown);
    onCleanup(() => window.removeEventListener("mousedown", onMouseDown));
  });

  const panelStyle = createMemo(() => {
    const hasCompare = Boolean(props.compare);
    const vw = typeof window !== "undefined" ? window.innerWidth : 1024;
    const vh = typeof window !== "undefined" ? window.innerHeight : 768;
    const width = Math.min(hasCompare ? 680 : 440, vw - 32);
    const rect = props.anchorRect;

    const preferredLeft = rect ? rect.right - width : vw - width - 20;
    const left = Math.max(16, Math.min(preferredLeft, vw - width - 16));

    if (rect) {
      const spaceBelow = vh - rect.bottom - 16;
      const spaceAbove = rect.top - 16;
      if (spaceBelow >= 280 || spaceBelow >= spaceAbove) {
        const top = Math.max(16, rect.bottom + 8);
        return {
          position: "fixed" as const,
          left: `${left}px`,
          top: `${top}px`,
          width: `${width}px`,
          "max-height": `${Math.max(220, vh - top - 16)}px`,
          "z-index": 55,
        };
      }
      const bottom = Math.max(16, vh - rect.top + 8);
      return {
        position: "fixed" as const,
        left: `${left}px`,
        bottom: `${bottom}px`,
        width: `${width}px`,
        "max-height": `${Math.max(220, rect.top - 24)}px`,
        "z-index": 55,
      };
    }

    return {
      position: "fixed" as const,
      left: `${left}px`,
      top: "94px",
      width: `${width}px`,
      "max-height": `${Math.max(240, vh - 110)}px`,
      "z-index": 55,
    };
  });

  return (
    <div
      ref={panelRef}
      style={{
        ...panelStyle(),
        background: "var(--surface-popover)",
        "border-color": "var(--popover-border)",
        "box-shadow": "var(--shadow-popover)",
        "backdrop-filter": "blur(26px)",
        "-webkit-backdrop-filter": "blur(26px)",
      }}
      class="rounded-2xl border overflow-hidden flex flex-col"
      onClick={(e) => e.stopPropagation()}
    >
      {/* Popover Header */}
      <div
        class="flex items-center justify-between gap-2 px-4 py-2.5 border-b shrink-0"
        style={{
          background: "var(--surface-subtle)",
          "border-color": "var(--separator)",
        }}
      >
        <span class="text-xs font-semibold" style={{ color: "var(--label-primary)" }}>
          {t("cov.title")}
        </span>
        <button
          type="button"
          onClick={props.onClose}
          class="macos-icon-btn !w-6 !h-6"
          title={t("bucket.close")}
        >
          <CloseIcon class="w-3 h-3" />
        </button>
      </div>

      {/* Popover Content (Side-by-side when compare period is present) */}
      <div
        class={`overflow-y-auto p-4 ${
          props.compare ? "grid grid-cols-1 md:grid-cols-2 gap-4" : "space-y-3"
        }`}
      >
        <PeriodCoverageBlock title={t("cov.currentPeriod")} cov={props.current} />

        <Show when={props.compare}>
          {(cmp) => (
            <div
              class="pt-3 border-t md:pt-0 md:border-t-0 md:border-l md:pl-4"
              style={{ "border-color": "var(--separator)" }}
            >
              <PeriodCoverageBlock
                title={
                  props.compareLabel
                    ? `${t("cov.comparePeriod")} · ${props.compareLabel}`
                    : t("cov.comparePeriod")
                }
                cov={cmp()}
              />
            </div>
          )}
        </Show>
      </div>
    </div>
  );
}
