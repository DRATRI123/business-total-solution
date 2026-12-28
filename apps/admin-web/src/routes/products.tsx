import type { Category, Product } from "@businessos/api-client";
import { dec, inr, percent, qty, sum, plain } from "@businessos/format";
import {
  Badge,
  Button,
  DataTable,
  Dialog,
  DialogActions,
  EmptyState,
  ErrorState,
  Facts,
  IconButton,
  PageSkeleton,
  Panel,
} from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { Pencil, Plus, Trash2 } from "lucide-react";
import { useState } from "react";
import { useFieldArray, useWatch } from "react-hook-form";
import { Link, useNavigate, useParams } from "react-router";
import { z } from "zod";
import { api } from "../lib/api";
import {
  ApiFormView,
  CheckField,
  DecimalField,
  FormGrid,
  SelectField,
  SubmitButton,
  TextAreaField,
  TextField,
  useApiForm,
} from "../lib/forms";
import { useListState } from "../lib/hooks";
import { AppPage, BackLink, FilterSelect, Filters, PagedTable, SectionNav, TextLink, Two } from "../lib/list";
import { treeOptions, useCategories } from "../lib/pickers";
import * as s from "../lib/schema";
import { useCan } from "../lib/session-store";

export function ProductsNav() {
  const can = useCan();
  return (
    <SectionNav
      label="Product pages"
      items={[
        ["/products", "Products", can("products.read")],
        ["/categories", "Categories", can("products.read")],
        ["/price-lists", "Price lists", can("pricing.read")],
      ]}
    />
  );
}

const priceRange = (p: Product) => {
  const prices = p.variants
    .filter((v) => v.is_active)
    .map((v) => dec(v.sale_price))
    .sort((a, b) => a.cmp(b));
  const [low, high] = [prices[0], prices.at(-1)];
  if (!low || !high) return "";
  return low.eq(high) ? inr(low) : `${inr(low)} to ${inr(high)}`;
};

export function ProductsPage() {
  const can = useCan();
  const navigate = useNavigate();
  const list = useListState(["category_id", "active"]);
  const categories = useCategories();
  const newButton = can("products.write") && (
    <Button asChild variant="primary">
      <Link to="/products/new" data-create>
        New product
      </Link>
    </Button>
  );
  return (
    <AppPage title="Products" actions={newButton}>
      <ProductsNav />
      <Filters list={list} search="Search name, brand or SKU">
        <FilterSelect
          list={list}
          name="category_id"
          label="Category"
          all="All categories"
          options={treeOptions(categories.data)}
        />
        <FilterSelect
          list={list}
          name="active"
          label="Status"
          all="Active and inactive"
          options={[
            ["true", "Active"],
            ["false", "Inactive"],
          ]}
        />
      </Filters>
      <PagedTable
        name="products"
        label="Products"
        list={list}
        fetch={(signal) => {
          const { active, ...query } = list.query;
          return api.products.list({ ...query, active: active === "" ? undefined : active === "true" }, signal);
        }}
        rowKey={(p) => p.id}
        onOpen={(p) => void navigate(`/products/${p.id}`)}
        empty={
          <EmptyState title="Add your first product" action={newButton}>
            Products carry the HSN code, GST rate and price that orders and invoices use.
          </EmptyState>
        }
        columns={[
          {
            id: "name",
            header: "Product",
            cell: (p) => (
              <Two
                top={
                  <>
                    <TextLink to={`/products/${p.id}`}>{p.name}</TextLink>
                    {!p.is_active && <Badge className="ml-2">Inactive</Badge>}
                  </>
                }
                sub={p.brand}
              />
            ),
          },
          { id: "category", header: "Category", from: "lg", cell: (p) => p.category_name },
          {
            id: "variants",
            header: "SKUs",
            from: "md",
            cell: (p) => (p.variants.length === 1 ? p.variants[0]!.sku : `${p.variants.length} packs`),
          },
          { id: "hsn", header: "HSN", from: "lg", cell: (p) => p.hsn_code },
          { id: "gst", header: "GST", align: "right", from: "sm", cell: (p) => percent(p.gst_rate) },
          { id: "price", header: "Sale price", align: "right", cell: priceRange },
          {
            id: "available",
            header: "Available",
            align: "right",
            from: "sm",
            cell: (p) => {
              const low = p.variants.some(
                (v) => v.is_active && dec(v.reorder_level).gt(0) && dec(v.available).lte(dec(v.reorder_level)),
              );
              return (
                <Two
                  top={`${qty(sum(p.variants.map((v) => v.available)))} ${p.unit}`}
                  sub={low && <span className="text-haldi-ink">Low</span>}
                />
              );
            },
          },
        ]}
      />
    </AppPage>
  );
}

