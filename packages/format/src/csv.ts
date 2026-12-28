export interface CsvColumn<T> {
  header: string;
  value: (row: T) => string | number | null | undefined;
  /** Decimal or integer from the API: written as is, so spreadsheets can sum it. */
  numeric?: boolean;
}

/**
 * Text that a spreadsheet would run as a formula is prefixed with an apostrophe (OWASP CSV injection).
 * A numeric column keeps its minus sign, but only when the value really is a number.
 */
function cell(value: string | number | null | undefined, numeric: boolean) {
  let text = value === null || value === undefined ? "" : String(value);
  const isNumber = numeric && /^-?\d+(\.\d+)?$/.test(text);
  if (!isNumber && /^[\s\u0000-\u001f]*[=+\-@\uFF0B\uFF0D\uFF1D\uFF20]|^[\t\r\n]/.test(text)) text = `'${text}`;
  return /[",\r\n;]/.test(text) ? `"${text.replaceAll('"', '""')}"` : text;
}

export function toCsv<T>(rows: readonly T[], columns: readonly CsvColumn<T>[]) {
  const lines = [columns.map((c) => cell(c.header, false))];
  for (const row of rows) lines.push(columns.map((c) => cell(c.value(row), c.numeric ?? false)));
  return lines.map((l) => l.join(",")).join("\r\n") + "\r\n";
}

export function downloadCsv<T>(filename: string, rows: readonly T[], columns: readonly CsvColumn<T>[]) {
  // The byte order mark makes Excel read UTF-8.
  const url = URL.createObjectURL(new Blob(["\ufeff", toCsv(rows, columns)], { type: "text/csv;charset=utf-8" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}
