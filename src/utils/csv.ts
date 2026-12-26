// Names can come from external subscriptions. Force formula-like text to be
// treated as literal before applying normal CSV quoting.
export function csvCell(value: string): string {
  const s = /^(?:[\t\r\n]|\s*[=+@-])/.test(value) ? "'" + value : value;
  if (/[",\n\r]/.test(s)) return '"' + s.replace(/"/g, '""') + '"';
  return s;
}