const variantSchema = z.object({
  id: z.string().transform((v) => v || null),
  sku: s.text(64),
  barcode: s.optionalText(64),
  name: s.optionalText(100).transform((v) => v ?? ""),
  mrp: s.optionalDecimal(),
  sale_price: s.decimal({ places: 4 }),
  sale_price_includes_tax: z.boolean(),
  purchase_price: s.decimal({ places: 4 }),
  reorder_level: s.decimal({ places: 3 }),
  is_active: z.boolean(),
});
const productSchema = z
  .object({
    category_id: s.optionalId,
    name: s.text(),
    brand: s.optionalText(100),
    description: s.optionalText(2000),
    hsn_code: s.HSN,
    gst_rate: s.decimal({ max: 100 }),
    unit: s.text(20),
    track_batches: z.boolean(),
    is_active: z.boolean(),
    variants: z.array(variantSchema).min(1),
  })
  .superRefine((p, ctx) => {
    p.variants.forEach((v, i) => {
      if (p.variants.findIndex((o) => o.sku.toLowerCase() === v.sku.toLowerCase()) !== i)
        ctx.addIssue({ code: "custom", path: ["variants", i, "sku"], message: "Used by another pack above" });
      if (p.variants.length > 1 && !v.name)
        ctx.addIssue({ code: "custom", path: ["variants", i, "name"], message: "Name each pack, e.g. 60 capsules" });
      // MRP is the legal maximum a consumer may be charged, tax included.
      const tax = dec(p.gst_rate).div(100).plus(1);
      const gross = v.sale_price_includes_tax ? dec(v.sale_price) : dec(v.sale_price).times(tax);
      if (v.mrp && gross.round(2).gt(dec(v.mrp)))
        ctx.addIssue({
          code: "custom",
          path: ["variants", i, "sale_price"],
          message: `With GST this is ${inr(gross)}, above the MRP`,
        });
    });
  });

const blankVariant = {
  id: "",
  sku: "",
  barcode: "",
  name: "",
  mrp: "",
  sale_price: "",
  sale_price_includes_tax: true,
  purchase_price: "0",
  reorder_level: "0",
  is_active: true,
};

