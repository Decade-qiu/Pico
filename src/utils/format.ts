const UNITS = ["B", "KB", "MB", "GB", "TB"];
const COMPACT_UNITS = ["B", "K", "M", "G", "T"];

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
  const rounded = Math.abs(val - Math.round(val)) < 0.05 ? Math.round(val).toString() : val.toFixed(1);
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
