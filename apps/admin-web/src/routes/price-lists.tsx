import type { PriceList, PriceListItem } from "@businessos/api-client";
import { dec, inr, qty, plain } from "@businessos/format";
import {
  Badge,
  Button,
  DataTable,
  Dialog,
  DialogActions,
  EmptyState,
  ErrorState,
  IconButton,
  PageSkeleton,
  SearchInput,
} from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { Trash2 } from "lucide-react";
import { useState } from "react";
import { useFieldArray, useWatch } from "react-hook-form";
import { useNavigate, useParams } from "react-router";
import { z } from "zod";
import { api } from "../lib/api";
import { ApiFormView, CheckField, DecimalField, SelectField, SubmitButton, TextField, useApiForm } from "../lib/forms";
import { CHANNELS, options } from "../lib/labels";
import { AppPage, BackLink, TextLink, Two } from "../lib/list";
import { VariantPicker, usePriceLists } from "../lib/pickers";
import * as s from "../lib/schema";
import { useCan } from "../lib/session-store";
import { ProductsNav } from "./products";

export function PriceListsPage() {
  const can = useCan();
  const navigate = useNavigate();
  const lists = usePriceLists();
  const [creating, setCreating] = useState(false);
  return (
    <AppPage
      title="Price lists"
      actions={
        can("pricing.write") && (
          <Button variant="primary" data-create onClick={() => setCreating(true)}>
            New price list
          </Button>
        )
      }
    >
      <ProductsNav />
      <DataTable
        label="Price lists"
        rows={lists.data}
        pending={lists.isPending}
        error={lists.error}
        onRetry={() => void lists.refetch()}
        rowKey={(p) => p.id}
        onOpen={(p) => void navigate(`/price-lists/${p.id}`)}
        empty={
          <EmptyState title="No price lists yet">
            Everyone pays the standard sale price until a list is assigned to a customer or a sales channel.
          </EmptyState>
        }
        columns={[
          { id: "name", header: "Price list", cell: (p) => <TextLink to={`/price-lists/${p.id}`}>{p.name}</TextLink> },
          {
            id: "channel",
            header: "Default for",
            cell: (p) => (p.channel ? CHANNELS[p.channel] : <span className="text-ink-3">Chosen per customer</span>),
          },
          { id: "tax", header: "Prices", from: "sm", cell: (p) => (p.prices_include_tax ? "With GST" : "Plus GST") },
          { id: "items", header: "Prices set", align: "right", from: "sm", cell: (p) => qty(p.item_count) },
          {
            id: "status",
            header: "Status",
            cell: (p) => <Badge tone={p.is_active ? "ok" : "neutral"}>{p.is_active ? "Active" : "Inactive"}</Badge>,
          },
        ]}
      />
      <Dialog open={creating} onOpenChange={setCreating} title="New price list">
        <PriceListForm onDone={(p) => void navigate(`/price-lists/${p.id}`)} />
      </Dialog>
    </AppPage>
  );
}

