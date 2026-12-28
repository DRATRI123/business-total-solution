import type { GoodsReceiptInput, PurchaseOrder, Supplier } from "@businessos/api-client";
import { dec, inr, isDecimal, isZero, qty, sum, today } from "@businessos/format";
import {
  Button,
  DataTable,
  EmptyState,
  ErrorState,
  Facts,
  IconButton,
  Notice,
  PageSkeleton,
  Panel,
} from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { Plus, Trash2 } from "lucide-react";
import { useState } from "react";
import { useFieldArray, useWatch } from "react-hook-form";
import { useNavigate, useSearchParams } from "react-router";
import { z } from "zod";
import { api } from "../lib/api";
import {
  ApiFormView,
  CustomField,
  DecimalField,
  FormGrid,
  SelectField,
  SubmitButton,
  TextAreaField,
  TextField,
  useApiForm,
} from "../lib/forms";
import { AppPage, BackLink, Two } from "../lib/list";
import { SupplierPicker, VariantPicker, idOptions, useWarehouses } from "../lib/pickers";
import * as s from "../lib/schema";
import { useTimezone } from "../lib/session-store";
import { BatchFields, batchField, batchShape, blankBatch, checkBatch } from "./stock-forms";

/** An estimate for the person typing; the server computes the document. */
const goodsValue = (items: { quantity?: string; unit_cost?: string }[]) =>
  sum(
    items.map((i) =>
      isDecimal(i.quantity ?? "") && isDecimal(i.unit_cost ?? "") ? dec(i.quantity).times(dec(i.unit_cost)) : 0,
    ),
  );

const NoGstin = ({ supplier }: { supplier: Pick<Supplier, "name" | "gstin"> | null }) =>
  supplier && !supplier.gstin ? (
    <Notice>{supplier.name} has no GSTIN, so no GST is added and there is no input tax to claim.</Notice>
  ) : null;

const poSchema = z.object({
  supplier_id: s.id("Choose a supplier"),
  warehouse_id: s.id("Choose a warehouse"),
  expected_date: s.optionalDate,
  notes: s.optionalText(1000),
  items: z
    .array(
      z.object({
        variant_id: z.string(),
        name: z.string(),
        sku: z.string(),
        quantity: s.quantity,
        unit_cost: s.decimal({ places: 4 }),
      }),
    )
    .min(1, "Add at least one product"),
});

export function PurchaseOrderCreatePage() {
  const warehouses = useWarehouses();
  if (warehouses.isLoading) return <PageSkeleton />;
  return <PurchaseOrderForm defaultWarehouse={warehouses.data?.find((w) => w.is_default)?.id ?? ""} />;
}

