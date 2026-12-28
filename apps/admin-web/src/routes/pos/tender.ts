import type { PaymentMethod, PosTender } from "@businessos/api-client";
import { dec, inr, isDecimal, sum, type Numeric } from "@businessos/format";

export interface TenderEntry {
  method: PaymentMethod;
  /** As typed: for cash, what the customer handed over. */
  amount: string;
  reference: string;
}
export type Settlement = ReturnType<typeof settle>;
/** What a receipt shows about a settled bill. */
export type TenderResult = Pick<Settlement, "tenders" | "change">;

/**
 * Splits what was handed over into tenders that never exceed the bill. Only cash can give change; a UPI, card or
 * bank amount above what is due is a typing mistake. `credit` is what the customer may still owe: "0" for a walk-in,
 * null when no limit is enforced.
 */
export function settle(total: string, entries: readonly TenderEntry[], credit: Numeric | null) {
  const due = dec(total);
  const filled = entries.filter((e) => e.amount.trim() !== "");
  const none = { tenders: [] as PosTender[], change: dec(0), balance: due };
  if (filled.some((e) => !isDecimal(e.amount) || dec(e.amount).lt(0) || !dec(e.amount).round(2).eq(dec(e.amount))))
    return { ...none, problem: "Enter amounts as numbers, for example 250 or 99.50." };

  const other = sum(filled.filter((e) => e.method !== "cash").map((e) => e.amount));
  if (other.gt(due)) return { ...none, problem: "UPI, card and bank amounts cannot be more than the bill." };

  const received = sum(filled.filter((e) => e.method === "cash").map((e) => e.amount));
  const cash = received.gt(due.minus(other)) ? due.minus(other) : received;
  const balance = due.minus(other).minus(cash);

  const tenders: PosTender[] = [];
  if (cash.gt(0)) tenders.push({ method: "cash", amount: cash.toFixed(2), reference: null });
  for (const e of filled) {
    if (e.method !== "cash" && dec(e.amount).gt(0))
      tenders.push({ method: e.method, amount: dec(e.amount).toFixed(2), reference: e.reference.trim() || null });
  }
  let problem: string | null = null;
  if (balance.gt(0) && credit !== null && balance.gt(dec(credit)))
    problem = dec(credit).gt(0)
      ? `Only ${inr(credit)} of this customer's credit is left.`
      : "The bill is not fully paid.";
  return {
    tenders,
    change: received.minus(cash),
    /** Left on the customer's credit. */
    balance,
    problem,
  };
}

/** Round amounts a customer is likely to hand over. */
export function quickCash(due: Numeric): string[] {
  const d = dec(due);
  if (d.lte(0)) return [];
  const up = (step: number) => d.div(step).round(0, 3).times(step);
  const values = [d, up(10), up(50), up(100), up(500), up(2000)].map((v) => v.toFixed());
  return [...new Set(values)].slice(0, 5);
}
