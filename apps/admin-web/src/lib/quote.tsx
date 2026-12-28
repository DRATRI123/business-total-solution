import type { OrderInput, Totals } from "@businessos/api-client";
import { inr, isZero } from "@businessos/format";
import { cn } from "@businessos/ui";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { api } from "./api";
import { useDebounced } from "./hooks";

/**
 * Prices a basket on the server. `quote` is what the server last said; `current` is true only when it belongs to
 * exactly this basket, so totals that are about to change are never treated as final.
 */
export function useQuote(input: OrderInput | null) {
  const body = input ? JSON.stringify(input) : null;
  const settled = useDebounced(body, 200);
  const result = useQuery({
    queryKey: ["quote", settled],
    enabled: settled !== null,
    queryFn: ({ signal }) => api.orders.quote(JSON.parse(settled!) as OrderInput, signal),
    placeholderData: keepPreviousData,
    staleTime: 10_000,
  });
  const active = body !== null && settled !== null;
  return {
    quote: active ? result.data : undefined,
    current: active && body === settled && result.isSuccess && !result.isPlaceholderData,
    error: active && body === settled ? result.error : null,
    retry: () => void result.refetch(),
  };
}

export function TotalsBlock({ totals, stale }: { totals: Totals; stale?: boolean }) {
  const rows: [string, string][] = [
    ["Subtotal", totals.subtotal],
    ["Discount", totals.discount_total],
    ["Taxable value", totals.taxable_total],
    ["CGST", totals.cgst_total],
    ["SGST", totals.sgst_total],
    ["IGST", totals.igst_total],
    ["Round off", totals.round_off],
  ];
  return (
    <dl className={cn("space-y-1 transition-opacity", stale && "opacity-50")} aria-busy={stale || undefined}>
      {rows
        .filter(([label, v]) => label === "Taxable value" || !isZero(v))
        .map(([label, v]) => (
          <div key={label} className="flex justify-between gap-6 text-ink-2">
            <dt>{label}</dt>
            <dd className="num">{inr(label === "Discount" ? `-${v}` : v)}</dd>
          </div>
        ))}
      <div className="flex items-baseline justify-between gap-6 border-t border-line-strong pt-2">
        <dt className="font-[620]">Total</dt>
        <dd className="figure-type ledger-total text-xl">{inr(totals.grand_total)}</dd>
      </div>
    </dl>
  );
}
