import type { AdjustmentRequest, StockRow } from "@businessos/api-client";
import { dec, formatExpiry, qty } from "@businessos/format";
import { Button, EmptyState, IconButton, Notice, PageSkeleton, Panel } from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { Trash2 } from "lucide-react";
import { useFieldArray, useFormContext, useWatch } from "react-hook-form";
import { useNavigate, useSearchParams } from "react-router";
import { z } from "zod";
import { api, errorMessage } from "../lib/api";
import { ApiFormView, DecimalField, SelectField, SubmitButton, TextField, useApiForm } from "../lib/forms";
import { AppPage, BackLink } from "../lib/list";
import { VariantPicker, idOptions, useWarehouses } from "../lib/pickers";
import * as s from "../lib/schema";
import { useCan } from "../lib/session-store";

/** `lines[0].batch.expiry_date` is the field `lines.0.expiry_date` here; a problem with the batch itself goes on its number. */
export const batchField = (key: string) => key.replace(/\.batch\./, ".").replace(/\.batch$/, ".batch_no");

export const batchShape = {
  batch_no: s.optionalText(50),
  mfg_date: s.optionalDate,
  expiry_date: s.optionalDate,
  mrp: s.optionalDecimal(),
};
export const blankBatch = { batch_no: "", mfg_date: "", expiry_date: "", mrp: "" };

export function checkBatch(
  l: { batch_no: string | null; mfg_date: string | null; expiry_date: string | null },
  path: (string | number)[],
  ctx: { addIssue: (i: { code: "custom"; path: (string | number)[]; message: string }) => void },
) {
  if (!l.batch_no) ctx.addIssue({ code: "custom", path: [...path, "batch_no"], message: "Required" });
  if (l.mfg_date && l.expiry_date && l.expiry_date <= l.mfg_date)
    ctx.addIssue({ code: "custom", path: [...path, "expiry_date"], message: "Must be after the manufacturing date" });
}

export function BatchFields({ name }: { name: string }) {
  return (
    <>
      <TextField name={`${name}.batch_no`} label="Batch number" required />
      <TextField name={`${name}.mfg_date`} label="Manufactured" type="date" />
      <TextField name={`${name}.expiry_date`} label="Expiry" type="date" />
      <DecimalField name={`${name}.mrp`} label="MRP on pack" prefix="₹" />
    </>
  );
}

function useStockRows(variantId: string, warehouseId: string) {
  return useQuery({
    queryKey: ["stock-of", variantId, warehouseId],
    enabled: !!variantId && !!warehouseId,
    queryFn: ({ signal }) =>
      api.stock.list({ variant_id: variantId, warehouse_id: warehouseId, per_page: 200 }, signal),
    select: (page) => page.items,
  });
}
const batchLabel = (r: StockRow) =>
  `${r.batch_no}${r.expiry_date ? `, exp ${formatExpiry(r.expiry_date)}` : ""} (${qty(r.available)} available)`;

const adjustSchema = z
  .object({
    mode: z.enum(["count", "opening"]),
    warehouse_id: s.id("Choose a warehouse"),
    reason: s.text(200),
    lines: z
      .array(
        z.object({
          variant_id: z.string(),
          name: z.string(),
          track_batches: z.boolean(),
          /** "" not chosen, "new" by number, "none" to cover a shortfall, else an existing batch. */
          batch: z.string(),
          ...batchShape,
          quantity: s.decimal({ places: 3, signed: true }),
          unit_cost: s.optionalDecimal({ places: 4 }),
        }),
      )
      .min(1, "Add at least one product"),
  })
  .superRefine((v, ctx) => {
    v.lines.forEach((l, i) => {
      if (v.mode === "opening" && dec(l.quantity).lte(0))
        ctx.addIssue({ code: "custom", path: ["lines", i, "quantity"], message: "Must be more than 0" });
      if (!l.track_batches) return;
      if (v.mode === "opening" || l.batch === "new") checkBatch(l, ["lines", i], ctx);
      else if (!l.batch) ctx.addIssue({ code: "custom", path: ["lines", i, "batch"], message: "Choose a batch" });
    });
  });

export function AdjustPage() {
  const warehouses = useWarehouses();
  if (warehouses.isPending) return <PageSkeleton />;
  return <AdjustForm initialWarehouse={warehouses.data?.find((w) => w.is_default)?.id ?? ""} />;
}

