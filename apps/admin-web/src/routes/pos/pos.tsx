import { ApiError, type CatalogItem, type OrderInput, type PosSaleResult } from "@businessos/api-client";
import { dec, inr, isDecimal, isZero, qty } from "@businessos/format";
import {
  Button,
  ConfirmDialog,
  DataTable,
  DecimalInput,
  EmptyState,
  Field,
  IconButton,
  Input,
  Kbd,
  Notice,
  Panel,
  Select,
  cn,
} from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { Printer, Trash2 } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { api, errorMessage, refreshAll, sentence } from "../../lib/api";
import { METHODS, options } from "../../lib/labels";
import { AppPage, TextLink, Two } from "../../lib/list";
import { CustomerPicker, idOptions, useWarehouses } from "../../lib/pickers";
import { TotalsBlock, useQuote } from "../../lib/quote";
import { useCan, useMe } from "../../lib/session-store";
import { lineProblem, toItems, type Line } from "../order-form";
import { blankEntry, loadCart, newCart, saveCart, type Cart } from "./cart";
import { Receipt } from "./receipt";
import { quickCash, settle, type TenderEntry, type TenderResult } from "./tender";

const WAREHOUSE = "businessos.till.warehouse";

export function PosPage() {
  const { user } = useMe();
  const [done, setDone] = useState<{ result: PosSaleResult; payment: TenderResult } | null>(null);
  const [cart, setCart] = useState(() => loadCart(user.id));
  useEffect(() => saveCart(user.id, cart), [user.id, cart]);
  return (
    <AppPage title="Counter sale">
      {done ? (
        <Finished {...done} onNext={() => setDone(null)} />
      ) : (
        <Counter
          cart={cart}
          setCart={setCart}
          onSold={(result, payment) => {
            setCart(newCart());
            setDone({ result, payment });
            refreshAll();
          }}
        />
      )}
    </AppPage>
  );
}

function Finished({ result, payment, onNext }: { result: PosSaleResult; payment: TenderResult; onNext: () => void }) {
  const { invoice } = result;
  return (
    <div className="grid items-start gap-8 lg:grid-cols-[minmax(0,1fr)_auto] print:block">
      <div className="print:hidden" role="status">
        <p className="text-ink-2">
          Bill <TextLink to={`/invoices/${invoice.id}`}>{invoice.invoice_no}</TextLink> for{" "}
          {inr(invoice.totals.grand_total)} is saved.
        </p>
        <p className="mt-6 text-lg text-ink-2">{payment.change.gt(0) ? "Give change" : "No change to give"}</p>
        <p className="figure-type text-4xl">{inr(payment.change)}</p>
        {!isZero(invoice.amount_due) && (
          <Notice tone="wait" className="mt-4 max-w-md">
            {inr(invoice.amount_due)} is on {invoice.buyer.name}'s account, due with this invoice.
          </Notice>
        )}
        {result.warnings.length > 0 && (
          <Notice tone="wait" className="mt-4 max-w-md">
            {result.warnings.map((w) => (
              <p key={w}>{sentence(w)}</p>
            ))}
          </Notice>
        )}
        <div className="mt-6 flex flex-wrap gap-2">
          <Button autoFocus variant="primary" size="lg" onClick={onNext}>
            Next customer
          </Button>
          <Button size="lg" icon={Printer} onClick={() => window.print()}>
            Print receipt
          </Button>
        </div>
      </div>
      <Receipt invoice={invoice} payment={payment} />
    </div>
  );
}

