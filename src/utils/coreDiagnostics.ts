const diagnosticCodes = ["port_conflict", "mixed_ready", "ipc", "warning", "error", "fatal"] as const;
type DiagnosticCode = typeof diagnosticCodes[number];

// Never display unknown messages, even if a future core sends free-form text.
export function startupDiagnostics(records: readonly string[]) {
  return records.slice(0, 12).flatMap((entry) => {
    const match = /^(\d{1,11}) ([a-z_]+)$/.exec(entry);
    const code = diagnosticCodes.find((value) => value === match?.[2]);
    if (!match || !code) return [];
    return [{ date: new Date(Number(match[1]) * 1000), code }];
  });
}

export function diagnosticColor(code: DiagnosticCode) {
  if (code === "warning") return "var(--status-warn)";
  if (code === "ipc" || code === "mixed_ready") return "var(--status-ok)";
  return "var(--status-danger)";
}