function PurchaseOrderForm({ defaultWarehouse }: { defaultWarehouse: string }) {
  const navigate = useNavigate();
  const warehouses = useWarehouses();
  const [supplier, setSupplier] = useState<Supplier | null>(null);
  const state = useApiForm({
    schema: poSchema,
    defaults: { supplier_id: "", warehouse_id: defaultWarehouse, expected_date: "", notes: "", items: [] },
    submit: (v, intent) =>
      api.purchaseOrders.create(
        { ...v, items: v.items.map(({ variant_id, quantity, unit_cost }) => ({ variant_id, quantity, unit_cost })) },
        intent,
      ),
    success: (p) => `Purchase order ${p.po_no} created`,
    onDone: (p) => void navigate(`/purchases/${p.id}`, { replace: true }),
  });
  const items = useFieldArray({ control: state.form.control, name: "items" });
  const values = useWatch({ control: state.form.control, name: "items" });
  const itemError = state.form.formState.errors.items;

  const add = async (v: { variant_id: string; product_id: string; name: string; sku: string }) => {
    if (values.some((i) => i.variant_id === v.variant_id)) return;
    // The catalogue has no cost price; the product does.
    const cost = await api.products
      .get(v.product_id)
      .then((p) => p.variants.find((x) => x.id === v.variant_id)?.purchase_price)
      .catch(() => undefined);
    items.append({
      variant_id: v.variant_id,
      name: v.name,
      sku: v.sku,
      quantity: "",
      unit_cost: cost && !isZero(cost) ? dec(cost).toFixed() : "",
    });
  };

  return (
    <AppPage title="New purchase order" back={<BackLink to="/purchases">Purchase orders</BackLink>}>
      <ApiFormView state={state} guard className="flex max-w-5xl flex-col gap-5">
        <Panel>
          <FormGrid>
            <CustomField name="supplier_id" label="Supplier" required>
              {({ onChange, ref }) => (
                <SupplierPicker
                  label={supplier?.name ?? null}
                  triggerRef={ref}
                  onPick={(p) => {
                    setSupplier(p);
                    onChange(p.id);
                  }}
                />
              )}
            </CustomField>
            <SelectField
              name="warehouse_id"
              label="Deliver to"
              required
              placeholder="Choose a warehouse"
              options={idOptions(warehouses.data?.filter((w) => w.is_active))}
            />
            <TextField name="expected_date" label="Expected on" type="date" />
          </FormGrid>
          <div className="mt-4">
            <NoGstin supplier={supplier} />
          </div>
        </Panel>
        <div>
          <VariantPicker label={null} placeholder="Add a product" onPick={(v) => void add(v)} />
          {itemError?.message && <p className="mt-1 text-xs font-[560] text-bad-ink">{itemError.message}</p>}
        </div>
        <DataTable
          label="Items to order"
          rows={items.fields}
          rowKey={(f) => f.id}
          empty={<EmptyState title="No items yet">Add the products you want to buy.</EmptyState>}
          columns={[
            { id: "name", header: "Item", cell: (f) => <Two top={f.name} sub={f.sku} />, footer: "Before GST" },
            {
              id: "qty",
              header: "Quantity",
              align: "right",
              className: "w-28 sm:w-36",
              cell: (f, i) => (
                <DecimalField
                  name={`items.${i}.quantity`}
                  label={`Quantity of ${f.name}`}
                  hideLabel
                  className="min-w-16"
                />
              ),
            },
            {
              id: "cost",
              header: "Cost before GST",
              align: "right",
              className: "w-32 sm:w-40",
              cell: (f, i) => (
                <DecimalField
                  name={`items.${i}.unit_cost`}
                  label={`Cost of ${f.name}`}
                  hideLabel
                  className="min-w-20"
                />
              ),
            },
            {
              id: "value",
              header: "Value",
              align: "right",
              from: "sm",
              cell: (_, i) => inr(goodsValue(values[i] ? [values[i]] : [])),
              footer: inr(goodsValue(values)),
            },
            {
              id: "remove",
              header: <span className="sr-only">Remove</span>,
              className: "w-10",
              cell: (f, i) => <IconButton label={`Remove ${f.name}`} icon={Trash2} onClick={() => items.remove(i)} />,
            },
          ]}
        />
        <TextAreaField name="notes" label="Notes" />
        <div>
          <SubmitButton state={state}>Create purchase order</SubmitButton>
        </div>
      </ApiFormView>
    </AppPage>
  );
}

const receiptSchema = z
  .object({
    supplier_id: s.id("Choose a supplier"),
    warehouse_id: s.id("Choose a warehouse"),
    supplier_invoice_no: s.text(50),
    supplier_invoice_date: z.string().min(1, "Required"),
    items: z.array(
      z.object({
        purchase_order_item_id: s.optionalId,
        variant_id: z.string(),
        name: z.string(),
        track_batches: z.boolean(),
        left: z.string(),
        ...batchShape,
        quantity: s.optionalDecimal({ places: 3 }),
        unit_cost: s.decimal({ places: 4 }),
      }),
    ),
  })
  .superRefine((v, ctx) => {
    const received = new Map<string, ReturnType<typeof dec>>();
    v.items.forEach((l, i) => {
      if (!l.quantity || isZero(l.quantity)) {
        // On a purchase order a blank line means "not in this delivery".
        if (!l.purchase_order_item_id)
          ctx.addIssue({ code: "custom", path: ["items", i, "quantity"], message: "Required" });
        return;
      }
      if (l.track_batches) checkBatch(l, ["items", i], ctx);
      if (l.purchase_order_item_id) {
        const total = (received.get(l.purchase_order_item_id) ?? dec(0)).plus(dec(l.quantity));
        received.set(l.purchase_order_item_id, total);
        if (total.gt(dec(l.left)))
          ctx.addIssue({
            code: "custom",
            path: ["items", i, "quantity"],
            message: `Only ${qty(l.left)} still on order`,
          });
      }
    });
  });

