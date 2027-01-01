import type { LogBatch, LogEntry, LogLevel } from "../ipc/types";

// Control replies and the one outstanding read may overlap. Keep the newer
// revision, trim evictions even if the visible row count did not change.
export function mergeLogBatch(current: LogBatch | undefined, next: LogBatch): LogBatch | undefined {
  if (!current) return next.snapshot ? next : undefined;
  if (current.cursor.view !== next.cursor.view || next.cursor.revision <= current.cursor.revision) return current;
  if (next.snapshot) return next;
  const retained = current.entries.filter((row) => row.seq >= next.first);
  const added = next.entries.filter((row) => row.seq > current.cursor.seq);
  const entries = retained.concat(added);
  if (entries.length !== next.cursor.seq - next.first + 1 ||
      entries.some((row, index) => row.seq !== next.first + index)) return undefined;
  return { ...next, entries };
}

export function filterLogs(rows: LogEntry[], level: LogLevel | "all", search: string) {
  const needle = search.toLowerCase().trim();
  if (level === "all" && !needle) return rows;
  return rows.filter((row) =>
    (level === "all" || row.level === level) &&
    (!needle || [row.kind, row.level, row.payload, row.reason].some((part) => part?.toLowerCase().includes(needle)))
  );
}

export function formatLogTime(time: number) {
  return `${new Date(time).toTimeString().slice(0, 8)}.${String(time % 1000).padStart(3, "0")}`;
}

export function formatLogMessage(row: LogEntry, typeOnlyLabel: string) {
  return row.payload ?? `[${row.kind}] ${row.reason ?? typeOnlyLabel}`;
}

export function formatLogsForCopy(
  rows: readonly LogEntry[],
  levelLabel: (level: LogLevel) => string,
  typeOnlyLabel: string,
) {
  return rows
    .map((row) => `${formatLogTime(row.time)}\t${levelLabel(row.level)}\t${formatLogMessage(row, typeOnlyLabel)}`)
    .join("\n");
}
