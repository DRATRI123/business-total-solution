/** Pieces shared by the till, the order form and the correction of refused records. */
import type { OrderItemInput, PaymentMethod, Totals } from "@businessos/api-client";
import { dec, inr, isDecimal, isZero, qty } from "@businessos/format";
import { Badge, Button, Combobox, DataTable, DecimalInput, Field, IconButton, Input, Select, cn } from "@businessos/ui";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { Trash2 } from "lucide-react";
import { useState, type ReactNode, type Ref, type RefObject } from "react";
import { useCan } from "../lib/data";
import { METHODS, PARTY_STATUS, explain, options } from "../lib/labels";
import {
  native,
  type CatalogHit,
  type CustomerView,
  type LocalRecord,
  type PricedLine,
  type Settlement,
  type TenderEntry,
} from "../lib/native";

export const WALK_IN = "WALKIN";

export interface Line {
  item: Pick<CatalogHit, "variant_id" | "name" | "sku" | "sale_price">;
  quantity: string;
  discount: string;
  /** A price changed at the office end; kept as it is when a record is corrected. */
  price?: Pick<OrderItemInput, "unit_price" | "price_includes_tax">;
}

/** Scanning the same product again counts it up. */
export function addItem(lines: Line[], hit: CatalogHit): Line[] {
  const { variant_id, name, sku, sale_price } = hit;
  if (!lines.some((l) => l.item.variant_id === variant_id))
    return [...lines, { item: { variant_id, name, sku, sale_price }, quantity: "1", discount: "" }];
  return lines.map((l) =>
    l.item.variant_id === variant_id
      ? { ...l, quantity: isDecimal(l.quantity) ? dec(l.quantity).plus(1).toFixed() : "1" }
      : l,
  );
}

export function lineProblem(l: Line): { quantity?: string; discount?: string } {
  if (!isDecimal(l.quantity) || dec(l.quantity).lte(0)) return { quantity: "Enter a quantity" };
  if (!dec(l.quantity).round(3).eq(dec(l.quantity))) return { quantity: "At most 3 decimals" };
  if (l.discount.trim() && (!isDecimal(l.discount) || dec(l.discount).lt(0) || dec(l.discount).gt(100)))
    return { discount: "0 to 100" };
  return {};
}

/** null while something typed is not usable yet. */
export function toItems(lines: Line[]): OrderItemInput[] | null {
  if (!lines.length || lines.some((l) => Object.keys(lineProblem(l)).length)) return null;
  return lines.map((l) => ({
    variant_id: l.item.variant_id,
    quantity: l.quantity.trim(),
    discount_percent: l.discount.trim() || "0",
    ...l.price,
  }));
}

export function toLines(record: LocalRecord, items: OrderItemInput[]): Line[] {
  return items.map((i) => {
    const line = record.priced?.lines.find((l) => l.variant_id === i.variant_id);
    return {
      item: {
        variant_id: i.variant_id,
        name: line?.name ?? "Unknown product",
        sku: line?.sku ?? "",
        sale_price: line?.unit_price ?? "0",
      },
      quantity: dec(i.quantity).toFixed(),
      discount: isZero(i.discount_percent) ? "" : dec(i.discount_percent).toFixed(),
      price: i.unit_price == null ? undefined : { unit_price: i.unit_price, price_includes_tax: i.price_includes_tax },
    };
  });
}

export const Two = ({ top, sub }: { top: ReactNode; sub: ReactNode }) => (
  <>
    <span className="block break-words">{top}</span>
    <span className="block text-sm text-ink-3">{sub}</span>
  </>
);

