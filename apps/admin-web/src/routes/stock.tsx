import { useWatch } from "react-hook-form";
import type { Warehouse } from "@businessos/api-client";
import {
  daysBetween,
  dec,
  formatDateTime,
  formatExpiry,
  inr,
  isZero,
  qty,
  stateLabel,
  today,
} from "@businessos/format";
import { Badge, Button, DataTable, Dialog, DialogActions, EmptyState, IconButton } from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { Pencil } from "lucide-react";
import { useState } from "react";
import { Link, useNavigate } from "react-router";
import { z } from "zod";
import { api } from "../lib/api";
import { ApiFormView, CheckField, SubmitButton, TextAreaField, TextField, useApiForm } from "../lib/forms";
import { useListState } from "../lib/hooks";
import { MOVEMENTS, options } from "../lib/labels";
import { AppPage, FilterSelect, Filters, PagedTable, SectionNav, TextLink, Two } from "../lib/list";
import { StateField, VariantPicker, idOptions, useWarehouses } from "../lib/pickers";
import * as s from "../lib/schema";
import { useCan, useTimezone, useMe } from "../lib/session-store";

function StockNav() {
  return (
    <SectionNav
      label="Stock pages"
      items={[
        ["/stock", "On hand", true],
        ["/stock/movements", "Movements", true],
        ["/warehouses", "Warehouses", true],
      ]}
    />
  );
}

/** Variant filter that shows a name although the URL only holds the id. */
function VariantFilter({
  list,
}: {
  list: { filters: Record<"variant_id", string>; setFilter: (k: "variant_id", v: string) => void };
}) {
  const id = list.filters.variant_id;
  const [picked, setPicked] = useState<{ id: string; name: string } | null>(null);
  const lookup = useQuery({
    queryKey: ["variant-name", id],
    enabled: !!id && picked?.id !== id,
    queryFn: ({ signal }) => api.stock.movements({ variant_id: id, per_page: 1 }, signal),
  });
  const name = picked?.id === id ? picked.name : (lookup.data?.items[0]?.name ?? "Chosen product");
  return (
    <span className="min-w-52 flex-1 sm:max-w-72 sm:flex-none">
      <VariantPicker
        label={id ? name : null}
        placeholder="All products"
        onPick={(v) => {
          setPicked({ id: v.variant_id, name: v.name });
          list.setFilter("variant_id", v.variant_id);
        }}
        onClear={() => list.setFilter("variant_id", "")}
      />
    </span>
  );
}

