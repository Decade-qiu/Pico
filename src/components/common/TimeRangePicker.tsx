import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { Portal } from "solid-js/web";
import { t, type I18nKey } from "../../i18n";
import { validateCustomRange } from "../../ipc/commands";
import type {
  CalendarPreset,
  LocalTimeValidation,
  RollingPreset,
  RangeIntent,
} from "../../ipc/types";
import { appSettings } from "../../stores/appStore";
import {
  applyCustomRange,
  compareCustomStart,
  compareMode,
  rangeIntent as overviewIntent,
  selectCalendarPreset,
  selectPreset,
  zoomRange,
} from "../../stores/filterStore";
import { formatLocalDateInput, formatLocalTimeInput } from "../../utils/format";
import {
  defaultDatesForCalendar,
  estimateCustomDataTier,
  formatCustomButtonLabel,
} from "../../utils/timeRange";
import { CalendarIcon, ChevronDownIcon, ClockIcon } from "./Icons";

const ROLLING_PRESETS: { id: RollingPreset; labelKey: I18nKey }[] = [
  { id: "1m", labelKey: "time.1m" },
  { id: "5m", labelKey: "time.5m" },
  { id: "1h", labelKey: "time.1h" },
  { id: "24h", labelKey: "time.24h" },
  { id: "7d", labelKey: "time.7d" },
];

const CALENDAR_PRESETS: { id: CalendarPreset; labelKey: I18nKey }[] = [
  { id: "today", labelKey: "time.today" },
  { id: "yesterday", labelKey: "time.yesterday" },
  { id: "this_week", labelKey: "time.thisWeek" },
  { id: "last_week", labelKey: "time.lastWeek" },
  { id: "this_month", labelKey: "time.thisMonth" },
  { id: "last_month", labelKey: "time.lastMonth" },
];