export function LinesTable({
  lines,
  quoted,
  short,
  current,
  onChange,
  scanRef,
  empty,
}: {
  lines: Line[];
  quoted: Pick<PricedLine, "variant_id" | "unit_price" | "line_total" | "available">[] | undefined;
  short: string[];
  current: boolean;
  onChange: (lines: Line[]) => void;
  scanRef: RefObject<HTMLInputElement | null>;
  empty: ReactNode;
}) {
  const can = useCan();
  const patch = (i: number, p: Partial<Line>) => onChange(lines.map((l, j) => (j === i ? { ...l, ...p } : l)));
  const priced = (l: Line) => quoted?.find((q) => q.variant_id === l.item.variant_id);
  return (
    <DataTable
      label="Items"
      rows={lines}
      rowKey={(l) => l.item.variant_id}
      empty={empty}
      columns={[
        {
          id: "item",
          header: "Item",
          cell: (l) => (
            <Two
              top={l.item.name}
              sub={
                current && short.includes(l.item.variant_id) ? (
                  <span className="font-[560] text-haldi-ink">Only {qty(priced(l)?.available)} in stock</span>
                ) : (
                  l.item.sku
                )
              }
            />
          ),
        },
        {
          id: "qty",
          header: "Quantity",
          align: "right",
          className: "w-24 sm:w-28",
          cell: (l, i) => (
            <Field label={`Quantity of ${l.item.name}`} hideLabel error={lineProblem(l).quantity}>
              <DecimalInput
                value={l.quantity}
                onChange={(e) => patch(i, { quantity: e.target.value })}
                onFocus={(e) => e.target.select()}
                onKeyDown={(e) => {
                  if (e.key !== "Enter") return;
                  e.preventDefault();
                  scanRef.current?.focus();
                }}
              />
            </Field>
          ),
        },
        ...(can("orders.override_price")
          ? [
              {
                id: "discount",
                header: "Discount %",
                align: "right" as const,
                from: "sm" as const,
                className: "w-28",
                cell: (l: Line, i: number) => (
                  <Field label={`Discount on ${l.item.name}`} hideLabel error={lineProblem(l).discount}>
                    <DecimalInput
                      value={l.discount}
                      placeholder="0"
                      onChange={(e) => patch(i, { discount: e.target.value })}
                    />
                  </Field>
                ),
              },
            ]
          : []),
        {
          id: "price",
          header: "Price",
          align: "right",
          from: "sm",
          cell: (l) => inr(priced(l)?.unit_price ?? l.item.sale_price),
        },
        {
          id: "total",
          header: "Total",
          align: "right",
          cell: (l) => {
            const p = priced(l);
            return p && <span className={cn("font-[600]", !current && "opacity-50")}>{inr(p.line_total)}</span>;
          },
        },
        {
          id: "remove",
          header: <span className="sr-only">Remove</span>,
          className: "w-10",
          cell: (l, i) => (
            <IconButton
              label={`Remove ${l.item.name}`}
              icon={Trash2}
              onClick={() => onChange(lines.filter((_, j) => j !== i))}
            />
          ),
        },
      ]}
    />
  );
}