export function StockPage() {
  const can = useCan();
  const tz = useTimezone();
  const navigate = useNavigate();
  const list = useListState(["warehouse_id", "variant_id", "low", "expiring_days"]);
  const warehouses = useWarehouses();
  const now = today(tz);
  return (
    <AppPage
      title="Stock"
      actions={
        can("inventory.write") && (
          <>
            <Button asChild>
              <Link to="/stock/transfer">Transfer</Link>
            </Button>
            <Button asChild variant="primary">
              <Link to="/stock/adjust" data-create>
                Adjust stock
              </Link>
            </Button>
          </>
        )
      }
    >
      <StockNav />
      <Filters list={list} search="Search product, SKU or batch">
        {(warehouses.data?.length ?? 0) > 1 && (
          <FilterSelect
            list={list}
            name="warehouse_id"
            label="Warehouse"
            all="All warehouses"
            options={idOptions(warehouses.data)}
          />
        )}
        <FilterSelect list={list} name="low" label="Level" all="Any level" options={[["true", "Low stock only"]]} />
        <FilterSelect
          list={list}
          name="expiring_days"
          label="Expiry"
          all="Any expiry"
          options={[
            ["0", "Expired"],
            ["30", "Expires within 30 days"],
            ["90", "Expires within 90 days"],
            ["180", "Expires within 180 days"],
          ]}
        />
      </Filters>
      <PagedTable
        name="stock"
        label="Stock on hand"
        list={list}
        fetch={(signal) => {
          const { low, expiring_days, ...query } = list.query;
          return api.stock.list(
            {
              ...query,
              low: low === "true" || undefined,
              expiring_days: expiring_days === "" ? undefined : Number(expiring_days),
            },
            signal,
          );
        }}
        rowKey={(r) => `${r.warehouse_id}-${r.variant_id}-${r.batch_id}`}
        onOpen={(r) => void navigate(`/stock/movements?variant_id=${r.variant_id}`)}
        empty={
          <EmptyState
            title="No stock yet"
            action={
              can("inventory.write") && (
                <Button asChild variant="primary">
                  <Link to="/stock/adjust?opening=1">Enter opening stock</Link>
                </Button>
              )
            }
          >
            Enter what is on your shelves today, or receive goods from a supplier.
          </EmptyState>
        }
        columns={[
          {
            id: "name",
            header: "Product",
            cell: (r) => (
              <Two top={<TextLink to={`/stock/movements?variant_id=${r.variant_id}`}>{r.name}</TextLink>} sub={r.sku} />
            ),
          },
          {
            id: "batch",
            header: "Batch",
            cell: (r) => {
              const days = r.expiry_date ? daysBetween(now, r.expiry_date) : null;
              return (
                <Two
                  top={r.batch_no ?? <span className="text-ink-3">None</span>}
                  sub={
                    days !== null && (
                      <span
                        className={
                          days < 0 ? "font-[600] text-bad-ink" : days <= 90 ? "font-[600] text-haldi-ink" : undefined
                        }
                      >
                        {days < 0 ? "Expired" : "Exp"} {formatExpiry(r.expiry_date)}
                      </span>
                    )
                  }
                />
              );
            },
          },
          { id: "warehouse", header: "Warehouse", from: "md", cell: (r) => r.warehouse_name },
          {
            id: "on_hand",
            header: "On hand",
            align: "right",
            from: "sm",
            cell: (r) => <span className={dec(r.on_hand).lt(0) ? "text-bad-ink" : ""}>{qty(r.on_hand)}</span>,
          },
          {
            id: "reserved",
            header: "Reserved",
            align: "right",
            from: "lg",
            cell: (r) => !isZero(r.reserved) && qty(r.reserved),
          },
          {
            id: "available",
            header: "Available",
            align: "right",
            cell: (r) => <span className="font-[600]">{qty(r.available)}</span>,
          },
          {
            id: "reorder",
            header: "Reorder at",
            align: "right",
            from: "lg",
            cell: (r) => !isZero(r.reorder_level) && qty(r.reorder_level),
          },
          ...(can("purchases.read")
            ? [
                {
                  id: "value",
                  header: "Value",
                  align: "right" as const,
                  from: "md" as const,
                  cell: (r: { stock_value: string }) => inr(r.stock_value),
                },
              ]
            : []),
        ]}
      />
    </AppPage>
  );
}

export function MovementsPage() {
  const tz = useTimezone();
  const list = useListState(["variant_id", "warehouse_id", "kind"]);
  const warehouses = useWarehouses();
  return (
    <AppPage title="Stock movements">
      <StockNav />
      <Filters list={list}>
        <VariantFilter list={list} />
        {(warehouses.data?.length ?? 0) > 1 && (
          <FilterSelect
            list={list}
            name="warehouse_id"
            label="Warehouse"
            all="All warehouses"
            options={idOptions(warehouses.data)}
          />
        )}
        <FilterSelect list={list} name="kind" label="Kind" all="All movements" options={options(MOVEMENTS)} />
      </Filters>
      <PagedTable
        name="movements"
        label="Stock movements"
        list={list}
        fetch={(signal) => api.stock.movements(list.query, signal)}
        rowKey={(m) => m.id}
        empty={
          <EmptyState title="No movements yet">Every receipt, sale, transfer and adjustment is listed here.</EmptyState>
        }
        columns={[
          {
            id: "when",
            header: "When",
            from: "sm",
            className: "whitespace-nowrap",
            cell: (m) => formatDateTime(m.created_at, tz),
          },
          {
            id: "item",
            header: "Product",
            cell: (m) => (
              <Two top={m.name} sub={[m.sku, m.batch_no && `batch ${m.batch_no}`].filter(Boolean).join(", ")} />
            ),
          },
          { id: "kind", header: "Movement", cell: (m) => <Two top={MOVEMENTS[m.kind]} sub={m.reason} /> },
          { id: "warehouse", header: "Warehouse", from: "md", cell: (m) => m.warehouse_name },
          { id: "by", header: "By", from: "lg", cell: (m) => m.created_by_name },
          {
            id: "qty",
            header: "Quantity",
            align: "right",
            cell: (m) => (
              <span className={dec(m.quantity).gt(0) ? "font-[600] text-ok-ink" : "font-[600]"}>
                {dec(m.quantity).gt(0) ? "+" : ""}
                {qty(m.quantity)}
              </span>
            ),
          },
        ]}
      />
    </AppPage>
  );
}