function ProductForm({ product, onSaved }: { product?: Product; onSaved: (p: Product) => void }) {
  const can = useCan();
  const categories = useCategories();
  const state = useApiForm({
    schema: productSchema,
    defaults: {
      category_id: product?.category_id ?? "",
      name: product?.name ?? "",
      brand: product?.brand ?? "",
      description: product?.description ?? "",
      hsn_code: product?.hsn_code ?? "",
      gst_rate: plain(product?.gst_rate),
      unit: product?.unit ?? "pcs",
      track_batches: product?.track_batches ?? true,
      is_active: product?.is_active ?? true,
      variants: product?.variants.map((v) => ({
        ...v,
        barcode: v.barcode ?? "",
        mrp: plain(v.mrp),
        sale_price: plain(v.sale_price),
        purchase_price: plain(v.purchase_price),
        reorder_level: plain(v.reorder_level),
      })) ?? [blankVariant],
    },
    submit: (v) =>
      product
        ? api.products.update(product.id, { ...v, version: product.version })
        : api.products.create({ ...v, version: null }),
    success: product ? "Product saved" : "Product created",
    onDone: onSaved,
  });
  const variants = useFieldArray({ control: state.form.control, name: "variants", keyName: "key" });
  const single = variants.fields.length === 1;
  const unit = useWatch({ control: state.form.control, name: "unit" });

  return (
    <ApiFormView state={state} guard className="flex max-w-4xl flex-col gap-5">
      <Panel title="Product">
        <div className="flex flex-col gap-4">
          <FormGrid>
            <TextField name="name" label="Name" required autoFocus={!product} />
            <TextField name="brand" label="Brand" />
            <SelectField
              name="category_id"
              label="Category"
              placeholder="No category"
              options={treeOptions(categories.data)}
            />
            <TextField name="unit" label="Unit" required list="units" hint="Shown on orders and invoices." />
            <TextField name="hsn_code" label="HSN code" inputMode="numeric" hint="4, 6 or 8 digits." />
            <DecimalField
              name="gst_rate"
              label="GST rate (%)"
              required
              list="gst-rates"
              className="[&_input]:text-left"
            />
          </FormGrid>
          <datalist id="units">
            {["pcs", "strip", "box", "bottle", "jar", "tube", "pouch", "kg", "g", "l", "ml"].map((u) => (
              <option key={u} value={u} />
            ))}
          </datalist>
          <datalist id="gst-rates">
            {["0", "3", "5", "12", "18", "28", "40"].map((u) => (
              <option key={u} value={u} />
            ))}
          </datalist>
          <TextAreaField name="description" label="Description" />
          <CheckField
            name="track_batches"
            label="Track batches and expiry"
            hint={
              product
                ? "Cannot be changed once there are stock movements."
                : "Needed for medicines. Cannot be changed after the first stock movement."
            }
          />
          <CheckField name="is_active" label="Active" hint="Inactive products cannot be ordered or sold." />
        </div>
      </Panel>

      <Panel
        title={single ? "Pack and price" : "Packs and prices"}
        actions={
          <Button size="sm" icon={Plus} onClick={() => variants.append(blankVariant)}>
            Add pack
          </Button>
        }
      >
        <ol className="divide-y divide-line">
          {variants.fields.map((field, i) => (
            <li key={field.key} className="py-5 first:pt-0 last:pb-0">
              <fieldset className="grid grid-cols-2 gap-4 sm:grid-cols-4">
                <legend className="sr-only">Pack {i + 1}</legend>
                <TextField
                  name={`variants.${i}.name`}
                  label="Pack or size"
                  placeholder="60 capsules"
                  required={!single}
                />
                <TextField name={`variants.${i}.sku`} label="SKU" required />
                <TextField name={`variants.${i}.barcode`} label="Barcode" className="col-span-2 sm:col-span-1" />
                <DecimalField
                  name={`variants.${i}.reorder_level`}
                  label={`Reorder level (${unit || "units"})`}
                  required
                  className="col-span-2 sm:col-span-1"
                />
                <DecimalField name={`variants.${i}.mrp`} label="MRP" prefix="₹" hint="GST included." />
                <DecimalField name={`variants.${i}.sale_price`} label="Sale price" prefix="₹" required />
                {can("purchases.read") && (
                  <DecimalField
                    name={`variants.${i}.purchase_price`}
                    label="Purchase price"
                    prefix="₹"
                    hint="Without GST."
                    required
                  />
                )}
                <div className="col-span-2 flex flex-col justify-center gap-2 sm:col-span-1">
                  <CheckField name={`variants.${i}.sale_price_includes_tax`} label="Sale price includes GST" />
                  {field.id && !single && <CheckField name={`variants.${i}.is_active`} label="Active" />}
                </div>
              </fieldset>
              {!field.id && !single && (
                <Button
                  variant="ghost"
                  size="sm"
                  icon={Trash2}
                  className="mt-2 -ml-2"
                  onClick={() => variants.remove(i)}
                >
                  Remove this pack
                </Button>
              )}
            </li>
          ))}
        </ol>
      </Panel>
      <div>
        <SubmitButton state={state}>{product ? "Save product" : "Create product"}</SubmitButton>
      </div>
    </ApiFormView>
  );
}

export function ProductCreatePage() {
  const navigate = useNavigate();
  return (
    <AppPage title="New product" back={<BackLink to="/products">Products</BackLink>}>
      <ProductForm onSaved={(p) => void navigate(`/products/${p.id}`, { replace: true })} />
    </AppPage>
  );
}

export function ProductPage() {
  const { id = "" } = useParams();
  // The form must start from the current version, not from a cached one.
  const product = useQuery({
    queryKey: ["product", id],
    queryFn: ({ signal }) => api.products.get(id, signal),
    staleTime: 0,
  });
  if (product.error && !product.data)
    return <ErrorState error={product.error} onRetry={() => void product.refetch()} />;
  if (!product.data || !product.isFetchedAfterMount) return <PageSkeleton />;
  return <ProductDetail key={id} initial={product.data} latest={product.data} />;
}

