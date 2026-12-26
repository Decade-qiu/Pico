import type { CalendarPreset } from "../ipc/types";

export type EstimatedDataTier = "minute" | "hour" | "day";

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

function formatLocalDate(d: Date): string {
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`;
}

function formatLocalTime(d: Date): string {
  return `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

function parseLocalDate(dateStr: string): [number, number, number] | null {
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(dateStr.trim());
  if (!m) return null;
  const y = Number(m[1]);
  const mo = Number(m[2]);
  const d = Number(m[3]);
  if (mo < 1 || mo > 12 || d < 1 || d > 31) return null;
  const dt = new Date(y, mo - 1, d);
  if (dt.getFullYear() !== y || dt.getMonth() !== mo - 1 || dt.getDate() !== d) {
    return null;
  }
  return [y, mo, d];
}

function parseLocalTime(timeStr?: string): [number, number] | null {
  if (!timeStr) return null;
  const trimmed = timeStr.trim();
  if (!trimmed) return null;
  const m = /^(\d{2}):(\d{2})(?::\d{2})?$/.exec(trimmed);
  if (!m) return null;
  const h = Number(m[1]);
  const min = Number(m[2]);
  if (h > 23 || min > 59) return null;
  return [h, min];
}

/**
 * Mirrors backend `select_data_tier` in `src-tauri/src/db/time_range.rs`
 * so the custom range picker displays accurate granularity expectations.
 */
export function estimateCustomDataTier(
  startDate: string,
  startTime: string | undefined,
  endDate: string,
  endTime: string | undefined,
  retentionMinuteDays: number,
  retentionHourDays: number,
  nowMs = Date.now()
): EstimatedDataTier | null {
  const sd = parseLocalDate(startDate);
  const ed = parseLocalDate(endDate);
  if (!sd || !ed) return null;

  const st = parseLocalTime(startTime);
  const et = parseLocalTime(endTime);

  const startDt = st
    ? new Date(sd[0], sd[1] - 1, sd[2], st[0], st[1], 0)
    : new Date(sd[0], sd[1] - 1, sd[2], 0, 0, 0);
  const endDt = et
    ? new Date(ed[0], ed[1] - 1, ed[2], et[0], et[1], 0)
    : new Date(ed[0], ed[1] - 1, ed[2] + 1, 0, 0, 0);

  const nowTs = Math.floor(nowMs / 1000);
  const startTs = Math.floor(startDt.getTime() / 1000);
  const rawEndTs = Math.floor(endDt.getTime() / 1000);
  const endTs = Math.min(rawEndTs, nowTs);
  if (startTs >= nowTs || endTs <= startTs) return null;

  const spanSec = Math.max(60, endTs - startTs);
  const minDays = Math.max(1, retentionMinuteDays);
  const hrDays = Math.max(7, retentionHourDays);
  const minCutoff = nowTs - minDays * 86400;
  const hrCutoff = nowTs - hrDays * 86400;

  if (spanSec <= Math.min(minDays, 7) * 86400 && startTs + 300 >= minCutoff) {
    return "minute";
  }
  if (spanSec <= Math.min(hrDays, 90) * 86400 && startTs + 300 >= hrCutoff) {
    return "hour";
  }
  return "day";
}

export function formatCustomButtonLabel(
  startDate: string,
  endDate: string,
  startTime?: string,
  endTime?: string,
  nowYear = new Date().getFullYear()
): string {
  const sd = parseLocalDate(startDate);
  const ed = parseLocalDate(endDate);
  if (!sd || !ed) return `${startDate}–${endDate}`;

  const showYear = sd[0] !== nowYear || ed[0] !== nowYear;
  const fmt = (parts: [number, number, number]) =>
    showYear
      ? `${String(parts[0]).slice(-2)}/${parts[1]}/${parts[2]}`
      : `${parts[1]}/${parts[2]}`;

  const sTime = startTime?.trim();
  const eTime = endTime?.trim();

  if (startDate === endDate) {
    if (sTime && eTime) {
      return `${fmt(sd)} ${sTime}–${eTime}`;
    }
    return fmt(sd);
  }
  return `${fmt(sd)}–${fmt(ed)}`;
}

export function defaultDatesForCalendar(
  preset: CalendarPreset,
  now = new Date()
): {
  startDate: string;
  startTime: string;
  endDate: string;
  endTime: string;
} {
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate());
  const addDays = (d: Date, n: number) =>
    new Date(d.getFullYear(), d.getMonth(), d.getDate() + n);

  if (preset === "today") {
    return {
      startDate: formatLocalDate(today),
      startTime: "00:00",
      endDate: formatLocalDate(today),
      endTime: formatLocalTime(now),
    };
  }
  if (preset === "yesterday") {
    const y = addDays(today, -1);
    return {
      startDate: formatLocalDate(y),
      startTime: "",
      endDate: formatLocalDate(y),
      endTime: "",
    };
  }
  if (preset === "this_week") {
    const day = (today.getDay() + 6) % 7;
    const mon = addDays(today, -day);
    return {
      startDate: formatLocalDate(mon),
      startTime: "00:00",
      endDate: formatLocalDate(today),
      endTime: formatLocalTime(now),
    };
  }
  if (preset === "last_week") {
    const day = (today.getDay() + 6) % 7;
    const thisMon = addDays(today, -day);
    const lastMon = addDays(thisMon, -7);
    const lastSun = addDays(thisMon, -1);
    return {
      startDate: formatLocalDate(lastMon),
      startTime: "",
      endDate: formatLocalDate(lastSun),
      endTime: "",
    };
  }
  if (preset === "this_month") {
    const first = new Date(today.getFullYear(), today.getMonth(), 1);
    return {
      startDate: formatLocalDate(first),
      startTime: "00:00",
      endDate: formatLocalDate(today),
      endTime: formatLocalTime(now),
    };
  }
  const firstLast = new Date(today.getFullYear(), today.getMonth() - 1, 1);
  const lastLast = new Date(today.getFullYear(), today.getMonth(), 0);
  return {
    startDate: formatLocalDate(firstLast),
    startTime: "",
    endDate: formatLocalDate(lastLast),
    endTime: "",
  };
}