function AdjustForm({ initialWarehouse }: { initialWarehouse: string }) {
  const can = useCan();
  const navigate = useNavigate();
  const [params] = useSearchParams();
  const warehouses = useWarehouses();
  const state = useApiForm({
    schema: adjustSchema,
    defaults: {
      mode: params.has("opening") ? "opening" : "count",
      warehouse_id: initialWarehouse,
      reason: params.has("opening") ? "Opening stock" : "",
      lines: [],
    },
    submit: (v, intent) => {
      const opening = v.mode === "opening";
      const body: AdjustmentRequest = {
        warehouse_id: v.warehouse_id,
        opening,
        reason: v.reason,
        lines: v.lines.map((l) => {
          const byNumber = l.track_batches && (opening || l.batch === "new");
          const { batch_no, mfg_date, expiry_date, mrp } = l;
          return {
            variant_id: l.variant_id,
            batch_id: l.track_batches && !byNumber && l.batch !== "none" ? l.batch : null,
            batch: byNumber ? { batch_no: batch_no!, mfg_date, expiry_date, mrp } : null,
            quantity: l.quantity,
            unit_cost: dec(l.quantity).gt(0) ? l.unit_cost : null,
          };
        }),
      };
      return api.stock.adjust(body, intent);
    },
    rename: batchField,
    success: "Stock updated",
    onDone: () => void navigate("/stock/movements"),
  });
  const { control, setValue, getValues } = state.form;
  const lines = useFieldArray({ control, name: "lines" });
  const mode = useWatch({ control, name: "mode" });
  const warehouse = useWatch({ control, name: "warehouse_id" });
  const lineError = state.form.formState.errors.lines;

  return (
    <AppPage
      title={mode === "opening" ? "Opening stock" : "Adjust stock"}
      back={<BackLink to="/stock">Stock</BackLink>}
    >
      <ApiFormView state={state} guard className="flex max-w-4xl flex-col gap-5">
        <Panel>
          <div className="grid gap-4 sm:grid-cols-2">
            <SelectField
              name="mode"
              label="What are you recording?"
              options={[
                ["count", "Correction, damage or found stock"],
                ["opening", "Opening stock, when you start using BusinessOS"],
              ]}
            />
            <SelectField
              name="warehouse_id"
              label="Warehouse"
              required
              placeholder="Choose a warehouse"
              options={idOptions(warehouses.data?.filter((w) => w.is_active))}
            />
            <TextField
              name="reason"
              label="Reason"
              required
              className="sm:col-span-2"
              placeholder="Broken in transit, yearly count"
            />
          </div>
        </Panel>
        <div>
          <VariantPicker
            label={null}
            placeholder="Add a product"
            onPick={(v) => {
              lines.append({
                variant_id: v.variant_id,
                name: v.name,
                track_batches: v.track_batches,
                batch: "",
                ...blankBatch,
                quantity: "",
                unit_cost: "",
              });
              if (!getValues("warehouse_id") && warehouses.data?.length === 1)
                setValue("warehouse_id", warehouses.data[0]!.id);
            }}
          />
          {lineError?.message && <p className="mt-1 text-xs font-[560] text-bad-ink">{lineError.message}</p>}
        </div>
        {lines.fields.length === 0 ? (
          <Panel>
            <EmptyState title="No products added">
              {mode === "opening"
                ? "Add each product and batch on your shelves."
                : "Add the products whose count is wrong."}
            </EmptyState>
          </Panel>
        ) : (
          <Panel>
            <ol className="divide-y divide-line">
              {lines.fields.map((f, i) => (
                <li key={f.id} className="py-4 first:pt-0 last:pb-0">
                  <div className="mb-2 flex items-start justify-between gap-3">
                    <p className="font-[600]">{f.name}</p>
                    <IconButton
                      label={`Remove ${f.name}`}
                      icon={Trash2}
                      className="-my-1.5"
                      onClick={() => lines.remove(i)}
                    />
                  </div>
                  <div className="grid grid-cols-2 gap-4 sm:grid-cols-4">
                    {f.track_batches && mode === "count" && (
                      <BatchChoice index={i} variantId={f.variant_id} warehouseId={warehouse} />
                    )}
                    {f.track_batches && <NewBatch index={i} opening={mode === "opening"} />}
                    <DecimalField
                      name={`lines.${i}.quantity`}
                      label={mode === "opening" ? "Quantity" : "Change"}
                      hint={mode === "opening" ? undefined : "-5 takes five away, 5 adds five."}
                      required
                      inputMode={mode === "opening" ? "decimal" : "text"}
                    />
                    {can("purchases.read") && (
                      <DecimalField
                        name={`lines.${i}.unit_cost`}
                        label="Cost per unit"
                        prefix="₹"
                        hint="For added stock. Blank uses the purchase price."
                      />
                    )}
                  </div>
                </li>
              ))}
            </ol>
          </Panel>
        )}
        <Notice>Stock entries cannot be edited later. Correct a mistake with another adjustment.</Notice>
        <div>
          <SubmitButton state={state}>{mode === "opening" ? "Record opening stock" : "Record adjustment"}</SubmitButton>
        </div>
      </ApiFormView>
    </AppPage>
  );
}