interface TimeRangePickerProps {
  compact?: boolean;
  intent?: RangeIntent;
  onSelect?: (intent: RangeIntent) => void;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

export function TimeRangePicker(props: TimeRangePickerProps) {
  const rangeIntent = () => props.intent ?? overviewIntent();
  const zoomed = () => !props.intent && zoomRange() !== null;
  const isRolling = (preset: RollingPreset) => {
    const range = rangeIntent();
    return !zoomed() && range.kind === "rolling" && range.preset === preset;
  };
  function select(intent: RangeIntent) {
    if (props.onSelect) props.onSelect(intent);
    else if (intent.kind === "rolling") selectPreset(intent.preset);
    else if (intent.kind === "calendar") selectCalendarPreset(intent.preset);
    else applyCustomRange(intent, compareMode(), compareMode() === "custom" ? compareCustomStart() : null);
    props.onOpenChange(false);
  }

  let wrapperRef: HTMLDivElement | undefined;
  let triggerRef: HTMLButtonElement | undefined;
  let popoverRef: HTMLDivElement | undefined;

  const [startDate, setStartDate] = createSignal("");
  const [startTime, setStartTime] = createSignal("");
  const [startOffsetSec, setStartOffsetSec] = createSignal<number | undefined>(undefined);
  const [endDate, setEndDate] = createSignal("");
  const [endTime, setEndTime] = createSignal("");
  const [endOffsetSec, setEndOffsetSec] = createSignal<number | undefined>(undefined);
  const [includeTime, setIncludeTime] = createSignal(false);
  const [validation, setValidation] = createSignal<LocalTimeValidation | null>(null);
  const [applying, setApplying] = createSignal(false);
  const [popoverLeft, setPopoverLeft] = createSignal<number>(16);
  const [popoverTop, setPopoverTop] = createSignal<number>(56);

  const isRollingInBar = (preset: RollingPreset) =>
    ROLLING_PRESETS.some((p) => p.id === preset);

  const isTriggerActive = createMemo(() => {
    const r = rangeIntent();
    return r.kind !== "rolling" || !isRollingInBar(r.preset);
  });
  const todayStr = createMemo(() => {
    void props.open;
    return formatLocalDateInput(new Date());
  });

  const activeCalendarPreset = createMemo<CalendarPreset | null>(() => {
    if (zoomed()) return null;
    const r = rangeIntent();
    return r.kind === "calendar" ? r.preset : null;
  });

  const triggerLabel = createMemo(() => {
    const r = rangeIntent();
    if (r.kind === "rolling") {
      if (props.compact || !isRollingInBar(r.preset)) {
        const key = `time.${r.preset}` as I18nKey;
        const found = t(key);
        return found === (key as string) ? r.preset : found;
      }
      return t("time.custom");
    }
    if (r.kind === "calendar") {
      const found = CALENDAR_PRESETS.find((c) => c.id === r.preset);
      return found ? t(found.labelKey) : r.preset;
    }
    if (r.kind === "custom_local") {
      return formatCustomButtonLabel(r.start_date, r.end_date, r.start_time, r.end_time);
    }
    const ds = new Date(r.start_ts * 1000);
    const de = new Date(Math.max(r.start_ts, r.end_ts - 1) * 1000);
    return formatCustomButtonLabel(formatLocalDateInput(ds), formatLocalDateInput(de));
  });

  const updatePopoverPosition = () => {
    if (!triggerRef) return;
    const rect = triggerRef.getBoundingClientRect();
    const width = Math.min(348, window.innerWidth - 24);
    const preferredLeft = rect.right - width;
    const clampedLeft = Math.max(12, Math.min(preferredLeft, window.innerWidth - width - 12));
    setPopoverLeft(clampedLeft);
    setPopoverTop(Math.min(rect.bottom + 6, Math.max(12, window.innerHeight - 360)));
  };

  // Sync draft fields whenever popover opens
  createEffect(() => {
    if (!props.open) return;
    setValidation(null);
    setStartOffsetSec(undefined);
    setEndOffsetSec(undefined);

    const r = rangeIntent();
    if (r.kind === "calendar") {
      const d = defaultDatesForCalendar(r.preset);
      setStartDate(d.startDate);
      setEndDate(d.endDate);
      setStartTime(d.startTime);
      setEndTime(d.endTime);
      setIncludeTime(false);
    } else if (r.kind === "custom_local") {
      setStartDate(r.start_date);
      setEndDate(r.end_date);
      const hasTime = Boolean(r.start_time?.trim() || r.end_time?.trim());
      setIncludeTime(hasTime);
      setStartTime(r.start_time ?? "");
      setEndTime(r.end_time ?? "");
      setStartOffsetSec(r.start_utc_offset_sec);
      setEndOffsetSec(r.end_utc_offset_sec);
    } else if (r.kind === "explicit") {
      const ds = new Date(r.start_ts * 1000);
      const de = new Date(r.end_ts * 1000);
      setStartDate(formatLocalDateInput(ds));
      setEndDate(formatLocalDateInput(de));
      setStartTime(formatLocalTimeInput(ds));
      setEndTime(formatLocalTimeInput(de));
      setIncludeTime(true);
    } else {
      const d = defaultDatesForCalendar("yesterday");
      setStartDate(d.startDate);
      setEndDate(formatLocalDateInput(new Date()));
      setStartTime("00:00");
      setEndTime(formatLocalTimeInput(new Date()));
      setIncludeTime(false);
    }

    updatePopoverPosition();
  });

  onMount(() => {
    const onDocMouseDown = (e: MouseEvent) => {
      if (!props.open) return;
      const target = e.target as Node;
      if (!wrapperRef?.contains(target) && !popoverRef?.contains(target)) {
        props.onOpenChange(false);
      }
    };
    const onResize = () => {
      if (props.open) updatePopoverPosition();
    };
    window.addEventListener("mousedown", onDocMouseDown);
    window.addEventListener("resize", onResize);
    onCleanup(() => {
      window.removeEventListener("mousedown", onDocMouseDown);
      window.removeEventListener("resize", onResize);
    });
  });

  const handleToggleIncludeTime = () => {
    const next = !includeTime();
    setIncludeTime(next);
    setStartOffsetSec(undefined);
    setEndOffsetSec(undefined);
    setValidation(null);
    if (next) {
      if (!startTime().trim()) setStartTime("00:00");
      if (!endTime().trim()) {
        setEndTime(
          endDate() === todayStr() ? formatLocalTimeInput(new Date()) : "23:59"
        );
      }
    }
  };

  const handleEditDateOrTime = (
    setter: (v: string) => void,
    value: string,
    isStart: boolean
  ) => {
    setter(value);
    if (isStart) setStartOffsetSec(undefined);
    else setEndOffsetSec(undefined);
    setValidation(null);
  };

  const estimatedTier = createMemo(() => {
    const settings = appSettings();
    return estimateCustomDataTier(
      startDate(),
      includeTime() ? startTime() : undefined,
      endDate(),
      includeTime() ? endTime() : undefined,
      settings.retentionMinuteDays,
      settings.retentionHourDays
    );
  });

  const tierHintMeta = createMemo(() => {
    const tier = estimatedTier();
    if (!tier) return null;
    if (tier === "minute") {
      return {
        text: t("time.tierHint.minute"),
        dotColor: "var(--status-ok)",
        bg: "var(--surface-subtle)",
        color: "var(--label-secondary)",
      };
    }
    if (tier === "hour") {
      return {
        text: t("time.tierHint.hour"),
        dotColor: "var(--accent)",
        bg: "var(--surface-subtle)",
        color: "var(--label-secondary)",
      };
    }
    return {
      text: includeTime()
        ? t("time.tierHint.dayIgnoreTime")
        : t("time.tierHint.day"),
      dotColor: "var(--status-warn)",
      bg: "var(--status-warn-soft)",
      color: "var(--status-warn)",
    };
  });

  const errorMessage = createMemo(() => {
    const v = validation();
    if (!v || v.ok) return null;
    switch (v.errorCode) {
      case "future_start":
        return t("time.err.futureStart");
      case "inverted_or_empty_range":
        return t("time.err.invertedOrEmpty");
      case "ambiguous_local_time":
        return t("time.err.ambiguousTime");
      case "nonexistent_local_time":
        return t("time.err.nonexistentTime");
      default:
        return t("time.err.invalidDate");
    }
  });

  const handleApply = async () => {
    const sDate = startDate().trim();
    const eDate = endDate().trim();
    if (!sDate || !eDate) {
      setValidation({
        ok: false,
        clippedToNow: false,
        errorCode: "invalid_start_date",
        startOffsetCandidates: [],
        endOffsetCandidates: [],
      });
      return;
    }

    const withTime = includeTime();
    const sTime = withTime ? startTime().trim() || undefined : undefined;
    const eTime = withTime ? endTime().trim() || undefined : undefined;
    const sOffset = withTime ? startOffsetSec() : undefined;
    const eOffset = withTime ? endOffsetSec() : undefined;

    setApplying(true);
    try {
      const res = await validateCustomRange({
        startDate: sDate,
        startTime: sTime,
        startUtcOffsetSec: sOffset,
        endDate: eDate,
        endTime: eTime,
        endUtcOffsetSec: eOffset,
      });
      if (!props.open) return;
      setValidation(res);
      if (!res.ok) return;

      select({
        kind: "custom_local",
        start_date: sDate,
        start_time: sTime,
        start_utc_offset_sec: sOffset,
        end_date: eDate,
        end_time: eTime,
        end_utc_offset_sec: eOffset,
      });
    } catch {
      if (!props.open) return;
      setValidation({
        ok: false,
        clippedToNow: false,
        errorCode: "invalid_custom_range",
        startOffsetCandidates: [],
        endOffsetCandidates: [],
      });
    } finally {
      setApplying(false);
    }
  };

  const handlePopoverKeyDown = (e: KeyboardEvent) => {
    if (e.isComposing) return;
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      props.onOpenChange(false);
    } else if (e.key === "Enter" && !applying()) {
      const target = e.target as HTMLElement | null;
      if (target?.tagName === "INPUT") {
        e.preventDefault();
        void handleApply();
      }
    }
  };

