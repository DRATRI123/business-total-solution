import type { CatalogItem, Customer, Page, Supplier } from "@businessos/api-client";
import { inr, STATES, stateLabel } from "@businessos/format";
import { Combobox } from "@businessos/ui";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useState, type ReactNode, type Ref } from "react";
import { api, errorMessage } from "./api";
import { useDebounced } from "./hooks";
import { CUSTOMER_TYPES } from "./labels";
import { SelectField } from "./forms";
import { useCan } from "./session-store";

interface PickerProps<T> {
  label: string | null;
  onPick: (item: T) => void;
  onClear?: () => void;
  disabled?: boolean;
  triggerRef?: Ref<HTMLButtonElement>;
  footer?: ReactNode;
  placeholder?: string;
}

function RemotePicker<T>({
  name,
  fetch,
  itemKey,
  renderItem,
  searchLabel,
  placeholder,
  label,
  onPick,
  ...rest
}: PickerProps<T> & {
  name: string;
  fetch: (q: string, signal: AbortSignal) => Promise<Page<T>>;
  itemKey: (t: T) => string;
  renderItem: (t: T) => ReactNode;
  searchLabel: string;
}) {
  const [text, setText] = useState("");
  const q = useDebounced(text.trim(), 200);
  const result = useQuery({
    queryKey: ["pick", name, q],
    queryFn: ({ signal }) => fetch(q, signal),
    placeholderData: keepPreviousData,
  });
  return (
    <Combobox
      {...rest}
      selected={label}
      onSelect={onPick}
      query={text}
      onQueryChange={setText}
      items={result.data?.items}
      loading={result.isPending}
      stale={text.trim() !== q || result.isPlaceholderData || result.isPending}
      error={result.error ? errorMessage(result.error) : null}
      itemKey={itemKey}
      renderItem={renderItem}
      searchLabel={searchLabel}
      placeholder={placeholder ?? searchLabel}
    />
  );
}

export const CustomerPicker = (p: PickerProps<Customer>) => (
  <RemotePicker
    {...p}
    name="customers"
    fetch={(q, signal) => api.customers.list({ q, per_page: 20 }, signal)}
    itemKey={(c) => c.id}
    searchLabel="Search customers"
    placeholder={p.placeholder ?? "Choose a customer"}
    renderItem={(c) => (
      <span className="block">
        <span className="block truncate">{c.name}</span>
        <span className="block truncate text-sm text-ink-3">
          {[c.code, CUSTOMER_TYPES[c.customer_type], c.phone].filter(Boolean).join(", ")}
        </span>
      </span>
    )}
  />
);

export const SupplierPicker = (p: PickerProps<Supplier>) => (
  <RemotePicker
    {...p}
    name="suppliers"
    fetch={(q, signal) => api.suppliers.list({ q, per_page: 20 }, signal)}
    itemKey={(s) => s.id}
    searchLabel="Search suppliers"
    placeholder={p.placeholder ?? "Choose a supplier"}
    renderItem={(s) => (
      <span className="block">
        <span className="block truncate">{s.name}</span>
        <span className="block truncate text-sm text-ink-3">{[s.code, s.phone].filter(Boolean).join(", ")}</span>
      </span>
    )}
  />
);

export const VariantPicker = (p: PickerProps<CatalogItem>) => (
  <RemotePicker
    {...p}
    name="catalog"
    fetch={(q, signal) => api.catalog({ q, per_page: 20 }, signal)}
    itemKey={(v) => v.variant_id}
    searchLabel="Search products by name, SKU or barcode"
    placeholder={p.placeholder ?? "Choose a product"}
    renderItem={(v) => (
      <span className="flex items-baseline gap-3">
        <span className="min-w-0 flex-1">
          <span className="block truncate">{v.name}</span>
          <span className="block truncate text-sm text-ink-3">{[v.sku, v.brand].filter(Boolean).join(", ")}</span>
        </span>
        <span className="num text-sm text-ink-2">{inr(v.sale_price)}</span>
      </span>
    )}
  />
);

export function useWarehouses() {
  const can = useCan();
  return useQuery({
    queryKey: ["warehouses"],
    queryFn: ({ signal }) => api.warehouses.list(signal),
    enabled: can("inventory.read"),
    staleTime: 300_000,
  });
}
export const useTerritories = () =>
  useQuery({ queryKey: ["territories"], queryFn: ({ signal }) => api.territories.list(signal), staleTime: 300_000 });
export function useCategories() {
  const can = useCan();
  return useQuery({
    queryKey: ["categories"],
    queryFn: ({ signal }) => api.categories.list(signal),
    enabled: can("products.read"),
    staleTime: 300_000,
  });
}
export function usePriceLists() {
  const can = useCan();
  return useQuery({
    queryKey: ["price-lists"],
    queryFn: ({ signal }) => api.priceLists.list(signal),
    enabled: can("pricing.read"),
  });
}

export const idOptions = (rows: readonly { id: string; name: string }[] | undefined) =>
  (rows ?? []).map((r) => [r.id, r.name] as const);

/** "Ayurveda / Tablets" for nested categories and territories. */
export function treeOptions(rows: readonly { id: string; name: string; parent_id?: string | null }[] | undefined) {
  const byId = new Map(rows?.map((r) => [r.id, r]));
  const path = (id: string, depth = 0): string => {
    const row = byId.get(id);
    if (!row) return "";
    return row.parent_id && depth < 10 && byId.has(row.parent_id)
      ? `${path(row.parent_id, depth + 1)} / ${row.name}`
      : row.name;
  };
  return (rows ?? []).map((r) => [r.id, path(r.id)] as const).sort((a, b) => a[1].localeCompare(b[1]));
}

export const StateField = ({ name = "state_code", label = "State" }: { name?: string; label?: string }) => (
  <SelectField
    name={name}
    label={label}
    required
    placeholder="Choose a state"
    options={STATES.map(([code]) => [code, stateLabel(code)] as const)}
  />
);
