import { For, Show } from "solid-js";
import { locale, t, type I18nKey } from "../../i18n";
import type { BucketCoverageState, BucketInspectionDto } from "../../ipc/types";
import type { FilterChip } from "../../stores/filterStore";
import {
  formatBytes,
  formatCoverageDuration,
  formatRangeDisplay,
} from "../../utils/format";
import { AppIcon } from "../common/AppIcon";
import { CloseIcon } from "../common/Icons";

interface BucketInspectionBarProps {
  startTs: number;
  endTs: number;
  previewDown: number;
  previewUp: number;
  previewState: BucketCoverageState;
  previewReason?: string | null;
  loading: boolean;
  detail?: BucketInspectionDto | null;
  error?: string | null;
  onAnalyzeRange: (startTs: number, endTs: number) => void;
  onFilterChip: (chip: FilterChip) => void;
  onClose: () => void;
}

function covReasonText(reason?: string | null): string {
  if (!reason) return t("bucket.gapHint");
  const key = `cov.reason.${reason}` as I18nKey;
  const translated = t(key);
  return translated === (key as string) ? reason : translated;
}

function covStateText(st: BucketCoverageState): string {
  const map: Record<BucketCoverageState, I18nKey> = {
    collected: "cov.state.collected",
    estimated: "cov.state.estimated",
    partial: "cov.state.partial",
    uncollected: "cov.state.uncollected",
    unknown: "cov.state.unknown",
    future: "cov.state.future",
  };
  return t(map[st]);
}

