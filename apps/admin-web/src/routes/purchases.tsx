import { dec, formatDate, formatTimestampDate, inr, isZero, percent, qty } from "@businessos/format";
import {
  Button,
  ConfirmDialog,
  DataTable,
  EmptyState,
  ErrorState,
  Facts,
  Menu,
  PageSkeleton,
  Panel,
  toast,
} from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { Ban } from "lucide-react";
import { useState } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { api, errorMessage, refreshAll } from "../lib/api";
import { useIntent, useListState } from "../lib/hooks";
import { PO_STATUS, options } from "../lib/labels";
import {
  AppPage,
  BackLink,
  FilterSelect,
  Filters,
  PagedTable,
  SectionNav,
  Status,
  TextLink,
  Two,
  DocNo,
} from "../lib/list";
import { SupplierPicker, useWarehouses } from "../lib/pickers";
import { useCan, useTimezone } from "../lib/session-store";

const PurchasesNav = () => (
  <SectionNav
    label="Purchase pages"
    items={[
      ["/purchases", "Purchase orders", true],
      ["/goods-receipts", "Goods receipts", true],
    ]}
  />
);

function PurchaseActions() {
  const can = useCan();
  if (!can("purchases.write")) return null;
  return (
    <>
      <Button asChild>
        <Link to="/goods-receipts/new">Receive goods</Link>
      </Button>
      <Button asChild variant="primary">
        <Link to="/purchases/new" data-create>
          New purchase order
        </Link>
      </Button>
    </>
  );
}

function SupplierFilter({
  list,
}: {
  list: { filters: Record<"supplier_id", string>; setFilter: (k: "supplier_id", v: string) => void };
}) {
  const id = list.filters.supplier_id;
  const can = useCan();
  const supplier = useQuery({
    queryKey: ["supplier", id],
    enabled: !!id && can("suppliers.read"),
    queryFn: ({ signal }) => api.suppliers.get(id, signal),
  });
  if (!can("suppliers.read")) return null;
  return (
    <span className="min-w-44 flex-1 sm:max-w-56 sm:flex-none">
      <SupplierPicker
        label={id ? (supplier.data?.name ?? "Chosen supplier") : null}
        placeholder="All suppliers"
        onPick={(s) => list.setFilter("supplier_id", s.id)}
        onClear={() => list.setFilter("supplier_id", "")}
      />
    </span>
  );
}

export function PurchaseOrdersPage() {
  const tz = useTimezone();
  const navigate = useNavigate();
  const list = useListState(["status", "supplier_id"]);
  return (
    <AppPage title="Purchase orders" actions={<PurchaseActions />}>
      <PurchasesNav />
      <Filters list={list} search="Search number or supplier">
        <FilterSelect list={list} name="status" label="Status" all="Any status" options={options(PO_STATUS)} />
        <SupplierFilter list={list} />
      </Filters>
      <PagedTable
        name="purchase-orders"
        label="Purchase orders"
        list={list}
        fetch={(signal) => api.purchaseOrders.list(list.query, signal)}
        rowKey={(p) => p.id}
        onOpen={(p) => void navigate(`/purchases/${p.id}`)}
        empty={
          <EmptyState title="No purchase orders yet">
            Order from a supplier, then receive the goods against the order.
          </EmptyState>
        }
        columns={[
          {
            id: "no",
            header: "Order",
            cell: (p) => (
              <Two
                top={
                  <TextLink to={`/purchases/${p.id}`}>
                    <DocNo no={p.po_no} />
                  </TextLink>
                }
                sub={formatTimestampDate(p.created_at, tz)}
              />
            ),
          },
          { id: "supplier", header: "Supplier", cell: (p) => p.supplier_name },
          { id: "expected", header: "Expected", from: "md", cell: (p) => formatDate(p.expected_date) },
          { id: "warehouse", header: "Deliver to", from: "lg", cell: (p) => p.warehouse_name },
          { id: "status", header: "Status", from: "sm", cell: (p) => <Status value={p.status} labels={PO_STATUS} /> },
          { id: "total", header: "Total", align: "right", cell: (p) => inr(p.grand_total) },
        ]}
      />
    </AppPage>
  );
}