function BatchChoice({ index, variantId, warehouseId }: { index: number; variantId: string; warehouseId: string }) {
  const rows = useStockRows(variantId, warehouseId);
  const short = rows.data?.find((r) => !r.batch_id && dec(r.on_hand).lt(0));
  return (
    <SelectField
      name={`lines.${index}.batch`}
      label="Batch"
      required
      className="col-span-2"
      placeholder={!warehouseId ? "Choose a warehouse first" : rows.isPending ? "Loading batches" : "Choose a batch"}
      hint={rows.error ? errorMessage(rows.error) : undefined}
      options={[
        ...(rows.data ?? []).filter((r) => r.batch_id).map((r) => [r.batch_id!, batchLabel(r)] as const),
        ...(short
          ? [["none", `Cover the shortfall of ${qty(dec(short.on_hand).abs())} from offline bills`] as const]
          : []),
        ["new", "Another batch, by number"],
      ]}
    />
  );
}

function NewBatch({ index, opening }: { index: number; opening: boolean }) {
  const { control } = useFormContext();
  const batch = useWatch({ control, name: `lines.${index}.batch` }) as string;
  return opening || batch === "new" ? <BatchFields name={`lines.${index}`} /> : null;
}

const transferSchema = z
  .object({
    from_warehouse_id: s.id("Choose a warehouse"),
    to_warehouse_id: s.id("Choose a warehouse"),
    notes: s.optionalText(1000),
    lines: z
      .array(
        z.object({
          variant_id: z.string(),
          name: z.string(),
          track_batches: z.boolean(),
          batch_id: s.optionalId,
          quantity: s.quantity,
        }),
      )
      .min(1, "Add at least one product"),
  })
  .superRefine((v, ctx) => {
    if (v.from_warehouse_id && v.from_warehouse_id === v.to_warehouse_id)
      ctx.addIssue({ code: "custom", path: ["to_warehouse_id"], message: "Choose a different warehouse" });
    v.lines.forEach((l, i) => {
      if (l.track_batches && !l.batch_id)
        ctx.addIssue({ code: "custom", path: ["lines", i, "batch_id"], message: "Choose a batch" });
    });
  });