function PriceListForm({ list, onDone }: { list?: PriceList; onDone: (p: PriceList) => void }) {
  const state = useApiForm({
    schema: z.object({
      name: s.text(120),
      channel: s.optionalId.transform((v) => v as PriceList["channel"]),
      prices_include_tax: z.boolean(),
      is_active: z.boolean(),
    }),
    defaults: {
      name: list?.name ?? "",
      channel: list?.channel ?? "",
      prices_include_tax: list?.prices_include_tax ?? false,
      is_active: list?.is_active ?? true,
    },
    submit: (v) => (list ? api.priceLists.update(list.id, v) : api.priceLists.create(v)),
    success: list ? "Price list saved" : "Price list created",
    onDone,
  });
  return (
    <ApiFormView state={state}>
      <TextField name="name" label="Name" required autoFocus />
      <SelectField
        name="channel"
        label="Default for channel"
        placeholder="None, assign to customers"
        hint="A customer's own price list comes before the channel's."
        options={options(CHANNELS)}
      />
      <CheckField name="prices_include_tax" label="Prices include GST" />
      <CheckField name="is_active" label="Active" />
      <DialogActions>
        <SubmitButton state={state}>{list ? "Save price list" : "Create price list"}</SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}

export function PriceListPage() {
  const { id = "" } = useParams();
  const can = useCan();
  const lists = usePriceLists();
  const [editing, setEditing] = useState(false);
  const items = useQuery({
    queryKey: ["price-list-items", id],
    queryFn: ({ signal }) => api.priceLists.items(id, signal),
    staleTime: 0,
  });
  const list = lists.data?.find((l) => l.id === id);
  const error = items.error ?? lists.error;
  if (error && !(items.data && list)) {
    return (
      <ErrorState
        error={error}
        onRetry={() => {
          void items.refetch();
          void lists.refetch();
        }}
      />
    );
  }
  if (lists.data && !list) {
    return <EmptyState title="Price list not found" action={<TextLink to="/price-lists">All price lists</TextLink>} />;
  }
  if (!list || !items.data || !items.isFetchedAfterMount) return <PageSkeleton />;
  return (
    <AppPage
      title={list.name}
      back={<BackLink to="/price-lists">Price lists</BackLink>}
      meta={
        <>
          <Badge tone={list.is_active ? "ok" : "neutral"}>{list.is_active ? "Active" : "Inactive"}</Badge>
          <span>{list.channel ? `Default for ${CHANNELS[list.channel].toLowerCase()}` : "Assigned per customer"}</span>
          <span>{list.prices_include_tax ? "Prices include GST" : "GST is added to these prices"}</span>
        </>
      }
      actions={can("pricing.write") && <Button onClick={() => setEditing(true)}>Edit details</Button>}
    >
      {can("pricing.write") ? (
        <ItemsEditor list={list} initial={items.data} />
      ) : (
        <DataTable
          label="Prices"
          rows={items.data}
          rowKey={(i) => i.id}
          empty={<EmptyState title="No prices in this list" />}
          columns={[
            { id: "name", header: "Product", cell: (i) => <Two top={i.name} sub={i.sku} /> },
            { id: "min", header: "From qty", align: "right", cell: (i) => qty(i.min_qty) },
            { id: "price", header: "Price", align: "right", cell: (i) => inr(i.price) },
          ]}
        />
      )}
      <Dialog open={editing} onOpenChange={setEditing} title="Edit price list">
        <PriceListForm list={list} onDone={() => setEditing(false)} />
      </Dialog>
    </AppPage>
  );
}

const itemsSchema = z.object({
  items: z
    .array(
      z.object({
        variant_id: z.string(),
        name: z.string(),
        sku: z.string(),
        min_qty: s.decimal({ places: 3, above: true }),
        price: s.decimal({ places: 4 }),
      }),
    )
    .superRefine((rows, ctx) => {
      const seen = new Set<string>();
      rows.forEach((r, i) => {
        const key = `${r.variant_id} ${dec(r.min_qty).toFixed()}`;
        if (seen.has(key))
          ctx.addIssue({ code: "custom", path: [i, "min_qty"], message: "Same product and quantity as a row above" });
        seen.add(key);
      });
    }),
});

function ItemsEditor({ list, initial }: { list: PriceList; initial: PriceListItem[] }) {
  const [saved, setSaved] = useState({ items: initial, round: 0 });
  return (
    <ItemsForm
      key={saved.round}
      list={list}
      items={saved.items}
      onSaved={(items) => setSaved((v) => ({ items, round: v.round + 1 }))}
    />
  );
}

function ItemsForm({
  list,
  items,
  onSaved,
}: {
  list: PriceList;
  items: PriceListItem[];
  onSaved: (i: PriceListItem[]) => void;
}) {
  const [filter, setFilter] = useState("");
  const state = useApiForm({
    schema: itemsSchema,
    defaults: {
      items: items.map(({ variant_id, name, sku, min_qty, price }) => ({
        variant_id,
        name,
        sku,
        min_qty: plain(min_qty),
        price: plain(price),
      })),
    },
    submit: (v) =>
      api.priceLists.replaceItems(
        list.id,
        v.items.map(({ variant_id, min_qty, price }) => ({ variant_id, min_qty, price })),
      ),
    success: "Prices saved",
    onDone: onSaved,
  });
  const rows = useFieldArray({ control: state.form.control, name: "items" });
  const values = useWatch({ control: state.form.control, name: "items" });
  const needle = filter.trim().toLowerCase();
  const visible = rows.fields
    .map((f, i) => ({ ...f, i }))
    .filter(
      (f) => !needle || `${f.name} ${f.sku}`.toLowerCase().includes(needle) || state.form.formState.errors.items?.[f.i],
    );

  return (
    <ApiFormView state={state} guard>
      <div className="flex flex-wrap items-end justify-between gap-3">
        <div className="w-full sm:w-96">
          <VariantPicker
            label={null}
            placeholder="Add a product to this list"
            onPick={(v) => {
              setFilter("");
              const breaks = values.filter((r) => r.variant_id === v.variant_id).length;
              rows.append({
                variant_id: v.variant_id,
                name: v.name,
                sku: v.sku,
                min_qty: breaks ? "" : "1",
                price: breaks ? "" : plain(v.sale_price),
              });
            }}
          />
        </div>
        {rows.fields.length > 10 && (
          <SearchInput value={filter} onValueChange={setFilter} label="Find in this list" className="w-full sm:w-64" />
        )}
      </div>
      <DataTable
        label="Prices"
        rows={visible}
        rowKey={(f) => f.id}
        empty={
          <EmptyState title={needle ? "No matches in this list" : "No prices in this list"}>
            {!needle && "Add a product above. Add it again with a larger quantity to give a bulk price."}
          </EmptyState>
        }
        columns={[
          { id: "name", header: "Product", cell: (f) => <Two top={f.name} sub={f.sku} /> },
          {
            id: "min",
            header: "From qty",
            align: "right",
            className: "w-32 sm:w-40",
            cell: (f) => (
              <DecimalField
                name={`items.${f.i}.min_qty`}
                label={`From quantity for ${f.name}`}
                hideLabel
                className="min-w-16"
              />
            ),
          },
          {
            id: "price",
            header: "Price",
            align: "right",
            className: "w-32 sm:w-44",
            cell: (f) => (
              <DecimalField name={`items.${f.i}.price`} label={`Price for ${f.name}`} hideLabel className="min-w-20" />
            ),
          },
          {
            id: "remove",
            header: <span className="sr-only">Remove</span>,
            className: "w-10",
            cell: (f) => <IconButton label={`Remove ${f.name}`} icon={Trash2} onClick={() => rows.remove(f.i)} />,
          },
        ]}
      />
      <div className="flex items-center gap-3">
        <SubmitButton state={state} disabled={!state.form.formState.isDirty}>
          Save prices
        </SubmitButton>
        {state.form.formState.isDirty && <span className="text-sm text-ink-2">You have unsaved prices.</span>}
      </div>
    </ApiFormView>
  );
}