export function PurchaseOrderPage() {
  const { id = "" } = useParams();
  const can = useCan();
  const tz = useTimezone();
  const intent = useIntent();
  const [cancelling, setCancelling] = useState(false);
  const po = useQuery({
    queryKey: ["purchase-order", id],
    queryFn: ({ signal }) => api.purchaseOrders.get(id, signal),
  });
  const p = po.data;
  if (!p) return po.error ? <ErrorState error={po.error} onRetry={() => void po.refetch()} /> : <PageSkeleton />;
  const open = p.status === "ordered" || p.status === "partially_received";
  return (
    <AppPage
      title={p.po_no}
      back={<BackLink to="/purchases">Purchase orders</BackLink>}
      meta={
        <>
          <Status value={p.status} labels={PO_STATUS} />
          {can("suppliers.read") ? (
            <TextLink to={`/suppliers/${p.supplier_id}`}>{p.supplier_name}</TextLink>
          ) : (
            <span>{p.supplier_name}</span>
          )}
        </>
      }
      actions={
        can("purchases.write") &&
        open && (
          <>
            <Button asChild variant="primary">
              <Link to={`/goods-receipts/new?po=${id}`}>Receive goods</Link>
            </Button>
            {p.status === "ordered" && (
              <Menu
                label="More actions"
                items={[{ label: "Cancel order", icon: Ban, danger: true, onSelect: () => setCancelling(true) }]}
              />
            )}
          </>
        )
      }
    >
      <div className="grid items-start gap-5 xl:grid-cols-[minmax(0,1fr)_20rem]">
        <DataTable
          label="Items"
          rows={p.items}
          rowKey={(i) => i.id}
          columns={[
            { id: "item", header: "Item", cell: (i) => <Two top={i.name} sub={i.sku} /> },
            { id: "qty", header: "Ordered", align: "right", cell: (i) => qty(i.quantity) },
            {
              id: "received",
              header: "Received",
              align: "right",
              cell: (i) => {
                const left = dec(i.quantity).minus(dec(i.received_qty));
                return <Two top={qty(i.received_qty)} sub={open && left.gt(0) && `${qty(left)} to come`} />;
              },
            },
            { id: "cost", header: "Cost", align: "right", from: "sm", cell: (i) => inr(i.unit_cost) },
            { id: "gst", header: "GST", align: "right", from: "md", cell: (i) => percent(i.gst_rate) },
            {
              id: "value",
              header: "Before GST",
              align: "right",
              from: "sm",
              cell: (i) => inr(dec(i.quantity).times(dec(i.unit_cost))),
            },
          ]}
        />
        <Panel>
          <Facts
            className="grid-cols-1!"
            items={[
              ["Before GST", inr(p.taxable_total)],
              ["GST", isZero(p.tax_total) ? "None" : inr(p.tax_total)],
              [
                "Total",
                <span key="t" className="figure-type ledger-total text-xl">
                  {inr(p.grand_total)}
                </span>,
              ],
              ["Ordered on", formatTimestampDate(p.created_at, tz)],
              ["Expected", formatDate(p.expected_date)],
              ["Deliver to", p.warehouse_name],
              ["Notes", p.notes],
            ]}
          />
        </Panel>
      </div>
      <ConfirmDialog
        open={cancelling}
        onOpenChange={setCancelling}
        title={`Cancel ${p.po_no}?`}
        description="This cannot be undone. Tell the supplier yourself; BusinessOS does not notify them."
        cancelLabel="Keep order"
        confirmLabel="Cancel order"
        danger
        describeError={errorMessage}
        onConfirm={async () => {
          await api.purchaseOrders.cancel(id, intent.current());
          intent.renew();
          toast.success("Purchase order cancelled");
          refreshAll();
        }}
      />
    </AppPage>
  );
}

export function GoodsReceiptsPage() {
  const tz = useTimezone();
  const can = useCan();
  const list = useListState();
  const warehouses = useWarehouses();
  const names = new Map(warehouses.data?.map((w) => [w.id, w.name]));
  return (
    <AppPage title="Goods receipts" actions={<PurchaseActions />}>
      <PurchasesNav />
      <Filters list={list} search="Search number, supplier or bill" />
      <PagedTable
        name="goods-receipts"
        label="Goods receipts"
        list={list}
        fetch={(signal) => api.goodsReceipts.list(list.query, signal)}
        rowKey={(r) => r.id}
        empty={
          <EmptyState title="No goods received yet">
            A receipt adds stock and books the supplier's bill in one step.
          </EmptyState>
        }
        columns={[
          {
            id: "no",
            header: "Receipt",
            cell: (r) => <Two top={<DocNo no={r.receipt_no} />} sub={formatTimestampDate(r.created_at, tz)} />,
          },
          {
            id: "supplier",
            header: "Supplier",
            cell: (r) =>
              can("suppliers.read") ? (
                <TextLink to={`/suppliers/${r.supplier_id}`}>{r.supplier_name}</TextLink>
              ) : (
                r.supplier_name
              ),
          },
          {
            id: "bill",
            header: "Supplier bill",
            from: "sm",
            cell: (r) => <Two top={r.supplier_invoice_no} sub={formatDate(r.supplier_invoice_date)} />,
          },
          {
            id: "po",
            header: "Order",
            from: "lg",
            cell: (r) =>
              r.purchase_order_id && <TextLink to={`/purchases/${r.purchase_order_id}`}>Open order</TextLink>,
          },
          { id: "warehouse", header: "Warehouse", from: "lg", cell: (r) => names.get(r.warehouse_id) },
          { id: "taxable", header: "Before GST", align: "right", from: "md", cell: (r) => inr(r.taxable_total) },
          {
            id: "tax",
            header: "GST",
            align: "right",
            from: "md",
            cell: (r) => inr(dec(r.cgst_total).plus(dec(r.sgst_total)).plus(dec(r.igst_total))),
          },
          { id: "total", header: "Total", align: "right", cell: (r) => inr(r.grand_total) },
        ]}
      />
    </AppPage>
  );
}