export function TransferPage() {
  const navigate = useNavigate();
  const warehouses = useWarehouses();
  const state = useApiForm({
    schema: transferSchema,
    defaults: { from_warehouse_id: "", to_warehouse_id: "", notes: "", lines: [] },
    submit: (v, intent) =>
      api.stock.transfer(
        { ...v, lines: v.lines.map(({ variant_id, batch_id, quantity }) => ({ variant_id, batch_id, quantity })) },
        intent,
      ),
    rename: (k) => k.replace(/\.batch$/, ".batch_id"),
    success: "Stock transferred",
    onDone: () => void navigate("/stock/movements"),
  });
  const lines = useFieldArray({ control: state.form.control, name: "lines" });
  const from = useWatch({ control: state.form.control, name: "from_warehouse_id" });
  const open = warehouses.data?.filter((w) => w.is_active);
  const active = idOptions(open);
  // Across states a transfer is a taxable supply, which the server refuses for now.
  const origin = open?.find((w) => w.id === from);
  const targets = open?.filter((w) => w.id !== from && (!origin || w.state_code === origin.state_code));
  const lineError = state.form.formState.errors.lines;
  if (warehouses.isPending) return <PageSkeleton />;
  return (
    <AppPage title="Transfer stock" back={<BackLink to="/stock">Stock</BackLink>}>
      {active.length < 2 ? (
        <Panel>
          <EmptyState
            title="A transfer needs two warehouses"
            action={<Button onClick={() => void navigate("/warehouses")}>Open warehouses</Button>}
          >
            Add the second place where you keep stock first.
          </EmptyState>
        </Panel>
      ) : (
        <ApiFormView state={state} guard className="flex max-w-4xl flex-col gap-5">
          <Panel>
            <div className="grid gap-4 sm:grid-cols-2">
              <SelectField
                name="from_warehouse_id"
                label="From"
                required
                placeholder="Choose a warehouse"
                options={active}
              />
              <SelectField
                name="to_warehouse_id"
                label="To"
                required
                placeholder="Choose a warehouse"
                options={idOptions(targets)}
                hint={
                  origin && (open?.length ?? 0) > targets!.length + 1
                    ? "Only warehouses in the same state. Moving goods to another state needs a tax invoice."
                    : undefined
                }
              />
              <TextField name="notes" label="Notes" className="sm:col-span-2" />
            </div>
          </Panel>
          <div>
            <VariantPicker
              label={null}
              placeholder={from ? "Add a product" : "Choose where the stock comes from first"}
              disabled={!from}
              onPick={(v) =>
                lines.append({
                  variant_id: v.variant_id,
                  name: v.name,
                  track_batches: v.track_batches,
                  batch_id: "",
                  quantity: "",
                })
              }
            />
            {lineError?.message && <p className="mt-1 text-xs font-[560] text-bad-ink">{lineError.message}</p>}
          </div>
          {lines.fields.length > 0 && (
            <Panel>
              <ol className="divide-y divide-line">
                {lines.fields.map((f, i) => (
                  <li key={f.id} className="py-4 first:pt-0 last:pb-0">
                    <TransferLine
                      index={i}
                      variantId={f.variant_id}
                      name={f.name}
                      tracked={f.track_batches}
                      warehouseId={from}
                      onRemove={() => lines.remove(i)}
                    />
                  </li>
                ))}
              </ol>
            </Panel>
          )}
          <div>
            <SubmitButton state={state}>Transfer stock</SubmitButton>
          </div>
        </ApiFormView>
      )}
    </AppPage>
  );
}

function TransferLine(p: {
  index: number;
  variantId: string;
  name: string;
  tracked: boolean;
  warehouseId: string;
  onRemove: () => void;
}) {
  const rows = useStockRows(p.variantId, p.warehouseId);
  const loose = rows.data?.find((r) => !r.batch_id);
  return (
    <div className="grid grid-cols-[minmax(0,1fr)_auto] items-start gap-x-4 gap-y-3 sm:grid-cols-[minmax(0,1.2fr)_minmax(0,1.4fr)_8rem_auto]">
      <p className="self-center font-[600]">{p.name}</p>
      <div className="col-span-2 row-start-2 sm:col-span-1 sm:row-start-1">
        {p.tracked ? (
          <SelectField
            name={`lines.${p.index}.batch_id`}
            label="Batch"
            required
            placeholder={
              rows.isPending
                ? "Loading batches"
                : rows.data?.some((r) => r.batch_id)
                  ? "Choose a batch"
                  : "No stock here"
            }
            hint={rows.error ? errorMessage(rows.error) : undefined}
            options={(rows.data ?? [])
              .filter((r) => r.batch_id && dec(r.available).gt(0))
              .map((r) => [r.batch_id!, batchLabel(r)] as const)}
          />
        ) : (
          <p className="pt-7 text-sm text-ink-2">{rows.data && `${qty(loose?.available)} available`}</p>
        )}
      </div>
      <DecimalField name={`lines.${p.index}.quantity`} label="Quantity" required className="col-span-2 sm:col-span-1" />
      <IconButton
        label={`Remove ${p.name}`}
        icon={Trash2}
        className="col-start-2 row-start-1 sm:col-start-4 sm:mt-6"
        onClick={p.onRemove}
      />
    </div>
  );
}