export function BucketInspectionBar(props: BucketInspectionBarProps) {
  const isGapOnly = () =>
    (props.previewState === "uncollected" || props.previewState === "unknown") &&
    props.previewDown + props.previewUp === 0;

  const durationSec = () => Math.max(1, props.endTs - props.startTs);
  const effectiveDown = () => props.detail?.downBytes ?? props.previewDown;
  const effectiveUp = () => props.detail?.upBytes ?? props.previewUp;
  const effectiveState = () => props.detail?.coverageState ?? props.previewState;
  const effectiveReason = () => props.detail?.coverageReason ?? props.previewReason;

  const handleAnalyze = () => {
    if (props.detail) {
      props.onAnalyzeRange(props.detail.suggestedZoomStartTs, props.detail.suggestedZoomEndTs);
      return;
    }
    if (durationSec() >= 15) {
      props.onAnalyzeRange(props.startTs, props.endTs);
    } else {
      const mid = Math.floor((props.startTs + props.endTs) / 2);
      props.onAnalyzeRange(mid - 7, mid + 8);
    }
  };

  return (
    <div
      class="mt-3 pt-3 border-t text-xs space-y-2.5"
      style={{ "border-color": "var(--separator)" }}
    >
      {/* Header Row: Time Range, Coverage State, Totals, Analyze + Close */}
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="flex flex-wrap items-center gap-2 tabular-nums">
          <span
            class="px-1.5 py-0.5 rounded text-[10.5px] font-semibold"
            style={{
              background: "var(--accent-soft)",
              color: "var(--accent)",
            }}
          >
            {t("bucket.title")}
          </span>
          <span class="font-semibold" style={{ color: "var(--label-primary)" }}>
            {formatRangeDisplay(props.startTs, props.endTs, locale(), durationSec() < 60)}
          </span>
          <Show when={effectiveState() !== "collected"}>
            <span
              class="px-1.5 py-0.5 rounded text-[10px] font-medium"
              style={{
                background:
                  effectiveState() === "uncollected"
                    ? "var(--status-danger-soft)"
                    : "var(--status-warn-soft)",
                color:
                  effectiveState() === "uncollected"
                    ? "var(--status-danger)"
                    : "var(--status-warn)",
              }}
            >
              {covStateText(effectiveState())}
              <Show when={props.detail && effectiveState() === "partial"}>
                {" "}
                ({formatCoverageDuration(props.detail!.coveredSec, locale())} /{" "}
                {formatCoverageDuration(props.detail!.durationSec, locale())})
              </Show>
            </span>
          </Show>
          <Show when={!isGapOnly()}>
            <span class="font-medium" style={{ color: "var(--metric-down)" }}>
              ↓ {formatBytes(effectiveDown())}
            </span>
            <span class="font-medium" style={{ color: "var(--metric-up)" }}>
              ↑ {formatBytes(effectiveUp())}
            </span>
            <Show when={props.detail}>
              {(d) => (
                <span style={{ color: "var(--label-secondary)" }}>
                  · {t("bucket.conns")} {d().connCount.toLocaleString()}
                </span>
              )}
            </Show>
          </Show>
        </div>

        <div class="flex items-center gap-1.5 shrink-0">
          <Show when={!isGapOnly()}>
            <button
              type="button"
              onClick={handleAnalyze}
              class="px-2.5 py-1 rounded-md text-[11px] font-medium cursor-pointer transition-colors"
              style={{
                background: "var(--accent)",
                color: "#ffffff",
              }}
            >
              {props.detail
                ? props.detail.canZoomDirectly
                  ? t("bucket.analyze")
                  : t("bucket.expand15s")
                : durationSec() >= 15
                ? t("bucket.analyze")
                : t("bucket.expand15s")}
            </button>
          </Show>
          <button
            type="button"
            onClick={props.onClose}
            title={t("bucket.close")}
            class="macos-icon-btn !w-6 !h-6"
          >
            <CloseIcon class="w-3 h-3" />
          </button>
        </div>
      </div>

      {/* Gap-Only Message (Zero IPC Fired) */}
      <Show when={isGapOnly()}>
        <div class="text-[11.5px]" style={{ color: "var(--label-secondary)" }}>
          {covReasonText(effectiveReason())}
        </div>
      </Show>

      {/* Valid Bucket Details: Top Apps & Top Domains */}
      <Show when={!isGapOnly()}>
        <Show when={props.error}>
          <div class="text-[11px]" style={{ color: "var(--status-danger)" }}>
            {props.error}
          </div>
        </Show>
        <Show
          when={!props.loading || props.detail}
          fallback={
            <div class="text-[11px]" style={{ color: "var(--label-tertiary)" }}>
              {t("bucket.loading")}
            </div>
          }
        >
          <Show when={props.detail}>
            {(d) => (
              <div class="grid grid-cols-1 md:grid-cols-2 gap-3 pt-0.5">
                {/* Top Apps */}
                <div class="space-y-1">
                  <div
                    class="text-[10.5px] font-medium"
                    style={{ color: "var(--label-tertiary)" }}
                  >
                    {t("bucket.topApps")}
                  </div>
                  <Show
                    when={d().topApps.length > 0}
                    fallback={
                      <div class="text-[11px]" style={{ color: "var(--label-tertiary)" }}>
                        —
                      </div>
                    }
                  >
                    <div class="flex flex-wrap gap-1.5">
                      <For each={d().topApps}>
                        {(app) => (
                          <button
                            type="button"
                            onClick={() =>
                              props.onFilterChip({
                                kind: "app",
                                id: app.id,
                                value: app.key,
                                label: app.name,
                              })
                            }
                            class="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-md text-[11px] cursor-pointer transition-colors hover:opacity-85"
                            style={{
                              background: "var(--surface-control)",
                              color: "var(--label-primary)",
                            }}
                          >
                            <AppIcon name={app.name} iconCache={app.iconCache} size={14} />
                            <span class="max-w-[120px] truncate font-medium">{app.name}</span>
                            <span
                              class="tabular-nums text-[10.5px]"
                              style={{ color: "var(--label-secondary)" }}
                            >
                              {formatBytes(app.totalBytes)}
                            </span>
                          </button>
                        )}
                      </For>
                    </div>
                  </Show>
                </div>

                {/* Top Domains */}
                <div class="space-y-1">
                  <div
                    class="text-[10.5px] font-medium"
                    style={{ color: "var(--label-tertiary)" }}
                  >
                    {t("bucket.topDomains")}
                  </div>
                  <Show
                    when={d().topDomains.length > 0}
                    fallback={
                      <div class="text-[11px]" style={{ color: "var(--label-tertiary)" }}>
                        —
                      </div>
                    }
                  >
                    <div class="flex flex-wrap gap-1.5">
                      <For each={d().topDomains}>
                        {(dom) => (
                          <button
                            type="button"
                            onClick={() =>
                              props.onFilterChip({
                                kind: "domain",
                                value: dom.key,
                                label: dom.name,
                              })
                            }
                            class="inline-flex items-center gap-1.5 px-2 py-0.5 rounded-md text-[11px] cursor-pointer transition-colors hover:opacity-85"
                            style={{
                              background: "var(--surface-control)",
                              color: "var(--label-primary)",
                            }}
                          >
                            <span class="font-mono max-w-[150px] truncate font-medium">
                              {dom.name}
                            </span>
                            <span
                              class="tabular-nums text-[10.5px]"
                              style={{ color: "var(--label-secondary)" }}
                            >
                              {formatBytes(dom.totalBytes)}
                            </span>
                          </button>
                        )}
                      </For>
                    </div>
                  </Show>
                </div>
              </div>
            )}
          </Show>
        </Show>
      </Show>
    </div>
  );
}
