import { ApiError, type CatalogItem, type Channel, type Customer, type OrderInput } from "@businessos/api-client";
import { dec, inr, isDecimal, isNegative, qty, stateLabel } from "@businessos/format";
import {
  Button,
  DataTable,
  DecimalInput,
  EmptyState,
  Field,
  IconButton,
  Input,
  Notice,
  PageSkeleton,
  Panel,
  Select,
  Textarea,
  toast,
} from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { Trash2 } from "lucide-react";
import { useMemo, useState } from "react";
import { useBlocker, useNavigate, useSearchParams } from "react-router";
import { ConfirmDialog } from "@businessos/ui";
import { api, errorMessage, refreshAll, sentence } from "../lib/api";
import { useIntent } from "../lib/hooks";
import { CHANNELS, PARTY_STATUS, PRICE_SOURCES, options } from "../lib/labels";
import { AppPage, BackLink, Two } from "../lib/list";
import { CustomerPicker, VariantPicker, idOptions, useWarehouses } from "../lib/pickers";
import { TotalsBlock, useQuote } from "../lib/quote";
import { useCan } from "../lib/session-store";

export interface Line {
  item: Pick<CatalogItem, "variant_id" | "name" | "sku" | "unit" | "sale_price">;
  quantity: string;
  /** Own price instead of the price list; needs orders.override_price. */
  price: string | null;
  includesTax: boolean;
  discount: string;
}

const CHANNEL_FOR: Record<Customer["customer_type"], Channel> = {
  consumer: "direct",
  retailer: "retail",
  wholesaler: "wholesale",
  distributor: "distributor",
  dealer: "dealer",
  doctor: "direct",
  institution: "direct",
};

const places = (v: string) => v.split(".")[1]?.replace(/0+$/, "").length ?? 0;
export function lineProblem(l: Line): Partial<Record<"quantity" | "price" | "discount", string>> {
  const out: ReturnType<typeof lineProblem> = {};
  if (!isDecimal(l.quantity) || dec(l.quantity).lte(0)) out.quantity = "Enter a quantity";
  else if (places(l.quantity) > 3) out.quantity = "At most 3 decimals";
  if (l.price !== null && (!isDecimal(l.price) || dec(l.price).lt(0))) out.price = "Enter a price";
  else if (l.price !== null && places(l.price) > 4) out.price = "At most 4 decimals";
  if (l.discount && (!isDecimal(l.discount) || dec(l.discount).lt(0) || dec(l.discount).gt(100)))
    out.discount = "0 to 100";
  return out;
}

export const toItems = (lines: Line[]): OrderInput["items"] =>
  lines.map((l) => ({
    variant_id: l.item.variant_id,
    quantity: l.quantity.trim(),
    discount_percent: l.discount.trim() || "0",
    ...(l.price === null ? {} : { unit_price: l.price.trim(), price_includes_tax: l.includesTax }),
  }));

export function OrderCreatePage() {
  const [params] = useSearchParams();
  const customerId = params.get("customer_id");
  const customer = useQuery({
    queryKey: ["customer", customerId],
    enabled: !!customerId,
    queryFn: ({ signal }) => api.customers.get(customerId!, signal),
  });
  if (customerId && customer.isPending) return <PageSkeleton />;
  return <OrderForm initialCustomer={customer.data} />;
}

