import { createEffect, createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { locale, t, type I18nKey } from "../../i18n";
import { validateCustomRange } from "../../ipc/commands";
import type {
  CalendarPreset,
  CompareMode,
  LocalTimeValidation,
  RollingPreset,
} from "../../ipc/types";
import {
  applyCustomRange,
  compareCustomStart,
  compareMode,
  rangeIntent,
  rollingPreset,
  selectCalendarPreset,
  selectPreset,
  zoomRange,
} from "../../stores/filterStore";
import { formatLocalDateInput, formatLocalTimeInput } from "../../utils/format";
import { CalendarIcon, ChevronDownIcon } from "./Icons";

const ROLLING_PRESETS: { id: RollingPreset; labelKey: I18nKey }[] = [
  { id: "1m", labelKey: "time.1m" },
  { id: "5m", labelKey: "time.5m" },
  { id: "1h", labelKey: "time.1h" },
  { id: "24h", labelKey: "time.24h" },
  { id: "7d", labelKey: "time.7d" },
  { id: "30d", labelKey: "time.30d" },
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
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

type DraftKind = CalendarPreset | "custom" | "rolling";

function defaultDatesForCalendar(preset: CalendarPreset): {
  startDate: string;
  startTime: string;
  endDate: string;
  endTime: string;
} {
  const now = new Date();
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const addDays = (d: Date, n: number) => new Date(d.getFullYear(), d.getMonth(), d.getDate() + n);

  if (preset === "today") {
    return {
      startDate: formatLocalDateInput(today),
      startTime: "00:00",
      endDate: formatLocalDateInput(today),
      endTime: formatLocalTimeInput(now),
    };
  }
  if (preset === "yesterday") {
    const y = addDays(today, -1);
    return {
      startDate: formatLocalDateInput(y),
      startTime: "",
      endDate: formatLocalDateInput(y),
      endTime: "",
    };
  }
  if (preset === "this_week") {
    const day = (today.getDay() + 6) % 7; // Mon=0
    const mon = addDays(today, -day);
    return {
      startDate: formatLocalDateInput(mon),
      startTime: "00:00",
      endDate: formatLocalDateInput(today),
      endTime: formatLocalTimeInput(now),
    };
  }
  if (preset === "last_week") {
    const day = (today.getDay() + 6) % 7;
    const thisMon = addDays(today, -day);
    const lastMon = addDays(thisMon, -7);
    const lastSun = addDays(thisMon, -1);
    return {
      startDate: formatLocalDateInput(lastMon),
      startTime: "",
      endDate: formatLocalDateInput(lastSun),
      endTime: "",
    };
  }
  if (preset === "this_month") {
    const first = new Date(today.getFullYear(), today.getMonth(), 1);
    return {
      startDate: formatLocalDateInput(first),
      startTime: "00:00",
      endDate: formatLocalDateInput(today),
      endTime: formatLocalTimeInput(now),
    };
  }
  // last_month
  const firstLast = new Date(today.getFullYear(), today.getMonth() - 1, 1);
  const lastLast = new Date(today.getFullYear(), today.getMonth(), 0);
  return {
    startDate: formatLocalDateInput(firstLast),
    startTime: "",
    endDate: formatLocalDateInput(lastLast),
    endTime: "",
  };
}

function formatCustomButtonLabel(startDate: string, endDate: string): string {
  const short = (d: string) => {
    const parts = d.split("-");
    if (parts.length !== 3) return d;
    return `${Number(parts[1])}/${Number(parts[2])}`;
  };
  return startDate === endDate ? short(startDate) : `${short(startDate)}–${short(endDate)}`;
}

export function TimeRangePicker(props: TimeRangePickerProps) {
  let wrapperRef: HTMLDivElement | undefined;
  let triggerRef: HTMLButtonElement | undefined;

  const [draftKind, setDraftKind] = createSignal<DraftKind>("today");
  const [startDate, setStartDate] = createSignal("");
  const [startTime, setStartTime] = createSignal("");
  const [startOffsetSec, setStartOffsetSec] = createSignal<number | undefined>(undefined);
  const [endDate, setEndDate] = createSignal("");
  const [endTime, setEndTime] = createSignal("");
  const [endOffsetSec, setEndOffsetSec] = createSignal<number | undefined>(undefined);
  const [draftCompare, setDraftCompare] = createSignal<CompareMode>("off");
  const [cmpStartDate, setCmpStartDate] = createSignal("");
  const [cmpStartTime, setCmpStartTime] = createSignal("");
  const [validation, setValidation] = createSignal<LocalTimeValidation | null>(null);
  const [applying, setApplying] = createSignal(false);
  const [popoverLeft, setPopoverLeft] = createSignal<number | null>(null);
  const [popoverTop, setPopoverTop] = createSignal<number>(56);

  const isDateActive = createMemo(() => rangeIntent().kind !== "rolling");

  const dateButtonLabel = createMemo(() => {
    const r = rangeIntent();
    if (r.kind === "rolling") {
      if (props.compact) {
        const found = ROLLING_PRESETS.find((p) => p.id === r.preset);
        return found ? t(found.labelKey) : r.preset;
      }
      return t("time.dates");
    }
    if (r.kind === "calendar") {
      const found = CALENDAR_PRESETS.find((c) => c.id === r.preset);
      return found ? t(found.labelKey) : r.preset;
    }
    if (r.kind === "custom_local") {
      return formatCustomButtonLabel(r.start_date, r.end_date);
    }
    const ds = new Date(r.start_ts * 1000);
    const de = new Date(Math.max(r.start_ts, r.end_ts - 1) * 1000);
    return formatCustomButtonLabel(formatLocalDateInput(ds), formatLocalDateInput(de));
  });

  // Sync draft fields whenever popover opens
  createEffect(() => {
    if (!props.open) return;
    setValidation(null);
    setStartOffsetSec(undefined);
    setEndOffsetSec(undefined);

    const r = rangeIntent();
    setDraftCompare(compareMode());
    const cs = compareCustomStart();
    if (cs) {
      setCmpStartDate(cs.date);
      setCmpStartTime(cs.time ?? "");
    } else {
      const prevDay = new Date();
      prevDay.setDate(prevDay.getDate() - 7);
      setCmpStartDate(formatLocalDateInput(prevDay));
      setCmpStartTime("00:00");
    }

    if (r.kind === "calendar") {
      setDraftKind(r.preset);
      const d = defaultDatesForCalendar(r.preset);
      setStartDate(d.startDate);
      setStartTime(d.startTime);
      setEndDate(d.endDate);
      setEndTime(d.endTime);
    } else if (r.kind === "custom_local") {
      setDraftKind("custom");
      setStartDate(r.start_date);
      setStartTime(r.start_time ?? "");
      setStartOffsetSec(r.start_utc_offset_sec);
      setEndDate(r.end_date);
      setEndTime(r.end_time ?? "");
      setEndOffsetSec(r.end_utc_offset_sec);
    } else if (r.kind === "explicit") {
      setDraftKind("custom");
      const ds = new Date(r.start_ts * 1000);
      const de = new Date(r.end_ts * 1000);
      setStartDate(formatLocalDateInput(ds));
      setStartTime(formatLocalTimeInput(ds));
      setEndDate(formatLocalDateInput(de));
      setEndTime(formatLocalTimeInput(de));
    } else {
      setDraftKind("rolling");
      const d = defaultDatesForCalendar("today");
      setStartDate(d.startDate);
      setStartTime(d.startTime);
      setEndDate(d.endDate);
      setEndTime(d.endTime);
    }

    // Clamp popover strictly inside viewport bounds
    if (triggerRef) {
      const rect = triggerRef.getBoundingClientRect();
      const width = Math.min(364, window.innerWidth - 24);
      const preferredLeft = rect.right - width;
      const clampedLeft = Math.max(12, Math.min(preferredLeft, window.innerWidth - width - 12));
      setPopoverLeft(clampedLeft);
      setPopoverTop(Math.min(rect.bottom + 6, window.innerHeight - 360));
    }
  });

  onMount(() => {
    const onDocMouseDown = (e: MouseEvent) => {
      if (!props.open) return;
      if (wrapperRef && !wrapperRef.contains(e.target as Node)) {
        props.onOpenChange(false);
      }
    };
    window.addEventListener("mousedown", onDocMouseDown);
    onCleanup(() => window.removeEventListener("mousedown", onDocMouseDown));
  });

  const handleSelectCalendarDraft = (preset: CalendarPreset) => {
    setDraftKind(preset);
    const d = defaultDatesForCalendar(preset);
    setStartDate(d.startDate);
    setStartTime(d.startTime);
    setEndDate(d.endDate);
    setEndTime(d.endTime);
    setStartOffsetSec(undefined);
    setEndOffsetSec(undefined);
    setValidation(null);
    if (draftCompare() === "custom") {
      setDraftCompare("previous_period");
    }
  };

  const handleEditDateInput = (setter: (v: string) => void, value: string, isStart: boolean) => {
    setter(value);
    setDraftKind("custom");
    if (isStart) setStartOffsetSec(undefined);
    else setEndOffsetSec(undefined);
    setValidation(null);
  };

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
    const kind = draftKind();
    if (kind === "rolling") {
      // Only update compare mode for active rolling range (except 1m/5m)
      const cur = rangeIntent();
      if (cur.kind === "rolling" && cur.preset !== "1m" && cur.preset !== "5m") {
        applyCustomRange(cur, draftCompare() === "custom" ? "previous_period" : draftCompare());
      }
      props.onOpenChange(false);
      return;
    }

    if (kind !== "custom") {
      selectCalendarPreset(kind, draftCompare() === "custom" ? "previous_period" : draftCompare());
      props.onOpenChange(false);
      return;
    }

    // Validate custom local date/time via Rust (including DST ambiguous/nonexistent checks)
    setApplying(true);
    try {
      const res = await validateCustomRange({
        startDate: startDate(),
        startTime: startTime().trim() || undefined,
        startUtcOffsetSec: startOffsetSec(),
        endDate: endDate(),
        endTime: endTime().trim() || undefined,
        endUtcOffsetSec: endOffsetSec(),
      });
      setValidation(res);
      if (!res.ok) return;

      applyCustomRange(
        {
          kind: "custom_local",
          start_date: startDate(),
          start_time: startTime().trim() || undefined,
          start_utc_offset_sec: startOffsetSec(),
          end_date: endDate(),
          end_time: endTime().trim() || undefined,
          end_utc_offset_sec: endOffsetSec(),
        },
        draftCompare(),
        draftCompare() === "custom"
          ? { date: cmpStartDate(), time: cmpStartTime().trim() || undefined }
          : null
      );
      props.onOpenChange(false);
    } finally {
      setApplying(false);
    }
  };

  return (
    <div ref={wrapperRef} class="relative inline-flex items-center gap-1.5">
      {/* Default width: keep all 6 rolling presets one-click accessible */}
      <Show when={!props.compact}>
        <div class="macos-segmented">
          <For each={ROLLING_PRESETS}>
            {(item) => {
              const active = () => zoomRange() === null && rollingPreset() === item.id;
              return (
                <button
                  type="button"
                  data-active={active()}
                  onClick={() => {
                    selectPreset(item.id);
                    props.onOpenChange(false);
                  }}
                  class="macos-segmented-btn"
                >
                  {t(item.labelKey)}
                </button>
              );
            }}
          </For>
        </div>
      </Show>

      {/* Date / Unified Time Trigger Button */}
      <button
        ref={triggerRef}
        type="button"
        onClick={() => props.onOpenChange(!props.open)}
        class="inline-flex items-center gap-1.5 px-2.5 py-[4px] rounded-[8px] text-[11.5px] font-medium cursor-pointer transition-colors border whitespace-nowrap"
        style={{
          background:
            isDateActive() || props.open ? "var(--accent-soft)" : "var(--surface-control)",
          color: isDateActive() || props.open ? "var(--accent)" : "var(--label-primary)",
          "border-color":
            isDateActive() || props.open ? "var(--accent-border)" : "var(--separator)",
        }}
      >
        <CalendarIcon class="w-3.5 h-3.5 opacity-85" />
        <span class="tabular-nums">{dateButtonLabel()}</span>
        <ChevronDownIcon
          class={`w-3 h-3 opacity-75 transition-transform duration-150 ${
            props.open ? "rotate-180" : ""
          }`}
        />
      </button>

      {/* Date & Compare Popover (~360px, viewport-clamped) */}
      <Show when={props.open}>
        <div
          style={{
            position: "fixed",
            left: `${popoverLeft() ?? 16}px`,
            top: `${popoverTop()}px`,
            width: "min(364px, calc(100vw - 24px))",
            "z-index": 60,
          }}
          class="macos-context-menu !p-3.5 space-y-3 text-xs"
          onClick={(e) => e.stopPropagation()}
        >
          {/* Compact mode: fold 6 rolling presets neatly at top of the menu */}
          <Show when={props.compact}>
            <div class="space-y-1.5">
              <div
                class="text-[10.5px] font-medium"
                style={{ color: "var(--label-tertiary)" }}
              >
                {t("time.rolling")}
              </div>
              <div class="grid grid-cols-6 gap-1">
                <For each={ROLLING_PRESETS}>
                  {(item) => {
                    const active = () => zoomRange() === null && rollingPreset() === item.id;
                    return (
                      <button
                        type="button"
                        onClick={() => {
                          selectPreset(item.id);
                          props.onOpenChange(false);
                        }}
                        class="py-1 rounded-md text-[11px] font-medium cursor-pointer transition-colors"
                        style={{
                          background: active() ? "var(--accent)" : "var(--surface-control)",
                          color: active() ? "#fff" : "var(--label-primary)",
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

          {/* Natural Calendar Quick Grid + Custom */}
          <div class="grid grid-cols-4 gap-1.5">
            <For each={CALENDAR_PRESETS}>
              {(item) => {
                const active = () => draftKind() === item.id;
                return (
                  <button
                    type="button"
                    onClick={() => handleSelectCalendarDraft(item.id)}
                    class="py-1.5 px-2 rounded-lg text-[11.5px] font-medium cursor-pointer transition-colors text-center"
                    style={{
                      background: active() ? "var(--accent)" : "var(--surface-control)",
                      color: active() ? "#fff" : "var(--label-primary)",
                    }}
                  >
                    {t(item.labelKey)}
                  </button>
                );
              }}
            </For>
            <button
              type="button"
              onClick={() => setDraftKind("custom")}
              class="py-1.5 px-2 rounded-lg text-[11.5px] font-medium cursor-pointer transition-colors text-center col-span-2"
              style={{
                background:
                  draftKind() === "custom" ? "var(--accent)" : "var(--surface-control)",
                color: draftKind() === "custom" ? "#fff" : "var(--label-primary)",
              }}
            >
              {t("time.custom")}
            </button>
          </div>

          {/* Start / End Local Date & Time Pickers */}
          <div class="space-y-2 pt-0.5">
            <div class="grid grid-cols-[44px_1fr_92px] items-center gap-2">
              <label
                class="text-[11px] font-medium"
                style={{ color: "var(--label-secondary)" }}
              >
                {t("time.start")}
              </label>
              <input
                type="date"
                value={startDate()}
                onInput={(e) => handleEditDateInput(setStartDate, e.currentTarget.value, true)}
                class="macos-input px-2 py-1 text-[11.5px] tabular-nums"
              />
              <input
                type="time"
                value={startTime()}
                onInput={(e) => handleEditDateInput(setStartTime, e.currentTarget.value, true)}
                class="macos-input px-2 py-1 text-[11.5px] tabular-nums"
              />
            </div>

            {/* DST Ambiguous Start Offset Selector */}
            <Show when={(validation()?.startOffsetCandidates.length ?? 0) > 0}>
              <div class="pl-[52px] flex items-center gap-1.5">
                <For each={validation()?.startOffsetCandidates ?? []}>
                  {(cand) => (
                    <button
                      type="button"
                      onClick={() => {
                        setStartOffsetSec(cand.offsetSec);
                        setValidation(null);
                      }}
                      class="px-2 py-0.5 rounded-md text-[10.5px] font-medium cursor-pointer"
                      style={{
                        background:
                          startOffsetSec() === cand.offsetSec
                            ? "var(--accent)"
                            : "var(--status-warn-soft)",
                        color:
                          startOffsetSec() === cand.offsetSec ? "#fff" : "var(--status-warn)",
                      }}
                    >
                      {cand.label}
                    </button>
                  )}
                </For>
              </div>
            </Show>

            <div class="grid grid-cols-[44px_1fr_92px] items-center gap-2">
              <label
                class="text-[11px] font-medium"
                style={{ color: "var(--label-secondary)" }}
              >
                {t("time.end")}
              </label>
              <input
                type="date"
                value={endDate()}
                onInput={(e) => handleEditDateInput(setEndDate, e.currentTarget.value, false)}
                class="macos-input px-2 py-1 text-[11.5px] tabular-nums"
              />
              <input
                type="time"
                value={endTime()}
                onInput={(e) => handleEditDateInput(setEndTime, e.currentTarget.value, false)}
                class="macos-input px-2 py-1 text-[11.5px] tabular-nums"
              />
            </div>

            {/* DST Ambiguous End Offset Selector */}
            <Show when={(validation()?.endOffsetCandidates.length ?? 0) > 0}>
              <div class="pl-[52px] flex items-center gap-1.5">
                <For each={validation()?.endOffsetCandidates ?? []}>
                  {(cand) => (
                    <button
                      type="button"
                      onClick={() => {
                        setEndOffsetSec(cand.offsetSec);
                        setValidation(null);
                      }}
                      class="px-2 py-0.5 rounded-md text-[10.5px] font-medium cursor-pointer"
                      style={{
                        background:
                          endOffsetSec() === cand.offsetSec
                            ? "var(--accent)"
                            : "var(--status-warn-soft)",
                        color: endOffsetSec() === cand.offsetSec ? "#fff" : "var(--status-warn)",
                      }}
                    >
                      {cand.label}
                    </button>
                  )}
                </For>
              </div>
            </Show>

            {/* Compare Selector */}
            <div class="grid grid-cols-[44px_1fr] items-center gap-2 pt-0.5">
              <label
                class="text-[11px] font-medium"
                style={{ color: "var(--label-secondary)" }}
              >
                {t("time.compare")}
              </label>
              <select
                value={draftCompare()}
                onChange={(e) => setDraftCompare(e.currentTarget.value as CompareMode)}
                class="macos-input px-2 py-1 text-[11.5px]"
              >
                <option value="off">{t("time.compareOff")}</option>
                <option value="previous_period">
                  {draftKind() === "custom" ? t("time.comparePrev") : t("time.compareSamePeriod")}
                </option>
                <Show when={draftKind() === "custom"}>
                  <option value="custom">{t("time.compareCustom")}</option>
                </Show>
              </select>
            </div>

            {/* Custom Compare Start Input */}
            <Show when={draftKind() === "custom" && draftCompare() === "custom"}>
              <div class="grid grid-cols-[44px_1fr_92px] items-center gap-2">
                <label
                  class="text-[10.5px] font-medium truncate"
                  style={{ color: "var(--label-tertiary)" }}
                >
                  {t("time.compareStart")}
                </label>
                <input
                  type="date"
                  value={cmpStartDate()}
                  onInput={(e) => setCmpStartDate(e.currentTarget.value)}
                  class="macos-input px-2 py-1 text-[11.5px] tabular-nums"
                />
                <input
                  type="time"
                  value={cmpStartTime()}
                  onInput={(e) => setCmpStartTime(e.currentTarget.value)}
                  class="macos-input px-2 py-1 text-[11.5px] tabular-nums"
                />
              </div>
            </Show>
          </div>

          {/* Validation Error / DST Suggestion */}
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

          {/* Footnote & Actions */}
          <div class="flex items-center justify-between gap-2 pt-1 border-t" style={{ "border-color": "var(--separator)" }}>
            <span
              class="text-[10px] leading-tight"
              style={{ color: "var(--label-tertiary)" }}
            >
              {locale() === "zh" ? t("time.localExclusiveHint") : t("time.localExclusiveHint")}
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
                disabled={applying()}
                onClick={() => void handleApply()}
                class="px-3 py-1 rounded-lg text-[11.5px] font-medium cursor-pointer transition-opacity disabled:opacity-60"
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
      </Show>
    </div>
  );
}