function Counter({
  cart,
  setCart,
  onSold,
}: {
  cart: Cart;
  setCart: React.Dispatch<React.SetStateAction<Cart>>;
  onSold: (result: PosSaleResult, payment: TenderResult) => void;
}) {
  const can = useCan();
  const warehouses = useWarehouses();
  const [warehouse, setWarehouse] = useState(() => localStorage.getItem(WAREHOUSE) ?? "");
  const [error, setError] = useState<{ message: string[]; stale?: boolean } | null>(null);
  const [pending, setPending] = useState(false);
  const [clearing, setClearing] = useState(false);
  const [tried, setTried] = useState(false);
  const scanRef = useRef<HTMLInputElement>(null);
  const customerRef = useRef<HTMLButtonElement>(null);
  const payRef = useRef<HTMLInputElement>(null);
  const { lines, entries, customer } = cart;

  // Pricing needs the walk-in customer's id; only the sale itself has that default.
  const walkIn = useQuery({
    queryKey: ["walk-in"],
    queryFn: async ({ signal }) =>
      (await api.customers.list({ q: "WALKIN", per_page: 20 }, signal)).items.find((c) => c.code === "WALKIN") ?? null,
    staleTime: Infinity,
  });
  const customerId = customer?.id ?? walkIn.data?.id;
  // A warehouse remembered on this till may have been closed since.
  const place = warehouses.data?.some((w) => w.id === warehouse && w.is_active) ? warehouse : "";

  const problems = lines.map(lineProblem);
  const valid = lines.length > 0 && problems.every((p) => Object.keys(p).length === 0);
  const input = useMemo<OrderInput | null>(
    () =>
      valid && customerId
        ? {
            channel: "pos",
            customer_id: customerId,
            warehouse_id: place || null,
            external_ref: null,
            notes: null,
            items: toItems(lines),
          }
        : null,
    [valid, customerId, place, lines],
  );
  const { quote, current, error: quoteError, retry } = useQuote(input);
  const total = quote?.totals.grand_total;
  const credit = customer ? (quote ? (quote.credit_available ?? null) : "0") : "0";
  const settled = total !== undefined && lines.length > 0 ? settle(total, entries, credit) : null;
  const short = current ? (quote?.lines.filter((l) => dec(l.quantity).gt(dec(l.available))) ?? []) : [];

  const change = (next: Partial<Cart>) => {
    setError(null);
    setCart((c) => ({ ...c, ...next }));
  };
  const patchLine = (i: number, p: Partial<Line>) =>
    change({ lines: lines.map((l, j) => (j === i ? { ...l, ...p } : l)) });
  const patchEntry = (i: number, p: Partial<TenderEntry>) =>
    change({ entries: entries.map((e, j) => (j === i ? { ...e, ...p } : e)) });
  const add = (item: CatalogItem) => {
    setError(null);
    setCart((c) => {
      const i = c.lines.findIndex((l) => l.item.variant_id === item.variant_id);
      const existing = c.lines[i];
      const { variant_id, name, sku, unit, sale_price } = item;
      if (!existing)
        return {
          ...c,
          lines: [
            ...c.lines,
            {
              item: { variant_id, name, sku, unit, sale_price },
              quantity: "1",
              price: null,
              includesTax: item.sale_price_includes_tax,
              discount: "",
            },
          ],
        };
      const quantity = isDecimal(existing.quantity) ? dec(existing.quantity).plus(1).toFixed() : "1";
      return { ...c, lines: c.lines.map((l, j) => (j === i ? { ...l, quantity } : l)) };
    });
  };

  const sell = async () => {
    setTried(true);
    if (!input || !current || !settled || settled.problem || pending) return;
    setPending(true);
    setError(null);
    try {
      const result = await api.pos.sell({
        id: cart.id,
        customer_id: customer?.id ?? null,
        warehouse_id: input.warehouse_id,
        items: input.items,
        tenders: settled.tenders,
        offline: null,
      });
      onSold(result, settled);
    } catch (e) {
      const stale = e instanceof ApiError && e.code === "IDEMPOTENCY_MISMATCH";
      setError({
        stale,
        message: stale
          ? [
              "This bill was already saved with its earlier contents, although the answer did not arrive. Open the bill, or start a new one.",
            ]
          : e instanceof ApiError && Object.keys(e.fields).length
            ? Object.entries(e.fields).map(([f, p]) => {
                const line = lines[Number(/^items\[(\d+)\]/.exec(f)?.[1])];
                return sentence(
                  `${line ? `${line.item.name}: ${f.split(".").at(-1)!.replace(/_/g, " ")}` : f.replace(/_/g, " ")} ${p}`,
                );
              })
            : e instanceof ApiError && e.isAmbiguous
              ? ["No answer from the server. Press the button again: the same bill is never saved twice."]
              : [errorMessage(e)],
      });
    } finally {
      setPending(false);
    }
  };

  const keys = useRef<(e: KeyboardEvent) => void>(undefined);
  useEffect(() => {
    keys.current = (e) => {
      if (document.querySelector("[role=dialog],[role=alertdialog]")) return;
      const run = {
        F2: () => scanRef.current?.focus(),
        F4: () => customerRef.current?.click(),
        F8: () => payRef.current?.focus(),
        F9: () => void sell(),
      }[e.key];
      if (!run) return;
      e.preventDefault();
      run();
    };
  });
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => keys.current?.(e);
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <div className="grid items-start gap-5 lg:grid-cols-[minmax(0,1fr)_22rem]">
      <div className="flex min-w-0 flex-col gap-4">
        <Scanner inputRef={scanRef} onAdd={add} />
        <DataTable
          label="Items on this bill"
          rows={lines}
          rowKey={(l) => l.item.variant_id}
          empty={
            <EmptyState title="Ready for the next customer">
              Scan a barcode, or type a product name and press Enter.
            </EmptyState>
          }
          columns={[
            {
              id: "item",
              header: "Item",
              cell: (l) => {
                const isShort = short.find((x) => x.variant_id === l.item.variant_id);
                return (
                  <Two
                    top={l.item.name}
                    sub={
                      isShort ? (
                        <span className="font-[560] text-haldi-ink">Only {qty(isShort.available)} in stock</span>
                      ) : (
                        l.item.sku
                      )
                    }
                  />
                );
              },
            },
            {
              id: "qty",
              header: "Quantity",
              align: "right",
              className: "w-24 sm:w-28",
              cell: (l, i) => (
                <Field label={`Quantity of ${l.item.name}`} hideLabel error={problems[i]?.quantity}>
                  <DecimalInput
                    value={l.quantity}
                    onChange={(e) => patchLine(i, { quantity: e.target.value })}
                    onFocus={(e) => e.target.select()}
                    onKeyDown={(e) => e.key === "Enter" && scanRef.current?.focus()}
                  />
                </Field>
              ),
            },
            ...(can("orders.override_price")
              ? [
                  {
                    id: "disc",
                    header: "Discount %",
                    align: "right" as const,
                    from: "sm" as const,
                    className: "w-28",
                    cell: (l: Line, i: number) => (
                      <Field label={`Discount on ${l.item.name}`} hideLabel error={problems[i]?.discount}>
                        <DecimalInput
                          value={l.discount}
                          placeholder="0"
                          onChange={(e) => patchLine(i, { discount: e.target.value })}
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
              cell: (l) => {
                const q = quote?.lines.find((x) => x.variant_id === l.item.variant_id);
                return inr(q?.unit_price ?? l.item.sale_price);
              },
            },
            {
              id: "total",
              header: "Total",
              align: "right",
              cell: (l) => {
                const q = quote?.lines.find((x) => x.variant_id === l.item.variant_id);
                return q && <span className={cn("font-[600]", !current && "opacity-50")}>{inr(q.line_total)}</span>;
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
                  onClick={() => change({ lines: lines.filter((_, j) => j !== i) })}
                />
              ),
            },
          ]}
        />
        <p className="hidden flex-wrap gap-x-5 gap-y-1 text-sm text-ink-3 pointer-fine:flex">
          <span>
            <Kbd>F2</Kbd> Scan
          </span>
          <span>
            <Kbd>F4</Kbd> Customer
          </span>
          <span>
            <Kbd>F8</Kbd> Payment
          </span>
          <span>
            <Kbd>F9</Kbd> Complete sale
          </span>
        </p>
      </div>

      <form
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          void sell();
        }}
        className="lg:sticky lg:top-5"
      >
        <Panel>
          <div className="flex flex-col gap-4">
            <Field label="Customer">
              <CustomerPicker
                label={customer?.name ?? null}
                placeholder="Walk-in customer"
                triggerRef={customerRef}
                onPick={(c) => change({ customer: c.code === "WALKIN" ? null : { id: c.id, name: c.name } })}
                onClear={() => change({ customer: null })}
              />
            </Field>
            {warehouses.data && warehouses.data.filter((w) => w.is_active).length > 1 && (
              <Field label="Sell from">
                <Select
                  value={place}
                  onChange={(e) => {
                    localStorage.setItem(WAREHOUSE, e.target.value);
                    setWarehouse(e.target.value);
                  }}
                  placeholder={`${warehouses.data.find((w) => w.is_default)?.name ?? "Default warehouse"} (default)`}
                  options={idOptions(warehouses.data.filter((w) => w.is_active && !w.is_default))}
                />
              </Field>
            )}
            {(quoteError ?? walkIn.error) ? (
              <Notice
                tone="bad"
                title="This bill cannot be priced"
                action={
                  <Button size="sm" onClick={() => (quoteError ? retry() : void walkIn.refetch())}>
                    Try again
                  </Button>
                }
              >
                {errorMessage(quoteError ?? walkIn.error)}
              </Notice>
            ) : quote && lines.length > 0 ? (
              <TotalsBlock totals={quote.totals} stale={!current} />
            ) : (
              <div className="flex items-baseline justify-between border-t border-line-strong pt-2">
                <span className="font-[620]">Total</span>
                <span className="figure-type text-xl text-ink-3">{inr("0")}</span>
              </div>
            )}

            <fieldset className="flex flex-col gap-3">
              <legend className="mb-1.5 font-[620]">Payment</legend>
              {entries.map((e, i) => (
                <div key={i} className="grid grid-cols-[8.5rem_minmax(0,1fr)_auto] items-start gap-2">
                  <Field label="Paid by" hideLabel>
                    <Select
                      value={e.method}
                      options={options(METHODS)}
                      onChange={(ev) => patchEntry(i, { method: ev.target.value as TenderEntry["method"] })}
                    />
                  </Field>
                  <Field label={`${METHODS[e.method]} amount`} hideLabel>
                    <DecimalInput
                      ref={i === 0 ? payRef : undefined}
                      prefix="₹"
                      value={e.amount}
                      placeholder={i === 0 && total ? dec(total).toFixed(2) : "0"}
                      onChange={(ev) => patchEntry(i, { amount: ev.target.value })}
                      onFocus={(ev) => ev.target.select()}
                    />
                  </Field>
                  {entries.length > 1 ? (
                    <IconButton
                      label={`Remove ${METHODS[e.method]} payment`}
                      icon={Trash2}
                      onClick={() => change({ entries: entries.filter((_, j) => j !== i) })}
                    />
                  ) : (
                    <span />
                  )}
                  {e.method !== "cash" && (
                    <Field label={`${METHODS[e.method]} reference`} hideLabel className="col-span-2">
                      <Input
                        value={e.reference}
                        maxLength={200}
                        placeholder="Reference (optional)"
                        onChange={(ev) => patchEntry(i, { reference: ev.target.value })}
                      />
                    </Field>
                  )}
                </div>
              ))}
              {current && settled && total && (
                <div className="flex flex-wrap gap-1.5">
                  {entries.length === 1 && entries[0]!.method === "cash" ? (
                    quickCash(total).map((v, i) => (
                      <Button key={v} size="sm" onClick={() => patchEntry(0, { amount: v })}>
                        {i === 0 ? "Exact" : inr(v, { places: 0 })}
                      </Button>
                    ))
                  ) : (
                    <FillRest entries={entries} total={total} onFill={(i, amount) => patchEntry(i, { amount })} />
                  )}
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() =>
                      change({
                        entries: [...entries, blankEntry(entries.some((e) => e.method === "upi") ? "card" : "upi")],
                      })
                    }
                  >
                    Split payment
                  </Button>
                </div>
              )}
            </fieldset>

            <div aria-live="polite" className="flex flex-col gap-3">
              {settled && settled.change.gt(0) && (
                <p className="flex items-baseline justify-between">
                  <span className="font-[620]">Change</span>
                  <span className="figure-type text-xl">{inr(settled.change)}</span>
                </p>
              )}
              {settled?.problem && (tried || entries.some((e) => e.amount)) && (
                <Notice tone="wait">{settled.problem}</Notice>
              )}
              {error && (
                <Notice
                  tone="bad"
                  action={
                    error.stale && (
                      <span className="flex flex-wrap gap-2">
                        <Button size="sm" onClick={() => change({ id: crypto.randomUUID() })}>
                          Start a new bill with these items
                        </Button>
                        <TextLink to={`/invoices/${cart.id}`}>Open the saved bill</TextLink>
                      </span>
                    )
                  }
                >
                  {error.message.map((m) => (
                    <p key={m}>{m}</p>
                  ))}
                </Notice>
              )}
            </div>
            <Button type="submit" variant="primary" size="lg" pending={pending} disabled={!current || !input}>
              {settled && settled.balance.gt(0) && !settled.problem
                ? `Complete, ${inr(settled.balance)} on credit`
                : "Complete sale"}
            </Button>
            {lines.length > 0 && (
              <Button variant="ghost" onClick={() => setClearing(true)} disabled={pending}>
                Clear bill
              </Button>
            )}
          </div>
        </Panel>
      </form>
      <ConfirmDialog
        open={clearing}
        onOpenChange={setClearing}
        title="Clear this bill?"
        description="All items and payments on it are removed. Nothing has been sold yet."
        confirmLabel="Clear bill"
        cancelLabel="Keep bill"
        danger
        onConfirm={() => {
          setCart(newCart());
          setTried(false);
          setError(null);
        }}
      />
    </div>
  );
}