function OrderForm({ initialCustomer }: { initialCustomer?: Customer }) {
  const can = useCan();
  const navigate = useNavigate();
  const intent = useIntent();
  const warehouses = useWarehouses();
  const [customer, setCustomer] = useState<Customer | null>(initialCustomer ?? null);
  const [channel, setChannel] = useState<Channel>(
    initialCustomer ? CHANNEL_FOR[initialCustomer.customer_type] : "direct",
  );
  const [warehouse, setWarehouse] = useState("");
  const [externalRef, setExternalRef] = useState("");
  const [notes, setNotes] = useState("");
  const [lines, setLines] = useState<Line[]>([]);
  const [tried, setTried] = useState(false);
  const [pending, setPending] = useState(false);
  const [problem, setProblem] = useState<string[] | null>(null);
  const [saved, setSaved] = useState<string | null>(null);

  const problems = lines.map(lineProblem);
  const valid = lines.length > 0 && problems.every((p) => Object.keys(p).length === 0);
  const online = channel === "marketplace" || channel === "ecommerce";
  const input = useMemo<OrderInput | null>(
    () =>
      customer && valid
        ? {
            channel,
            customer_id: customer.id,
            warehouse_id: warehouse || null,
            external_ref: online ? externalRef.trim() || null : null,
            notes: notes.trim() || null,
            items: toItems(lines),
          }
        : null,
    [customer, valid, channel, warehouse, online, externalRef, notes, lines],
  );
  // Notes and references do not change the price.
  const priced = useMemo(() => input && { ...input, notes: null, external_ref: null }, [input]);
  const { quote, current, error: quoteError, retry } = useQuote(priced);

  const dirty = lines.length > 0 && !saved;
  const blocker = useBlocker(({ nextLocation }) => dirty && !pending && nextLocation.pathname !== "/orders/new");

  const patch = (i: number, change: Partial<Line>) =>
    setLines((ls) => ls.map((l, j) => (j === i ? { ...l, ...change } : l)));
  const add = (item: CatalogItem) =>
    setLines((ls) => {
      const i = ls.findIndex((l) => l.item.variant_id === item.variant_id);
      const existing = ls[i];
      if (!existing)
        return [...ls, { item, quantity: "1", price: null, includesTax: item.sale_price_includes_tax, discount: "" }];
      const quantity = isDecimal(existing.quantity) ? dec(existing.quantity).plus(1).toFixed() : "1";
      return ls.map((l, j) => (j === i ? { ...l, quantity } : l));
    });

  const total = quote?.totals.grand_total;
  const creditLeft = quote?.credit_available;
  const overCredit = current && creditLeft != null && total !== undefined && dec(total).gt(dec(creditLeft));
  const short = current ? (quote?.lines.filter((l) => dec(l.quantity).gt(dec(l.available))) ?? []) : [];

  const submit = async () => {
    setTried(true);
    if (!input || pending) return;
    setPending(true);
    setProblem(null);
    try {
      const order = await api.orders.create({ ...input, id: intent.current() });
      intent.renew();
      setSaved(order.id);
      toast.success(`Order ${order.order_no} created`);
      refreshAll();
      void navigate(can("orders.read") ? `/orders/${order.id}` : "/", { replace: true });
    } catch (e) {
      setProblem(
        e instanceof ApiError && Object.keys(e.fields).length
          ? Object.entries(e.fields).map(([f, p]) => {
              const at = /^items[.[](\d+)\]?\.(\w+)/.exec(f);
              const line = at && lines[Number(at[1])];
              return sentence(
                line ? `${line.item.name}: ${at[2]!.replace(/_/g, " ")} ${p}` : `${f.replace(/_/g, " ")} ${p}`,
              );
            })
          : [errorMessage(e)],
      );
    } finally {
      setPending(false);
    }
  };

  return (
    <AppPage title="New order" back={<BackLink to="/orders">Orders</BackLink>}>
      <form
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
        className="grid items-start gap-5 xl:grid-cols-[minmax(0,1fr)_21rem]"
      >
        <div className="flex min-w-0 flex-col gap-5">
          <Panel>
            <div className="grid gap-4 sm:grid-cols-2">
              <Field
                label="Customer"
                required
                error={tried && !customer ? "Choose a customer" : undefined}
                className="sm:col-span-2"
              >
                <CustomerPicker
                  label={customer?.name ?? null}
                  onPick={(c) => {
                    setCustomer(c);
                    setChannel(CHANNEL_FOR[c.customer_type]);
                  }}
                />
              </Field>
              <Field label="Sales channel" hint="Decides the price list when the customer has none.">
                <Select
                  value={channel}
                  onChange={(e) => setChannel(e.target.value as Channel)}
                  options={options(CHANNELS).filter(([c]) => c !== "pos")}
                />
              </Field>
              {warehouses.data && warehouses.data.length > 1 && (
                <Field label="Ship from">
                  <Select
                    value={warehouse}
                    onChange={(e) => setWarehouse(e.target.value)}
                    placeholder={`${warehouses.data.find((w) => w.is_default)?.name ?? "Default warehouse"} (default)`}
                    options={idOptions(warehouses.data.filter((w) => w.is_active && !w.is_default))}
                  />
                </Field>
              )}
              {online && (
                <Field label="Marketplace or shop order number">
                  <Input value={externalRef} onChange={(e) => setExternalRef(e.target.value)} />
                </Field>
              )}
            </div>
            {customer && customer.status !== "approved" && (
              <Notice tone="wait" className="mt-4">
                {customer.name} is {PARTY_STATUS[customer.status].toLowerCase()}. You can take the order, but it cannot
                be approved until the customer is.
              </Notice>
            )}
          </Panel>

          <div>
            <div className="mb-3">
              <VariantPicker label={null} placeholder="Add a product by name, SKU or barcode" onPick={add} />
            </div>
            <DataTable
              label="Order items"
              rows={lines}
              rowKey={(l) => l.item.variant_id}
              empty={
                <EmptyState title="No items yet">
                  {customer ? "Add the products the customer wants." : "Choose the customer, then add products."}
                </EmptyState>
              }
              columns={[
                {
                  id: "item",
                  header: "Item",
                  cell: (l, i) => {
                    const q = quote?.lines.find((x) => x.variant_id === l.item.variant_id);
                    const isShort = short.some((x) => x.variant_id === l.item.variant_id);
                    return (
                      <>
                        <Two top={l.item.name} sub={l.item.sku} />
                        {q && (
                          <span className={isShort ? "text-sm font-[560] text-haldi-ink" : "text-sm text-ink-3"}>
                            {isShort
                              ? `Only ${qty(q.available)} available`
                              : `${qty(q.available)} ${l.item.unit} available`}
                          </span>
                        )}
                        {can("orders.override_price") && (
                          <div className="mt-2 flex flex-wrap items-end gap-2">
                            {l.price === null ? (
                              <Button
                                size="sm"
                                variant="link"
                                onClick={() =>
                                  patch(i, {
                                    price: q?.unit_price ?? l.item.sale_price,
                                    includesTax: q?.price_includes_tax ?? l.includesTax,
                                  })
                                }
                              >
                                Change price
                              </Button>
                            ) : (
                              <>
                                <Field
                                  label={`Own price, ${l.includesTax ? "with GST" : "plus GST"}`}
                                  error={problems[i]?.price}
                                  className="w-36"
                                >
                                  <DecimalInput
                                    prefix="₹"
                                    value={l.price}
                                    onChange={(e) => patch(i, { price: e.target.value })}
                                  />
                                </Field>
                                <Button
                                  size="sm"
                                  variant="link"
                                  className="mb-1.5"
                                  onClick={() => patch(i, { price: null })}
                                >
                                  Use list price
                                </Button>
                              </>
                            )}
                          </div>
                        )}
                      </>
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
                        onChange={(e) => patch(i, { quantity: e.target.value })}
                        onFocus={(e) => e.target.select()}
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
                  from: "md",
                  cell: (l) => {
                    const q = quote?.lines.find((x) => x.variant_id === l.item.variant_id);
                    return (
                      q && (
                        <Two
                          top={inr(q.unit_price)}
                          sub={l.price === null ? PRICE_SOURCES[q.price_source] : "Own price"}
                        />
                      )
                    );
                  },
                },
                {
                  id: "total",
                  header: "Total",
                  align: "right",
                  cell: (l) => {
                    const q = quote?.lines.find((x) => x.variant_id === l.item.variant_id);
                    return q ? <span className={current ? "" : "opacity-50"}>{inr(q.line_total)}</span> : null;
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
                      onClick={() => setLines((ls) => ls.filter((_, j) => j !== i))}
                    />
                  ),
                },
              ]}
            />
          </div>
          <Field label="Notes">
            <Textarea value={notes} onChange={(e) => setNotes(e.target.value)} maxLength={1000} />
          </Field>
        </div>

        <Panel title="Summary" className="xl:sticky xl:top-5">
          <div className="flex flex-col gap-4" aria-live="polite">
            {quoteError ? (
              <Notice
                tone="bad"
                title="This order cannot be priced"
                action={
                  <Button size="sm" onClick={retry}>
                    Try again
                  </Button>
                }
              >
                {errorMessage(quoteError)}
              </Notice>
            ) : quote ? (
              <>
                <TotalsBlock totals={quote.totals} stale={!current} />
                <p className="text-sm text-ink-2">Place of supply: {stateLabel(quote.place_of_supply)}</p>
                <p className="text-sm text-ink-2">
                  {creditLeft == null
                    ? "This customer has no credit limit."
                    : isNegative(creditLeft)
                      ? `The customer is ${inr(dec(creditLeft).abs())} over their credit limit.`
                      : `Credit available: ${inr(creditLeft)}`}
                </p>
              </>
            ) : (
              <p className="text-ink-2">
                {!customer
                  ? "Choose a customer to see prices."
                  : lines.length === 0
                    ? "Add products to see the total."
                    : valid
                      ? "Calculating"
                      : "Correct the marked items to see the total."}
              </p>
            )}
            {overCredit && (
              <Notice tone="wait">
                The total is above the available credit. Approval will need a credit override.
              </Notice>
            )}
            {short.length > 0 && (
              <Notice tone="wait">
                Some items are short in stock. The order can be saved, but not approved until stock arrives.
              </Notice>
            )}
            {problem && (
              <Notice tone="bad">
                {problem.map((p) => (
                  <p key={p}>{p}</p>
                ))}
              </Notice>
            )}
            {tried && lines.length === 0 && <Notice tone="bad">Add at least one product.</Notice>}
            <Button type="submit" variant="primary" size="lg" pending={pending} disabled={!!input && !current}>
              Create order
            </Button>
          </div>
        </Panel>
      </form>
      <ConfirmDialog
        open={blocker.state === "blocked"}
        onOpenChange={(open) => !open && blocker.state === "blocked" && blocker.reset()}
        title="Leave without saving?"
        description="The items you added will be lost."
        cancelLabel="Keep editing"
        confirmLabel="Leave page"
        danger
        onConfirm={() => {
          if (blocker.state === "blocked") blocker.proceed();
        }}
      />
    </AppPage>
  );
}