export function GoodsReceiptCreatePage() {
  const [params] = useSearchParams();
  const id = params.get("po");
  const po = useQuery({
    queryKey: ["purchase-order", id],
    enabled: !!id,
    staleTime: 0,
    queryFn: ({ signal }) => api.purchaseOrders.get(id!, signal),
  });
  const warehouses = useWarehouses();
  if (po.error && !po.data) return <ErrorState error={po.error} onRetry={() => void po.refetch()} />;
  if ((id && !(po.data && po.isFetchedAfterMount)) || warehouses.isLoading) return <PageSkeleton />;
  return <ReceiptForm key={id} po={po.data} defaultWarehouse={warehouses.data?.find((w) => w.is_default)?.id ?? ""} />;
}

function ReceiptForm({ po, defaultWarehouse }: { po?: PurchaseOrder; defaultWarehouse: string }) {
  const navigate = useNavigate();
  const tz = useTimezone();
  const warehouses = useWarehouses();
  const [supplier, setSupplier] = useState<Pick<Supplier, "name" | "gstin"> | null>(null);
  const state = useApiForm({
    schema: receiptSchema,
    defaults: {
      supplier_id: po?.supplier_id ?? "",
      warehouse_id: po?.warehouse_id ?? defaultWarehouse,
      supplier_invoice_no: "",
      supplier_invoice_date: today(tz),
      items: (po?.items ?? [])
        .map((i) => ({ ...i, left: dec(i.quantity).minus(dec(i.received_qty)).toFixed() }))
        .filter((i) => dec(i.left).gt(0))
        .map((i) => ({
          purchase_order_item_id: i.id,
          variant_id: i.variant_id,
          name: i.name,
          track_batches: i.track_batches,
          left: i.left,
          ...blankBatch,
          quantity: i.left,
          unit_cost: dec(i.unit_cost).toFixed(),
        })),
    },
    submit: (v, intent) => {
      const items: GoodsReceiptInput["items"] = v.items
        .filter((l) => l.quantity && !isZero(l.quantity))
        .map((l) => ({
          purchase_order_item_id: l.purchase_order_item_id,
          variant_id: l.variant_id,
          batch: l.track_batches
            ? { batch_no: l.batch_no!, mfg_date: l.mfg_date, expiry_date: l.expiry_date, mrp: l.mrp }
            : null,
          quantity: l.quantity!,
          unit_cost: l.unit_cost,
        }));
      if (items.length === 0) return Promise.reject(new Error("Enter what arrived for at least one product."));
      return api.goodsReceipts.create({ ...v, purchase_order_id: po?.id ?? null, items }, intent);
    },
    rename: batchField,
    success: (r) => `Goods received: ${r.receipt_no}, ${inr(r.grand_total)}`,
    onDone: (r) =>
      void navigate(po ? `/purchases/${po.id}` : "/goods-receipts", { replace: true, state: { receipt: r.id } }),
  });
  const items = useFieldArray({ control: state.form.control, name: "items" });
  const values = useWatch({ control: state.form.control, name: "items" });

  return (
    <AppPage
      title="Receive goods"
      back={
        po ? (
          <BackLink to={`/purchases/${po.id}`}>{po.po_no}</BackLink>
        ) : (
          <BackLink to="/goods-receipts">Goods receipts</BackLink>
        )
      }
    >
      <ApiFormView state={state} guard className="flex max-w-5xl flex-col gap-5">
        <Panel title="Supplier's bill">
          <div className="flex flex-col gap-4">
            {po ? (
              <Facts
                items={[
                  ["Supplier", po.supplier_name],
                  ["Purchase order", po.po_no],
                  ["Into", po.warehouse_name],
                ]}
              />
            ) : (
              <FormGrid>
                <CustomField name="supplier_id" label="Supplier" required>
                  {({ onChange, ref }) => (
                    <SupplierPicker
                      label={supplier?.name ?? null}
                      triggerRef={ref}
                      onPick={(p) => {
                        setSupplier(p);
                        onChange(p.id);
                      }}
                    />
                  )}
                </CustomField>
                <SelectField
                  name="warehouse_id"
                  label="Into"
                  required
                  placeholder="Choose a warehouse"
                  options={idOptions(warehouses.data?.filter((w) => w.is_active))}
                />
              </FormGrid>
            )}
            <FormGrid>
              <TextField name="supplier_invoice_no" label="Bill number" required />
              <TextField name="supplier_invoice_date" label="Bill date" type="date" max={today(tz)} required />
            </FormGrid>
            <NoGstin supplier={supplier} />
          </div>
        </Panel>
        {!po && (
          <VariantPicker
            label={null}
            placeholder="Add a product"
            onPick={(v) =>
              items.append({
                purchase_order_item_id: "",
                variant_id: v.variant_id,
                name: v.name,
                track_batches: v.track_batches,
                left: "",
                ...blankBatch,
                quantity: "",
                unit_cost: "",
              })
            }
          />
        )}
        <Panel title="What arrived">
          {items.fields.length === 0 ? (
            <EmptyState title="No products added">Add each product, one line per batch.</EmptyState>
          ) : (
            <ol className="divide-y divide-line">
              {items.fields.map((f, i) => {
                const first =
                  items.fields.findIndex((x) => x.purchase_order_item_id === f.purchase_order_item_id) === i;
                return (
                  <li key={f.id} className="py-4 first:pt-0 last:pb-0">
                    <div className="mb-2 flex items-start justify-between gap-3">
                      <p>
                        <span className="font-[600]">{f.name}</span>
                        {po && <span className="ml-2 text-sm text-ink-3">{qty(f.left)} on order</span>}
                      </p>
                      <span className="-my-1.5 flex">
                        {f.track_batches && (
                          <Button
                            size="sm"
                            variant="ghost"
                            icon={Plus}
                            onClick={() =>
                              items.insert(i + 1, {
                                ...f,
                                ...blankBatch,
                                quantity: "",
                                unit_cost: values[i]?.unit_cost ?? f.unit_cost,
                              })
                            }
                          >
                            Another batch
                          </Button>
                        )}
                        {(!po || !first) && (
                          <IconButton label={`Remove ${f.name}`} icon={Trash2} onClick={() => items.remove(i)} />
                        )}
                      </span>
                    </div>
                    <div className="grid grid-cols-2 gap-4 sm:grid-cols-3 lg:grid-cols-6">
                      {f.track_batches && <BatchFields name={`items.${i}`} />}
                      <DecimalField
                        name={`items.${i}.quantity`}
                        label="Quantity"
                        required={!po}
                        hint={po ? "Blank if not delivered." : undefined}
                      />
                      <DecimalField name={`items.${i}.unit_cost`} label="Cost before GST" prefix="₹" required />
                    </div>
                  </li>
                );
              })}
            </ol>
          )}
        </Panel>
        <div className="flex flex-wrap items-center gap-4">
          <SubmitButton state={state}>Receive goods</SubmitButton>
          <span className="text-ink-2">
            Goods value before GST <span className="num font-[600] text-ink">{inr(goodsValue(values))}</span>
          </span>
        </div>
        <p className="text-sm text-ink-3">
          This adds the stock and books the bill as payable. Neither can be edited afterwards.
        </p>
      </ApiFormView>
    </AppPage>
  );
}
