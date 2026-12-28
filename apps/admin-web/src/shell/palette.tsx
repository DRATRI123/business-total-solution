import { CommandPalette, type PaletteGroup } from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { useNavigate } from "react-router";
import { api } from "../lib/api";
import { useDebounced } from "../lib/hooks";
import { CUSTOMER_TYPES, ORDER_STATUS } from "../lib/labels";
import { useCan } from "../lib/session-store";
import { MORE, NAV } from "./nav";

export default function Palette({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const [query, setQuery] = useState("");
  const navigate = useNavigate();
  const can = useCan();
  const q = useDebounced(query.trim(), 200);

  const records = useQuery({
    queryKey: ["palette", q],
    enabled: open && q.length >= 2,
    queryFn: async ({ signal }) => {
      const params = { q, per_page: 5 };
      // One failing source must not hide the others.
      const [customers, products, orders] = await Promise.allSettled([
        can("customers.read") ? api.customers.list(params, signal) : null,
        can("products.read") ? api.products.list(params, signal) : null,
        can("orders.read") ? api.orders.list(params, signal) : null,
      ]);
      const items = <T,>(r: PromiseSettledResult<{ items: T[] } | null>) =>
        r.status === "fulfilled" ? (r.value?.items ?? []) : [];
      return { customers: items(customers), products: items(products), orders: items(orders) };
    },
  });
  const found = q.length >= 2 ? records.data : undefined;
  const go = (to: string) => () => void navigate(to);

  const groups: PaletteGroup[] = [
    {
      heading: "Pages",
      items: [
        ...NAV.flatMap((g) => g.items)
          .filter((i) => can(...i.any))
          .map((i) => ({
            id: i.to,
            label: i.label,
            icon: i.icon,
            keywords: i.keywords,
            shortcut: i.key && `G then ${i.key.toUpperCase()}`,
            onSelect: go(i.to),
          })),
        ...(query
          ? MORE.filter((i) => can(...i.any)).map((i) => ({
              id: i.to,
              label: i.label,
              keywords: i.keywords,
              onSelect: go(i.to),
            }))
          : []),
      ],
    },
    {
      heading: "Orders",
      remote: true,
      items: (found?.orders ?? []).map((o) => ({
        id: o.id,
        label: o.order_no,
        detail: `${o.customer_name}, ${ORDER_STATUS[o.status].toLowerCase()}`,
        onSelect: go(`/orders/${o.id}`),
      })),
    },
    {
      heading: "Customers",
      remote: true,
      items: (found?.customers ?? []).map((c) => ({
        id: c.id,
        label: c.name,
        detail: `${c.code}, ${CUSTOMER_TYPES[c.customer_type].toLowerCase()}`,
        onSelect: go(`/customers/${c.id}`),
      })),
    },
    {
      heading: "Products",
      remote: true,
      items: (found?.products ?? []).map((p) => ({
        id: p.id,
        label: p.name,
        detail: p.brand ?? undefined,
        onSelect: go(`/products/${p.id}`),
      })),
    },
  ];
  return (
    <CommandPalette
      open={open}
      onOpenChange={(o) => {
        onOpenChange(o);
        if (!o) setQuery("");
      }}
      query={query}
      onQueryChange={setQuery}
      groups={groups}
      loading={q.length >= 2 && records.isPending}
    />
  );
}
