/** Calendar dates travel as YYYY-MM-DD strings; timestamps are shown in the organization's timezone. */
const DAY = 86_400_000;
const utc = (d: string) => Date.parse(`${d}T00:00:00Z`);
const iso = (t: number) => new Date(t).toISOString().slice(0, 10);

const cache = new Map<string, Intl.DateTimeFormat>();
function formatter(tz: string, options: Intl.DateTimeFormatOptions) {
  const key = tz + JSON.stringify(options);
  let f = cache.get(key);
  if (!f) cache.set(key, (f = new Intl.DateTimeFormat("en-IN", { timeZone: tz, ...options })));
  return f;
}
const DATE: Intl.DateTimeFormatOptions = { day: "numeric", month: "short", year: "numeric" };

export const formatDate = (d: string | null | undefined) => (d ? formatter("UTC", DATE).format(utc(d)) : "");
export const formatDayMonth = (d: string) => formatter("UTC", { day: "numeric", month: "short" }).format(utc(d));
/** Expiry as printed on Indian pharma packs: 03/2027 */
export const formatExpiry = (d: string | null | undefined) => (d ? `${d.slice(5, 7)}/${d.slice(0, 4)}` : "");
export const formatDateTime = (t: string | null | undefined, tz: string) =>
  t ? formatter(tz, { ...DATE, hour: "numeric", minute: "2-digit" }).format(new Date(t)) : "";
export const formatTimestampDate = (t: string | null | undefined, tz: string) =>
  t ? formatter(tz, DATE).format(new Date(t)) : "";

export function today(tz: string, now = new Date()) {
  return new Intl.DateTimeFormat("en-CA", { timeZone: tz, year: "numeric", month: "2-digit", day: "2-digit" }).format(
    now,
  );
}
export const addDays = (d: string, n: number) => iso(utc(d) + n * DAY);
export const daysBetween = (from: string, to: string) => Math.round((utc(to) - utc(from)) / DAY);

function monthStart(d: string, offset = 0) {
  const [y = 0, m = 1] = d.split("-").map(Number);
  return iso(Date.UTC(y, m - 1 + offset, 1));
}
/** 1 April of the Indian financial year that contains `d`. */
export function fiscalYearStart(d: string) {
  const [y = 0, m = 1] = d.split("-").map(Number);
  return `${m >= 4 ? y : y - 1}-04-01`;
}

export interface Range {
  from: string;
  to: string;
}
export const RANGE_PRESETS = [
  ["7d", "Last 7 days"],
  ["30d", "Last 30 days"],
  ["month", "This month"],
  ["last-month", "Last month"],
  ["fy", "This financial year"],
  ["last-fy", "Last financial year"],
] as const;
export type RangePreset = (typeof RANGE_PRESETS)[number][0];

export function presetRange(preset: RangePreset, t: string): Range {
  switch (preset) {
    case "7d":
      return { from: addDays(t, -6), to: t };
    case "30d":
      return { from: addDays(t, -29), to: t };
    case "month":
      return { from: monthStart(t), to: t };
    case "last-month":
      return { from: monthStart(t, -1), to: addDays(monthStart(t), -1) };
    case "fy":
      return { from: fiscalYearStart(t), to: t };
    case "last-fy": {
      const end = addDays(fiscalYearStart(t), -1);
      return { from: fiscalYearStart(end), to: end };
    }
  }
}

/** `2026-12-28T18:30` typed as local time in `tz` -> UTC timestamp. */
export function zonedToUtc(local: string, tz: string) {
  const wall = Date.parse(`${local}Z`);
  const offsetAt = (t: number) => {
    const parts = new Intl.DateTimeFormat("sv-SE", {
      timeZone: tz,
      dateStyle: "short",
      timeStyle: "medium",
    }).format(t);
    return Date.parse(`${parts.replace(" ", "T")}Z`) - t;
  };
  const first = wall - offsetAt(wall);
  return new Date(wall - offsetAt(first)).toISOString();
}
/** Value for `<input type="datetime-local">` showing `t` in `tz`. */
export const utcToZoned = (t: Date, tz: string) =>
  new Intl.DateTimeFormat("sv-SE", { timeZone: tz, dateStyle: "short", timeStyle: "short" })
    .format(t)
    .replace(" ", "T");