/** Takes what a barcode scanner types: the code, then Enter. Also finds by SKU and name. */
export function Scanner({
  inputRef,
  onAdd,
}: {
  inputRef: RefObject<HTMLInputElement | null>;
  onAdd: (h: CatalogHit) => void;
}) {
  const [text, setText] = useState("");
  const [message, setMessage] = useState<string | null>(null);
  const [matches, setMatches] = useState<CatalogHit[] | null>(null);
  const find = async (code: string) => {
    setMatches(null);
    setMessage(null);
    try {
      const found = await native.scan(code);
      if (found.length === 1) onAdd(found[0]!);
      else if (found.length) setMatches(found);
      else setMessage(`No product with the barcode, SKU or name “${code}”.`);
    } catch (e) {
      setMessage(explain(e));
    }
  };
  return (
    <div>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          const code = text.trim();
          if (!code) return;
          // Cleared at once, so that the next scan does not run into this one.
          setText("");
          void find(code);
        }}
      >
        <Field label="Scan or search">
          <Input
            ref={inputRef}
            autoFocus
            enterKeyHint="search"
            value={text}
            onChange={(e) => setText(e.target.value)}
            placeholder="Barcode, SKU or product name, then Enter"
            className="h-12 text-lg"
          />
        </Field>
      </form>
      <div aria-live="polite">
        {message && <p className="mt-1.5 font-[560] text-bad-ink">{message}</p>}
        {matches && <p className="mt-2 text-sm text-ink-2">Several products match. Choose one.</p>}
      </div>
      {matches && (
        <ul className="mt-1 divide-y divide-line overflow-hidden rounded-md border border-line bg-surface">
          {matches.map((m, i) => (
            <li key={m.variant_id}>
              <button
                type="button"
                autoFocus={i === 0}
                onClick={() => {
                  setMatches(null);
                  onAdd(m);
                  inputRef.current?.focus();
                }}
                onKeyDown={(e) => {
                  const li = e.currentTarget.parentElement!;
                  const next = { ArrowDown: li.nextElementSibling, ArrowUp: li.previousElementSibling }[e.key];
                  if (next !== undefined) {
                    e.preventDefault();
                    next?.querySelector("button")?.focus();
                  } else if (e.key === "Escape") {
                    setMatches(null);
                    inputRef.current?.focus();
                  }
                }}
                className="flex w-full items-baseline gap-3 px-3 py-2 text-left hover:bg-sunken focus-visible:bg-brand-soft focus-visible:-outline-offset-2 pointer-coarse:py-3"
              >
                <span className="min-w-0 flex-1">
                  {m.name} <span className="text-sm text-ink-3">{m.sku}</span>
                </span>
                <span className="text-sm text-ink-3">{qty(m.available)} in stock</span>
                <span className="num">{inr(m.sale_price)}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

export type Party = { id: string; name: string };

export function CustomerPicker({
  value,
  onPick,
  onClear,
  placeholder = "Choose a customer",
  triggerRef,
}: {
  value: Party | null;
  onPick: (c: CustomerView) => void;
  onClear?: () => void;
  placeholder?: string;
  triggerRef?: Ref<HTMLButtonElement>;
}) {
  const [query, setQuery] = useState("");
  const found = useQuery({
    queryKey: ["customers", query, 20],
    queryFn: () => native.searchCustomers(query, 20),
    placeholderData: keepPreviousData,
  });
  return (
    <Combobox
      selected={value?.name ?? null}
      onSelect={onPick}
      onClear={onClear}
      query={query}
      onQueryChange={setQuery}
      items={found.data?.filter((c) => c.code !== WALK_IN)}
      stale={found.isPlaceholderData}
      error={found.error && explain(found.error)}
      itemKey={(c) => c.id}
      renderItem={(c) => (
        <Two
          top={
            <>
              {c.name} {c.status !== "approved" && <Badge tone="wait">{PARTY_STATUS[c.status]}</Badge>}
            </>
          }
          sub={[c.code, c.phone].filter(Boolean).join(", ")}
        />
      )}
      placeholder={placeholder}
      searchLabel="Name, code or phone"
      triggerRef={triggerRef}
    />
  );
}

export function TotalsBlock({ totals, stale }: { totals: Totals; stale?: boolean }) {
  const rows: [string, string][] = [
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

/** A payment line as typed. */
export interface Entry {
  method: PaymentMethod;
  amount: string;
  reference: string;
}
export const blankEntry = (method: PaymentMethod = "cash"): Entry => ({ method, amount: "", reference: "" });

/** Text that is not a number becomes -1, which the settlement reports as a mistake. */
export const toTenders = (entries: Entry[]): TenderEntry[] =>
  entries.map((e) => {
    const amount = e.amount.trim();
    return {
      method: e.method,
      amount: !amount ? null : isDecimal(amount) ? amount : "-1",
      reference: e.reference.trim() || null,
    };
  });

export function Tenders({
  entries,
  onChange,
  settlement,
  firstRef,
}: {
  entries: Entry[];
  onChange: (entries: Entry[]) => void;
  settlement: Settlement | null;
  firstRef?: Ref<HTMLInputElement>;
}) {
  const patch = (i: number, p: Partial<Entry>) => onChange(entries.map((e, j) => (j === i ? { ...e, ...p } : e)));
  const last = entries.length - 1;
  const rupees = (v: string) => dec(v).toFixed(2).replace(/\.00$/, "");
  return (
    <fieldset className="flex flex-col gap-3">
      <legend className="mb-1.5 font-[620]">Payment</legend>
      {entries.map((e, i) => (
        <div
          key={i}
          className={cn(
            "grid items-start gap-2",
            entries.length > 1 ? "grid-cols-[8.5rem_minmax(0,1fr)_auto]" : "grid-cols-[8.5rem_minmax(0,1fr)]",
          )}
        >
          <Field label="Paid by" hideLabel>
            <Select
              value={e.method}
              options={options(METHODS)}
              onChange={(ev) => patch(i, { method: ev.target.value as PaymentMethod })}
            />
          </Field>
          <Field label={`${METHODS[e.method]} amount`} hideLabel>
            <DecimalInput
              ref={i === 0 ? firstRef : undefined}
              prefix="₹"
              value={e.amount}
              placeholder={i === last && settlement ? rupees(settlement.rest) : "0"}
              onChange={(ev) => patch(i, { amount: ev.target.value })}
              onFocus={(ev) => ev.target.select()}
            />
          </Field>
          {entries.length > 1 && (
            <IconButton
              label={`Remove ${METHODS[e.method]} payment`}
              icon={Trash2}
              onClick={() => onChange(entries.filter((_, j) => j !== i))}
            />
          )}
          {e.method !== "cash" && (
            <Field label={`${METHODS[e.method]} reference`} hideLabel className="col-span-2">
              <Input
                value={e.reference}
                maxLength={200}
                placeholder="Reference (optional)"
                onChange={(ev) => patch(i, { reference: ev.target.value })}
              />
            </Field>
          )}
        </div>
      ))}
      {settlement && (
        <div className="flex flex-wrap gap-1.5">
          {entries.length === 1 && entries[0]!.method === "cash"
            ? settlement.quick_cash.map((v, i) => (
                <Button key={v} size="sm" onClick={() => patch(0, { amount: rupees(v) })}>
                  {i === 0 ? "Exact" : inr(v, { places: 0 })}
                </Button>
              ))
            : !isZero(settlement.rest) && (
                <Button size="sm" onClick={() => patch(last, { amount: rupees(settlement.rest) })}>
                  {inr(settlement.rest)} by {METHODS[entries[last]!.method]}
                </Button>
              )}
          <Button
            size="sm"
            variant="ghost"
            onClick={() => onChange([...entries, blankEntry(entries.some((e) => e.method === "upi") ? "card" : "upi")])}
          >
            Split payment
          </Button>
        </div>
      )}
    </fieldset>
  );
}