function ProductDetail({ initial, latest }: { initial: Product; latest: Product }) {
  const can = useCan();
  const [current, setCurrent] = useState(initial);
  return (
    <AppPage
      title={latest.name}
      back={<BackLink to="/products">Products</BackLink>}
      meta={
        <>
          {!latest.is_active && <Badge>Inactive</Badge>}
          {latest.brand && <span>{latest.brand}</span>}
          {can("inventory.read") && (
            <TextLink to={`/stock/movements?variant_id=${latest.variants[0]?.id ?? ""}`}>Stock movements</TextLink>
          )}
        </>
      }
    >
      <div className="flex flex-col gap-5">
        <DataTable
          label="Packs"
          rows={latest.variants}
          rowKey={(v) => v.id}
          columns={[
            { id: "sku", header: "SKU", cell: (v) => <Two top={v.sku} sub={v.name || undefined} /> },
            { id: "barcode", header: "Barcode", from: "md", cell: (v) => v.barcode },
            { id: "mrp", header: "MRP", align: "right", from: "sm", cell: (v) => v.mrp && inr(v.mrp) },
            {
              id: "sale",
              header: "Sale price",
              align: "right",
              cell: (v) => <Two top={inr(v.sale_price)} sub={v.sale_price_includes_tax ? "with GST" : "plus GST"} />,
            },
            { id: "on_hand", header: "On hand", align: "right", from: "sm", cell: (v) => qty(v.on_hand) },
            { id: "available", header: "Available", align: "right", cell: (v) => qty(v.available) },
            {
              id: "status",
              header: "Status",
              from: "md",
              cell: (v) => <Badge tone={v.is_active ? "ok" : "neutral"}>{v.is_active ? "Active" : "Inactive"}</Badge>,
            },
          ]}
        />
        {can("products.write") ? (
          <ProductForm key={current.version} product={current} onSaved={setCurrent} />
        ) : (
          <Panel title="Details">
            <Facts
              items={[
                ["Category", latest.category_name],
                ["HSN code", latest.hsn_code],
                ["GST rate", percent(latest.gst_rate)],
                ["Unit", latest.unit],
                ["Batches", latest.track_batches ? "Tracked with expiry" : "Not tracked"],
                ["Description", latest.description],
              ]}
            />
          </Panel>
        )}
      </div>
    </AppPage>
  );
}

export function CategoriesPage() {
  const can = useCan();
  const categories = useCategories();
  const [editing, setEditing] = useState<Category | "new" | null>(null);
  const names = new Map(treeOptions(categories.data));
  const rows = categories.data?.slice().sort((a, b) => names.get(a.id)!.localeCompare(names.get(b.id)!));
  return (
    <AppPage
      title="Categories"
      actions={
        can("products.write") && (
          <Button variant="primary" data-create onClick={() => setEditing("new")}>
            New category
          </Button>
        )
      }
    >
      <ProductsNav />
      <DataTable
        label="Categories"
        rows={rows}
        pending={categories.isPending}
        error={categories.error}
        onRetry={() => void categories.refetch()}
        rowKey={(c) => c.id}
        empty={<EmptyState title="No categories yet">Group products to filter lists and target campaigns.</EmptyState>}
        columns={[
          {
            id: "name",
            header: "Category",
            cell: (c) => <TextLink to={`/products?category_id=${c.id}`}>{names.get(c.id)}</TextLink>,
          },
          {
            id: "actions",
            header: <span className="sr-only">Actions</span>,
            align: "right",
            cell: (c) =>
              can("products.write") && (
                <IconButton label={`Edit ${c.name}`} icon={Pencil} className="-my-1.5" onClick={() => setEditing(c)} />
              ),
          },
        ]}
      />
      <Dialog
        open={editing !== null}
        onOpenChange={(o) => !o && setEditing(null)}
        title={editing === "new" ? "New category" : "Edit category"}
        size="sm"
      >
        {editing && (
          <CategoryForm
            category={editing === "new" ? undefined : editing}
            all={categories.data ?? []}
            onDone={() => setEditing(null)}
          />
        )}
      </Dialog>
    </AppPage>
  );
}

function CategoryForm({ category, all, onDone }: { category?: Category; all: Category[]; onDone: () => void }) {
  const state = useApiForm({
    schema: z.object({ name: s.text(120), parent_id: s.optionalId }),
    defaults: { name: category?.name ?? "", parent_id: category?.parent_id ?? "" },
    submit: (v) => (category ? api.categories.update(category.id, v) : api.categories.create(v)),
    success: category ? "Category saved" : "Category created",
    onDone,
  });
  // A category cannot sit below itself.
  const below = new Set(category ? [category.id] : []);
  for (let size = -1; size !== below.size;) {
    size = below.size;
    for (const c of all) if (c.parent_id && below.has(c.parent_id)) below.add(c.id);
  }
  return (
    <ApiFormView state={state}>
      <TextField name="name" label="Name" required autoFocus />
      <SelectField
        name="parent_id"
        label="Inside"
        placeholder="Top level"
        options={treeOptions(all).filter(([id]) => !below.has(id))}
      />
      <DialogActions>
        <SubmitButton state={state}>{category ? "Save category" : "Create category"}</SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}
