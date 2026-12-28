import Big from "big.js";

/** Decimal strings come from the API or a validated form field. Blank and invalid input count as zero. */
export type Numeric = string | number | Big;

export const isDecimal = (v: string) => /^-?\d+(\.\d+)?$/.test(v.trim());

export function dec(v: Numeric | null | undefined): Big {
  if (v === null || v === undefined) return new Big(0);
  if (typeof v === "string" && !isDecimal(v)) return new Big(0);
  return new Big(v);
}

export const sum = (values: Iterable<Numeric>) => [...values].reduce<Big>((a, v) => a.plus(dec(v)), new Big(0));
export const isZero = (v: Numeric | null | undefined) => dec(v).eq(0);
export const isNegative = (v: Numeric | null | undefined) => dec(v).lt(0);

/** Lakh and crore grouping: 1234567 -> 12,34,567 */
export function groupIndian(digits: string) {
  if (digits.length <= 3) return digits;
  return `${digits.slice(0, -3).replace(/\B(?=(\d{2})+$)/g, ",")},${digits.slice(-3)}`;
}

function format(v: Big, places: number) {
  const [whole = "0", fraction] = v.abs().toFixed(places).split(".");
  const text = groupIndian(whole) + (fraction ? `.${fraction}` : "");
  return { text, negative: v.lt(0) && /[1-9]/.test(text) };
}

/** `₹12,34,567.50`; negatives use a true minus sign. */
export function inr(v: Numeric | null | undefined, { places = 2, symbol = true } = {}) {
  const { text, negative } = format(dec(v), places);
  return `${negative ? "\u2212" : ""}${symbol ? "₹" : ""}${text}`;
}

/** Short form for tiles and axes: ₹4.2 L, ₹1.35 Cr */
export function inrCompact(v: Numeric | null | undefined) {
  const n = dec(v);
  const abs = n.abs();
  const sign = n.lt(0) ? "\u2212" : "";
  const short = (d: number, unit: string) => `${sign}₹${format(abs.div(d), 2).text.replace(/\.?0+$/, "")} ${unit}`;
  // Above 99.995 lakh two decimals would round to "100 L".
  if (abs.gte(9_999_500)) return short(10_000_000, "Cr");
  if (abs.gte(99_999.5)) return short(100_000, "L");
  return inr(n, { places: 0 });
}

/** Quantities have up to three decimals; trailing zeros are dropped. */
export function qty(v: Numeric | null | undefined) {
  const n = dec(v);
  const [whole = "0", fraction] = n.abs().round(3).toFixed().split(".");
  return `${n.lt(0) ? "\u2212" : ""}${groupIndian(whole)}${fraction ? `.${fraction}` : ""}`;
}

export const percent = (v: Numeric | null | undefined) => `${dec(v).round(2).toFixed()}%`;

/** Change against an earlier value in percent, or null when there is no base to compare with. */
export function change(current: Numeric, previous: Numeric): Big | null {
  const base = dec(previous);
  return base.lte(0) ? null : dec(current).minus(base).div(base).times(100).round(1);
}

/** For input fields: "110.0000" becomes "110". Blank stays blank. */
export const plain = (v: string | null | undefined) => (v ? dec(v).toFixed() : "");
