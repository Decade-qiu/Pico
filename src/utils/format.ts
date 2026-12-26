import type { Locale } from "../i18n";

const UNITS = ["B", "KB", "MB", "GB", "TB"];
const COMPACT_UNITS = ["B", "K", "M", "G", "T"];
const MINUS = "\u2212"; // Proper typographic minus sign (−)

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  let val = bytes;
  let idx = 0;
  while (val >= 1024 && idx < UNITS.length - 1) {
    val /= 1024;
    idx++;
  }
  const precision = idx === 0 ? 0 : val >= 100 ? 1 : val >= 10 ? 1 : 2;
  return `${val.toFixed(precision)} ${UNITS[idx]}`;
}

export function formatSignedBytes(deltaBytes: number): string {
  if (!Number.isFinite(deltaBytes) || deltaBytes === 0) return "0 B";
  const abs = Math.abs(deltaBytes);
  return deltaBytes > 0 ? `+${formatBytes(abs)}` : `${MINUS}${formatBytes(abs)}`;
}

export function formatSignedCompactBytes(deltaBytes: number): string {
  if (!Number.isFinite(deltaBytes) || deltaBytes === 0) return "0B";
  const abs = Math.abs(deltaBytes);
  return deltaBytes > 0 ? `+${formatCompactBytes(abs)}` : `${MINUS}${formatCompactBytes(abs)}`;
}

export function formatSignedPct(pct: number): string {
  if (!Number.isFinite(pct)) return "—";
  if (Math.abs(pct) < 0.05) return "0.0%";
  const abs = Math.abs(pct);
  const text = abs >= 100 ? abs.toFixed(0) : abs.toFixed(1);
  return pct > 0 ? `+${text}%` : `${MINUS}${text}%`;
}

export function formatSignedPp(pp: number, locale: Locale): string {
  if (!Number.isFinite(pp)) return "—";
  const unit = locale === "zh" ? " 个百分点" : " pp";
  if (Math.abs(pp) < 0.05) return `0.0${unit}`;
  const abs = Math.abs(pp).toFixed(1);
  return pp > 0 ? `+${abs}${unit}` : `${MINUS}${abs}${unit}`;
}

export function formatSignedCount(delta: number): string {
  if (!Number.isFinite(delta) || delta === 0) return "0";
  const abs = Math.abs(Math.round(delta)).toLocaleString();
  return delta > 0 ? `+${abs}` : `${MINUS}${abs}`;
}

export function formatCompactBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0B";
  let val = bytes;
  let idx = 0;
  while (val >= 1024 && idx < COMPACT_UNITS.length - 1) {
    val /= 1024;
    idx++;
  }
  const precision = idx === 0 ? 0 : val >= 100 ? 0 : val >= 10 ? 1 : 1;
  return `${val.toFixed(precision)}${COMPACT_UNITS[idx]}`;
}

export function formatRate(bytesPerSec: number): string {
  return `${formatBytes(bytesPerSec)}/s`;
}

export function formatAxisBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  let val = bytes;
  let idx = 0;
  while (val >= 1024 && idx < UNITS.length - 1) {
    val /= 1024;
    idx++;
  }
  const rounded =
    Math.abs(val - Math.round(val)) < 0.05 ? Math.round(val).toString() : val.toFixed(1);
  return `${rounded} ${UNITS[idx]}`;
}

export function formatDuration(seconds: number): string {
  if (seconds < 60) return `${Math.max(0, Math.floor(seconds))}s`;
  const mins = Math.floor(seconds / 60);
  const secs = Math.floor(seconds % 60);
  if (mins < 60) return `${mins}m ${secs}s`;
  const hrs = Math.floor(mins / 60);
  return `${hrs}h ${mins % 60}m`;
}

export function formatCoverageDuration(seconds: number, locale: Locale): string {
  const s = Math.max(0, Math.round(seconds));
  if (s < 60) return locale === "zh" ? `${s} 秒` : `${s}s`;
  const totalMins = Math.round(s / 60);
  if (totalMins < 60) {
    return locale === "zh" ? `${totalMins} 分钟` : `${totalMins}m`;
  }
  const totalHours = Math.floor(totalMins / 60);
  const remMins = totalMins % 60;
  if (totalHours < 48) {
    if (remMins === 0) return locale === "zh" ? `${totalHours} 时` : `${totalHours}h`;
    return locale === "zh" ? `${totalHours} 时 ${remMins} 分` : `${totalHours}h ${remMins}m`;
  }
  const days = Math.floor(totalHours / 24);
  const remHours = totalHours % 24;
  if (remHours === 0) return locale === "zh" ? `${days} 天` : `${days}d`;
  return locale === "zh" ? `${days} 天 ${remHours} 时` : `${days}d ${remHours}h`;
}

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

export function formatLocalDateInput(d: Date): string {
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`;
}

export function formatLocalTimeInput(d: Date): string {
  return `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

export function formatShortDateTime(ts: number, locale: Locale, includeSeconds = false): string {
  const d = new Date(ts * 1000);
  const time = includeSeconds
    ? `${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`
    : `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
  if (locale === "zh") {
    return `${d.getMonth() + 1}月${d.getDate()}日 ${time}`;
  }
  const months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
  return `${months[d.getMonth()]} ${d.getDate()} ${time}`;
}

export function formatRangeDisplay(
  startTs: number,
  endTs: number,
  locale: Locale,
  includeSeconds = false
): string {
  const ds = new Date(startTs * 1000);
  const de = new Date(endTs * 1000);
  const sameDay =
    ds.getFullYear() === de.getFullYear() &&
    ds.getMonth() === de.getMonth() &&
    ds.getDate() === de.getDate();

  const fmtTime = (d: Date) =>
    includeSeconds
      ? `${pad2(d.getHours())}:${pad2(d.getMinutes())}:${pad2(d.getSeconds())}`
      : `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;

  if (sameDay) {
    const dayStr =
      locale === "zh"
        ? `${ds.getMonth() + 1}月${ds.getDate()}日`
        : `${["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][ds.getMonth()]} ${ds.getDate()}`;
    return `${dayStr} ${fmtTime(ds)}–${fmtTime(de)}`;
  }

  // Exact midnight-to-midnight calendar span
  const bothMidnight =
    ds.getHours() === 0 &&
    ds.getMinutes() === 0 &&
    de.getHours() === 0 &&
    de.getMinutes() === 0;
  if (bothMidnight && endTs > startTs) {
    const endInclusive = new Date((endTs - 1) * 1000);
    const sameInclusiveDay =
      ds.getFullYear() === endInclusive.getFullYear() &&
      ds.getMonth() === endInclusive.getMonth() &&
      ds.getDate() === endInclusive.getDate();
    if (sameInclusiveDay) {
      return locale === "zh"
        ? `${ds.getMonth() + 1}月${ds.getDate()}日 全天`
        : `${["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][ds.getMonth()]} ${ds.getDate()} (Full day)`;
    }
    if (locale === "zh") {
      return `${ds.getMonth() + 1}月${ds.getDate()}日 – ${endInclusive.getMonth() + 1}月${endInclusive.getDate()}日`;
    }
    const months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    return `${months[ds.getMonth()]} ${ds.getDate()} – ${months[endInclusive.getMonth()]} ${endInclusive.getDate()}`;
  }

  return `${formatShortDateTime(startTs, locale, includeSeconds)} – ${formatShortDateTime(
    endTs,
    locale,
    includeSeconds
  )}`;
}