  return (
    <div ref={wrapperRef} class="relative inline-flex items-center gap-1.5">
      {/* Default width: 5 rolling presets (1m / 5m / 1h / 24h / 7d) */}
      <Show when={!props.compact}>
        <div class="macos-segmented">
          <For each={ROLLING_PRESETS}>
            {(item) => {
              const active = () => isRolling(item.id);
              return (
                <button
                  type="button"
                  data-active={active()}
                  onClick={() => select({ kind: "rolling", preset: item.id })}
                  class="macos-segmented-btn"
                >
                  {t(item.labelKey)}
                </button>
              );
            }}
          </For>
        </div>
      </Show>

      {/* Custom / Calendar Range Trigger Button */}
      <button
        ref={triggerRef}
        type="button"
        onClick={() => props.onOpenChange(!props.open)}
        class="inline-flex items-center gap-1.5 px-2.5 py-[4px] rounded-[8px] text-[11.5px] font-medium cursor-pointer transition-colors border whitespace-nowrap"
        style={{
          background:
            isTriggerActive() || props.open
              ? "var(--accent-soft)"
              : "var(--surface-control)",
          color:
            isTriggerActive() || props.open
              ? "var(--accent)"
              : "var(--label-primary)",
          "border-color":
            isTriggerActive() || props.open
              ? "var(--accent-border)"
              : "var(--separator)",
        }}
      >
        <Show
          when={rangeIntent().kind === "rolling" && (props.compact || isTriggerActive())}
          fallback={<CalendarIcon class="w-3.5 h-3.5 opacity-85" />}
        >
          <ClockIcon class="w-3.5 h-3.5 opacity-80" />
        </Show>
        <span class="tabular-nums truncate" classList={{ "max-w-28": props.compact }} title={triggerLabel()}>{triggerLabel()}</span>
        <ChevronDownIcon
          class={`w-3 h-3 opacity-75 transition-transform duration-150 ${
            props.open ? "rotate-180" : ""
          }`}
        />
      </button>

      {/* Viewport-Clamped Custom & Calendar Popover */}
      <Show when={props.open}>
        <Portal>
          <div
            ref={popoverRef}
            style={{
              position: "fixed",
              left: `${popoverLeft()}px`,
              top: `${popoverTop()}px`,
              width: "min(348px, calc(100vw - 24px))",
              "max-height": "calc(100vh - 72px)",
              "z-index": 40,
            }}
            class="macos-context-menu !p-3.5 space-y-3 text-xs overflow-y-auto"
            onClick={(e) => e.stopPropagation()}
            onKeyDown={handlePopoverKeyDown}
          >
          {/* Compact mode: fold 5 rolling presets neatly at top */}
          <Show when={props.compact}>
            <div class="space-y-1.5">
              <div
                class="text-[10.5px] font-medium"
                style={{ color: "var(--label-tertiary)" }}
              >
                {t("time.rolling")}
              </div>
              <div class="grid grid-cols-5 gap-1">
                <For each={ROLLING_PRESETS}>
                  {(item) => {
                    const active = () => isRolling(item.id);
                    return (
                      <button
                        type="button"
                        onClick={() => select({ kind: "rolling", preset: item.id })}
                        class="py-1 rounded-md text-[11px] font-medium cursor-pointer transition-colors text-center"
                        style={{
                          background: active() ? "var(--accent)" : "var(--surface-control)",
                          color: active() ? "#ffffff" : "var(--label-primary)",
                        }}
                      >
                        {t(item.labelKey)}
                      </button>
                    );
                  }}
                </For>
              </div>
            </div>
            <div class="border-t" style={{ "border-color": "var(--separator)" }} />
          </Show>

          {/* Natural Calendar Quick Shortcuts (1-click apply) */}
          <div class="space-y-1.5">
            <div
              class="text-[10.5px] font-medium"
              style={{ color: "var(--label-tertiary)" }}
            >
              {t("time.calendarQuick")}
            </div>
            <div class="grid grid-cols-3 gap-1.5">
              <For each={CALENDAR_PRESETS}>
                {(item) => {
                  const active = () => activeCalendarPreset() === item.id;
                  return (
                    <button
                      type="button"
                      onClick={() => select({ kind: "calendar", preset: item.id })}
                      class="py-1.5 px-2 rounded-lg text-[11.5px] font-medium cursor-pointer transition-colors text-center"
                      style={{
                        background: active() ? "var(--accent)" : "var(--surface-control)",
                        color: active() ? "#ffffff" : "var(--label-primary)",
                      }}
                    >
                      {t(item.labelKey)}
                    </button>
                  );
                }}
              </For>
            </div>
          </div>

          <div class="border-t" style={{ "border-color": "var(--separator)" }} />

          {/* Custom Date / Optional Time Range */}
          <div class="space-y-2">
            <div class="flex items-center justify-between gap-2">
              <span
                class="text-[10.5px] font-medium"
                style={{ color: "var(--label-tertiary)" }}
              >
                {t("time.customRange")}
              </span>
              <button
                type="button"
                onClick={handleToggleIncludeTime}
                class="inline-flex items-center gap-1 px-2 py-0.5 rounded-md text-[10.5px] font-medium cursor-pointer transition-colors"
                style={{
                  background: includeTime()
                    ? "var(--accent-soft)"
                    : "var(--surface-control)",
                  color: includeTime() ? "var(--accent)" : "var(--label-secondary)",
                }}
              >
                <ClockIcon class="w-3 h-3" />
                <span>{t("time.includeTime")}</span>
              </button>
            </div>

            <div class="space-y-1.5">
              <div
                class={`grid items-center gap-2 ${
                  includeTime() ? "grid-cols-[36px_1fr_92px]" : "grid-cols-[36px_1fr]"
                }`}
              >
                <label
                  class="text-[11px] font-medium"
                  style={{ color: "var(--label-secondary)" }}
                >
                  {t("time.start")}
                </label>
                <input
                  type="date"
                  max={todayStr()}
                  value={startDate()}
                  onInput={(e) =>
                    handleEditDateOrTime(setStartDate, e.currentTarget.value, true)
                  }
                  class="macos-input px-2 py-1 text-[11.5px] tabular-nums min-w-0"
                />
                <Show when={includeTime()}>
                  <input
                    type="time"
                    value={startTime()}
                    onInput={(e) =>
                      handleEditDateOrTime(setStartTime, e.currentTarget.value, true)
                    }
                    class="macos-input px-2 py-1 text-[11.5px] tabular-nums"
                  />
                </Show>
              </div>

              <div
                class={`grid items-center gap-2 ${
                  includeTime() ? "grid-cols-[36px_1fr_92px]" : "grid-cols-[36px_1fr]"
                }`}
              >
                <label
                  class="text-[11px] font-medium"
                  style={{ color: "var(--label-secondary)" }}
                >
                  {t("time.end")}
                </label>
                <input
                  type="date"
                  max={todayStr()}
                  value={endDate()}
                  onInput={(e) =>
                    handleEditDateOrTime(setEndDate, e.currentTarget.value, false)
                  }
                  class="macos-input px-2 py-1 text-[11.5px] tabular-nums min-w-0"
                />
                <Show when={includeTime()}>
                  <input
                    type="time"
                    value={endTime()}
                    onInput={(e) =>
                      handleEditDateOrTime(setEndTime, e.currentTarget.value, false)
                    }
                    class="macos-input px-2 py-1 text-[11.5px] tabular-nums"
                  />
                </Show>
              </div>
            </div>

            {/* Live Precision Tier Indicator */}
            <Show when={tierHintMeta()}>
              {(hint) => (
                <div
                  class="px-2.5 py-1.5 rounded-lg text-[10.5px] flex items-center gap-1.5 leading-snug"
                  style={{
                    background: hint().bg,
                    color: hint().color,
                  }}
                >
                  <span
                    class="w-1.5 h-1.5 rounded-full shrink-0"
                    style={{ background: hint().dotColor }}
                  />
                  <span>{hint().text}</span>
                </div>
              )}
            </Show>
          </div>

          {/* DST Ambiguous Time Offset Picker */}
          <Show
            when={
              (validation()?.startOffsetCandidates.length ?? 0) > 0 ||
              (validation()?.endOffsetCandidates.length ?? 0) > 0
            }
          >
            <div class="space-y-1.5">
              <Show when={(validation()?.startOffsetCandidates.length ?? 0) > 0}>
                <div class="flex items-center justify-between gap-2 text-[11px]">
                  <span style={{ color: "var(--label-secondary)" }}>
                    {t("time.pickStartOffset")}
                  </span>
                  <div class="flex items-center gap-1">
                    <For each={validation()!.startOffsetCandidates}>
                      {(cand) => (
                        <button
                          type="button"
                          onClick={() => setStartOffsetSec(cand.offsetSec)}
                          class="px-2 py-0.5 rounded-md text-[10.5px] font-medium tabular-nums cursor-pointer"
                          style={{
                            background:
                              startOffsetSec() === cand.offsetSec
                                ? "var(--accent)"
                                : "var(--surface-control)",
                            color:
                              startOffsetSec() === cand.offsetSec
                                ? "#ffffff"
                                : "var(--label-primary)",
                          }}
                        >
                          {cand.label}
                        </button>
                      )}
                    </For>
                  </div>
                </div>
              </Show>
              <Show when={(validation()?.endOffsetCandidates.length ?? 0) > 0}>
                <div class="flex items-center justify-between gap-2 text-[11px]">
                  <span style={{ color: "var(--label-secondary)" }}>
                    {t("time.pickEndOffset")}
                  </span>
                  <div class="flex items-center gap-1">
                    <For each={validation()!.endOffsetCandidates}>
                      {(cand) => (
                        <button
                          type="button"
                          onClick={() => setEndOffsetSec(cand.offsetSec)}
                          class="px-2 py-0.5 rounded-md text-[10.5px] font-medium tabular-nums cursor-pointer"
                          style={{
                            background:
                              endOffsetSec() === cand.offsetSec
                                ? "var(--accent)"
                                : "var(--surface-control)",
                            color:
                              endOffsetSec() === cand.offsetSec
                                ? "#ffffff"
                                : "var(--label-primary)",
                          }}
                        >
                          {cand.label}
                        </button>
                      )}
                    </For>
                  </div>
                </div>
              </Show>
            </div>
          </Show>

          {/* Validation Error / DST Nonexistent Suggestion */}
          <Show when={errorMessage()}>
            {(msg) => (
              <div
                class="px-2.5 py-1.5 rounded-lg text-[11px] flex flex-wrap items-center justify-between gap-2"
                style={{
                  background: "var(--status-danger-soft)",
                  color: "var(--status-danger)",
                }}
              >
                <span>
                  {msg()}
                  <Show when={validation()?.suggestedStartTime}>
                    {" "}
                    {validation()!.suggestedStartTime}
                  </Show>
                  <Show when={validation()?.suggestedEndTime}>
                    {" "}
                    {validation()!.suggestedEndTime}
                  </Show>
                </span>
                <Show
                  when={validation()?.suggestedStartTime || validation()?.suggestedEndTime}
                >
                  <button
                    type="button"
                    onClick={() => {
                      const s = validation()?.suggestedStartTime;
                      const e = validation()?.suggestedEndTime;
                      if (s) setStartTime(s);
                      if (e) setEndTime(e);
                      setValidation(null);
                    }}
                    class="px-2 py-0.5 rounded font-medium cursor-pointer"
                    style={{ background: "rgba(217, 48, 37, 0.16)" }}
                  >
                    {t("time.useSuggested")}
                  </button>
                </Show>
              </div>
            )}
          </Show>

          {/* Footer Hint & Actions */}
          <div
            class="flex items-center justify-between gap-2 pt-2 border-t"
            style={{ "border-color": "var(--separator)" }}
          >
            <span
              class="text-[10px] leading-tight"
              style={{ color: "var(--label-tertiary)" }}
            >
              {includeTime() ? t("time.localTimeHint") : t("time.localDateHint")}
            </span>
            <div class="flex items-center gap-1.5 shrink-0">
              <button
                type="button"
                onClick={() => props.onOpenChange(false)}
                class="px-2.5 py-1 rounded-lg text-[11.5px] font-medium cursor-pointer transition-colors"
                style={{
                  background: "var(--surface-control)",
                  color: "var(--label-secondary)",
                }}
              >
                {t("time.cancel")}
              </button>
              <button
                type="button"
                disabled={applying() || !startDate() || !endDate()}
                onClick={() => void handleApply()}
                class="px-3 py-1 rounded-lg text-[11.5px] font-medium cursor-pointer transition-opacity disabled:opacity-50"
                style={{
                  background: "var(--accent)",
                  color: "#ffffff",
                }}
              >
                {t("time.apply")}
              </button>
            </div>
          </div>
          </div>
        </Portal>
      </Show>
    </div>
  );
}