export function WarehousesPage() {
  const can = useCan();
  const { organization } = useMe();
  const warehouses = useWarehouses();
  const [editing, setEditing] = useState<Warehouse | "new" | null>(null);
  return (
    <AppPage
      title="Warehouses"
      actions={
        can("inventory.write") && (
          <Button variant="primary" data-create onClick={() => setEditing("new")}>
            New warehouse
          </Button>
        )
      }
    >
      <StockNav />
      <DataTable
        label="Warehouses"
        rows={warehouses.data}
        pending={warehouses.isPending}
        error={warehouses.error}
        onRetry={() => void warehouses.refetch()}
        rowKey={(w) => w.id}
        columns={[
          {
            id: "name",
            header: "Warehouse",
            cell: (w) => <Two top={<TextLink to={`/stock?warehouse_id=${w.id}`}>{w.name}</TextLink>} sub={w.code} />,
          },
          {
            id: "state",
            header: "State",
            cell: (w) => (
              <Two
                top={stateLabel(w.state_code)}
                sub={
                  w.gstin ??
                  (w.state_code !== organization.state_code && (
                    <span className="font-[560] text-wait-ink">Needs its GSTIN before you can sell from it</span>
                  ))
                }
              />
            ),
          },
          {
            id: "address",
            header: "Address",
            from: "md",
            cell: (w) => <span className="whitespace-pre-line">{w.address}</span>,
          },
          {
            id: "status",
            header: "Status",
            cell: (w) => (
              <span className="flex flex-wrap gap-1">
                {w.is_default && <Badge tone="brand">Default</Badge>}
                <Badge tone={w.is_active ? "ok" : "neutral"}>{w.is_active ? "Active" : "Inactive"}</Badge>
              </span>
            ),
          },
          {
            id: "edit",
            header: <span className="sr-only">Actions</span>,
            align: "right",
            cell: (w) =>
              can("inventory.write") && (
                <IconButton label={`Edit ${w.name}`} icon={Pencil} className="-my-1.5" onClick={() => setEditing(w)} />
              ),
          },
        ]}
      />
      <Dialog
        open={editing !== null}
        onOpenChange={(o) => !o && setEditing(null)}
        title={editing === "new" ? "New warehouse" : "Edit warehouse"}
      >
        {editing && (
          <WarehouseForm warehouse={editing === "new" ? undefined : editing} onDone={() => setEditing(null)} />
        )}
      </Dialog>
    </AppPage>
  );
}

function WarehouseForm({ warehouse, onDone }: { warehouse?: Warehouse; onDone: () => void }) {
  const state = useApiForm({
    schema: z
      .object({
        code: s.text(20),
        name: s.text(100),
        state_code: s.stateCode,
        gstin: s.optionalGstin,
        address: s.optionalText(1000),
        is_default: z.boolean(),
        is_active: z.boolean(),
      })
      .superRefine((v, ctx) => {
        if (v.gstin && v.state_code && v.gstin.slice(0, 2) !== v.state_code)
          ctx.addIssue({
            code: "custom",
            path: ["gstin"],
            message: `Must start with the state's code, ${v.state_code}`,
          });
      }),
    defaults: {
      gstin: warehouse?.gstin ?? "",
      code: warehouse?.code ?? "",
      name: warehouse?.name ?? "",
      state_code: warehouse?.state_code ?? "",
      address: warehouse?.address ?? "",
      is_default: warehouse?.is_default ?? false,
      is_active: warehouse?.is_active ?? true,
    },
    submit: (v) => (warehouse ? api.warehouses.update(warehouse.id, v) : api.warehouses.create(v)),
    success: warehouse ? "Warehouse saved" : "Warehouse created",
    onDone,
  });
  const { organization } = useMe();
  const state_code = useWatch({ control: state.form.control, name: "state_code" });
  return (
    <ApiFormView state={state}>
      <TextField name="name" label="Name" required autoFocus />
      <TextField name="code" label="Code" required hint="A short name, such as MAIN or SRT." />
      <StateField />
      <TextField
        name="gstin"
        label="GSTIN"
        autoCapitalize="characters"
        hint={
          state_code && state_code !== organization.state_code
            ? "Needed before you can sell from here, because the state is not your business's."
            : "Only if this warehouse has a registration of its own."
        }
      />
      <TextAreaField name="address" label="Address" />
      <CheckField
        name="is_default"
        label="Default warehouse"
        hint={
          warehouse?.is_default
            ? "To change it, make another warehouse the default."
            : "Used when an order does not name one."
        }
        disabled={warehouse?.is_default}
      />
      <CheckField name="is_active" label="Active" disabled={warehouse?.is_default} />
      <DialogActions>
        <SubmitButton state={state}>{warehouse ? "Save warehouse" : "Create warehouse"}</SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}
