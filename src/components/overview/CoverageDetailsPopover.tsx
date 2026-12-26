import { For, Show } from "solid-js";
import { locale, t, type I18nKey } from "../../i18n";
import type { CoverageState, CoverageSummaryDto } from "../../ipc/types";
import { formatCoverageDuration, formatRangeDisplay } from "../../utils/format";
import { CloseIcon } from "../common/Icons";

interface CoverageDetailsPopoverProps {
  current: CoverageSummaryDto;
  compare?: CoverageSummaryDto | null;
  compareLabel?: string;
  onClose: () => void;
}

function stateBadgeText(st: CoverageState): string {
  const key = `cov.state.${st}` as I18nKey;
  return t(key);
}

function reasonText(reason?: string): string | null {
  if (!reason) return null;
  const key = `cov.reason.${reason}` as I18nKey;
  const text = t(key);
  return text === (key as string) ? reason : text;
}

function precisionText(prec: string): string {
  if (prec === "hour_archived") return t("cov.precision.hour_archived");
  if (prec === "day_archived") return t("cov.precision.day_archived");
  return t("cov.precision.exact");
}

function PeriodCoverageBlock(props: { title: string; cov: CoverageSummaryDto }) {
  const gaps = () =>
    props.cov.segments.filter(
      (s) => s.state !== "active" && s.state !== "estimated"
    );

  return (
    <div class="space-y-2">
      <div class="flex items-center justify-between gap-2">
        <span class="text-[11.5px] font-semibold" style={{ color: "var(--label-primary)" }}>
          {props.title}
        </span>
        <span
          class="px-1.5 py-0.5 rounded text-[10px] font-medium"
          style={{
            background: "var(--surface-control)",
            color: "var(--label-secondary)",
          }}
        >
          {precisionText(props.cov.archivedPrecision)}
        </span>
      </div>

      {/* Breakdown metrics */}
      <div class="grid grid-cols-2 sm:grid-cols-4 gap-2 tabular-nums text-[11px]">
        <div
          class="rounded-lg px-2.5 py-1.5"
          style={{ background: "var(--surface-subtle)" }}
        >
          <div class="text-[10px]" style={{ color: "var(--label-tertiary)" }}>
            {t("cov.state.active")}
          </div>
          <div class="font-semibold mt-0.5" style={{ color: "var(--status-ok)" }}>
            {formatCoverageDuration(props.cov.activeSec, locale())}
          </div>
        </div>

        <Show when={props.cov.estimatedSec > 0}>
          <div
            class="rounded-lg px-2.5 py-1.5"
            style={{ background: "var(--surface-subtle)" }}
          >
            <div class="text-[10px]" style={{ color: "var(--label-tertiary)" }}>
              {t("cov.state.estimated")}
            </div>
            <div class="font-semibold mt-0.5" style={{ color: "var(--accent)" }}>
              {formatCoverageDuration(props.cov.estimatedSec, locale())}
            </div>
          </div>
        </Show>

        <div
          class="rounded-lg px-2.5 py-1.5"
          style={{ background: "var(--surface-subtle)" }}
        >
          <div class="text-[10px]" style={{ color: "var(--label-tertiary)" }}>
            {t("cov.state.uncollected")}
          </div>
          <div
            class="font-semibold mt-0.5"
            style={{
              color:
                props.cov.missingSec > 0 ? "var(--status-danger)" : "var(--label-secondary)",
            }}
          >
            {formatCoverageDuration(props.cov.missingSec, locale())}
          </div>
        </div>

        <div
          class="rounded-lg px-2.5 py-1.5"
          style={{ background: "var(--surface-subtle)" }}
        >
          <div class="text-[10px]" style={{ color: "var(--label-tertiary)" }}>
            {t("cov.state.unknown")}
          </div>
          <div
            class="font-semibold mt-0.5"
            style={{
              color:
                props.cov.unknownSec > 0 ? "var(--status-warn)" : "var(--label-secondary)",
            }}
          >
            {formatCoverageDuration(props.cov.unknownSec, locale())}
          </div>
        </div>
      </div>

      {/* Gap Segments List */}
      <Show
        when={gaps().length > 0}
        fallback={
          <div class="text-[11px]" style={{ color: "var(--label-tertiary)" }}>
            {props.cov.estimatedSec > 0 ? t("cov.estimatedBanner") : t("cov.noGaps")}
          </div>
        }
      >
        <div class="space-y-1 max-h-[150px] overflow-y-auto no-scrollbar">
          <div class="flex items-center justify-between text-[10.5px]" style={{ color: "var(--label-tertiary)" }}>
            <span>{t("cov.segmentsTitle")}</span>
            <Show when={props.cov.segmentsTruncated}>
              <span>{t("cov.segmentsTruncated")}</span>
            </Show>
          </div>
          <For each={gaps()}>
            {(seg) => (
              <div
                class="flex items-center justify-between gap-2 px-2 py-1 rounded-md text-[11px] tabular-nums"
                style={{ background: "var(--surface-subtle)" }}
              >
                <div class="flex items-center gap-2 min-w-0">
                  <span
                    class="px-1.5 py-0.2 rounded text-[10px] font-medium shrink-0"
                    style={{
                      background:
                        seg.state === "paused" || seg.state === "disconnected"
                          ? "var(--status-danger-soft)"
                          : "var(--status-warn-soft)",
                      color:
                        seg.state === "paused" || seg.state === "disconnected"
                          ? "var(--status-danger)"
                          : "var(--status-warn)",
                    }}
                  >
                    {stateBadgeText(seg.state)}
                  </span>
                  <span class="truncate" style={{ color: "var(--label-primary)" }}>
                    {formatRangeDisplay(seg.startTs, seg.endTs, locale(), seg.endTs - seg.startTs < 120)}
                  </span>
                </div>
                <span class="text-[10.5px] shrink-0" style={{ color: "var(--label-tertiary)" }}>
                  {reasonText(seg.reason) ?? formatCoverageDuration(seg.endTs - seg.startTs, locale())}
                </span>
              </div>
            )}
          </For>
        </div>
      </Show>
    </div>
  );
}

export function CoverageDetailsPopover(props: CoverageDetailsPopoverProps) {
  return (
    <div
      class="macos-card p-3.5 border space-y-3"
      style={{
        background: "var(--surface-elevated)",
        "border-color": "var(--separator)",
        "box-shadow": "var(--shadow-card)",
      }}
    >
      <div
        class="flex items-center justify-between gap-2 pb-2 border-b"
        style={{ "border-color": "var(--separator)" }}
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

      <PeriodCoverageBlock title={t("cov.currentPeriod")} cov={props.current} />

      <Show when={props.compare}>
        {(cmp) => (
          <div class="pt-2 border-t" style={{ "border-color": "var(--separator)" }}>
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
  );
}