/** Puts what is still missing into the last payment line. */
function FillRest({
  entries,
  total,
  onFill,
}: {
  entries: TenderEntry[];
  total: string;
  onFill: (i: number, amount: string) => void;
}) {
  const last = entries.length - 1;
  const others = entries.slice(0, last).reduce((s, e) => (isDecimal(e.amount) ? s.plus(dec(e.amount)) : s), dec(0));
  const rest = dec(total).minus(others);
  if (rest.lte(0)) return null;
  return (
    <Button size="sm" onClick={() => onFill(last, rest.toFixed(2))}>
      {inr(rest)} by {METHODS[entries[last]!.method]}
    </Button>
  );
}

function Scanner({
  inputRef,
  onAdd,
}: {
  inputRef: React.RefObject<HTMLInputElement | null>;
  onAdd: (item: CatalogItem) => void;
}) {
  const [text, setText] = useState("");
  const [message, setMessage] = useState<string | null>(null);
  const [matches, setMatches] = useState<CatalogItem[] | null>(null);
  const [busy, setBusy] = useState(0);

  const pick = (item: CatalogItem) => {
    setMatches(null);
    setMessage(null);
    onAdd(item);
    inputRef.current?.focus();
  };
  const find = async (code: string) => {
    setMatches(null);
    setMessage(null);
    setBusy((n) => n + 1);
    try {
      const exact = await api.catalog({ barcode: code, per_page: 2 });
      if (exact.items.length === 1) return onAdd(exact.items[0]!);
      const found = exact.items.length > 1 ? exact : await api.catalog({ q: code, per_page: 8 });
      const bySku = found.items.filter((i) => i.sku.toLowerCase() === code.toLowerCase());
      const only = found.items.length === 1 ? found.items[0] : bySku.length === 1 ? bySku[0] : undefined;
      if (only) onAdd(only);
      else if (found.items.length === 0) setMessage(`No product with the barcode, SKU or name “${code}”.`);
      else setMatches(found.items);
    } catch (e) {
      setMessage(errorMessage(e));
      setText((t) => t || code);
    } finally {
      setBusy((n) => n - 1);
    }
  };
  return (
    <div>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          const code = text.trim();
          if (!code) return;
          // Cleared at once, so that the next scan does not wait for this answer.
          setText("");
          void find(code);
        }}
      >
        <Field label="Scan or search">
          <Input
            ref={inputRef}
            data-page-search
            autoFocus
            autoComplete="off"
            enterKeyHint="search"
            value={text}
            onChange={(e) => setText(e.target.value)}
            placeholder="Barcode, SKU or product name, then Enter"
            className="h-12 text-lg"
          />
        </Field>
      </form>
      <div aria-live="polite">
        {busy > 0 && <p className="mt-1.5 text-sm text-ink-3">Looking up</p>}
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
                onClick={() => pick(m)}
                onKeyDown={(e) => {
                  const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
                  if (step) {
                    e.preventDefault();
                    const li = e.currentTarget.parentElement!;
                    (step > 0 ? li.nextElementSibling : li.previousElementSibling)?.querySelector("button")?.focus();
                  } else if (e.key === "Escape") {
                    setMatches(null);
                    inputRef.current?.focus();
                  }
                }}
                className="flex w-full items-baseline gap-3 px-3 py-2 text-left hover:bg-sunken focus-visible:bg-brand-soft focus-visible:-outline-offset-2"
              >
                <span className="min-w-0 flex-1">
                  {m.name} <span className="text-sm text-ink-3">{m.sku}</span>
                </span>
                <span className="num">{inr(m.sale_price)}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
