import type { Order } from "@businessos/api-client";
import { formatDateTime, inr, isZero, percent, qty, stateLabel } from "@businessos/format";
import {
  Button,
  ConfirmDialog,
  DataTable,
  Dialog,
  DialogActions,
  EmptyState,
  ErrorState,
  Facts,
  Menu,
  Notice,
  PageSkeleton,
  Panel,
  cn,
  toast,
} from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { Check, Ban } from "lucide-react";
import { useState } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { z } from "zod";
import { api, errorMessage, refreshAll } from "../lib/api";
import { ApiFormView, CheckField, SubmitButton, TextAreaField, TextField, useApiForm } from "../lib/forms";
import { useIntent, useListState } from "../lib/hooks";
import { CHANNELS, ORDER_STATUS, options } from "../lib/labels";
import { AppPage, BackLink, DateFilter, FilterSelect, Filters, PagedTable, Status, TextLink, Two } from "../lib/list";
import { CustomerPicker } from "../lib/pickers";
import { TotalsBlock } from "../lib/quote";
import * as s from "../lib/schema";
import { useCan, useMe, useTimezone } from "../lib/session-store";

/** Customer filter that shows a name although the URL only holds the id. */
export function CustomerFilter({
  list,
}: {
  list: { filters: Record<"customer_id", string>; setFilter: (k: "customer_id", v: string) => void };
}) {
  const id = list.filters.customer_id;
  const can = useCan();
  const customer = useQuery({
    queryKey: ["customer", id],
    enabled: !!id && can("customers.read"),
    queryFn: ({ signal }) => api.customers.get(id, signal),
  });
  if (!can("customers.read")) return null;
  return (
    <span className="min-w-44 flex-1 sm:max-w-56 sm:flex-none">
      <CustomerPicker
        label={id ? (customer.data?.name ?? "Chosen customer") : null}
        placeholder="All customers"
        onPick={(c) => list.setFilter("customer_id", c.id)}
        onClear={() => list.setFilter("customer_id", "")}
      />
    </span>
  );
}

export function OrdersPage() {
  const can = useCan();
  const tz = useTimezone();
  const navigate = useNavigate();
  const list = useListState(["status", "channel", "customer_id", "from", "to"]);
  const button = can("orders.create") && (
    <Button asChild variant="primary">
      <Link to="/orders/new" data-create>
        New order
      </Link>
    </Button>
  );
  return (
    <AppPage title={can("orders.read_all") ? "Orders" : "My orders"} actions={button}>
      <Filters list={list} search="Search order number or customer">
        <FilterSelect list={list} name="status" label="Status" all="Any status" options={options(ORDER_STATUS)} />
        <FilterSelect list={list} name="channel" label="Channel" all="All channels" options={options(CHANNELS)} />
        <CustomerFilter list={list} />
        <DateFilter list={list} />
      </Filters>
      <PagedTable
        name="orders"
        label="Orders"
        list={list}
        fetch={(signal) => api.orders.list(list.query, signal)}
        rowKey={(o) => o.id}
        onOpen={(o) => void navigate(`/orders/${o.id}`)}
        empty={
          <EmptyState title="No orders yet" action={button}>
            Orders from every channel arrive here for approval.
          </EmptyState>
        }
        columns={[
          {
            id: "no",
            header: "Order",
            cell: (o) => (
              <Two
                top={<TextLink to={`/orders/${o.id}`}>{o.order_no}</TextLink>}
                sub={formatDateTime(o.ordered_at, tz)}
              />
            ),
          },
          { id: "customer", header: "Customer", cell: (o) => o.customer_name },
          { id: "channel", header: "Channel", from: "md", cell: (o) => CHANNELS[o.channel] },
          { id: "by", header: "Taken by", from: "lg", cell: (o) => o.created_by_name },
          {
            id: "status",
            header: "Status",
            from: "sm",
            cell: (o) => <Status value={o.status} labels={ORDER_STATUS} />,
          },
          { id: "total", header: "Total", align: "right", cell: (o) => inr(o.grand_total) },
        ]}
      />
    </AppPage>
  );
}

type Action = "approve" | "cancel" | "invoice" | "dispatch" | "deliver";

/** What this user may do with this order now. The server checks again. */
export function orderActions(
  o: Pick<Order, "status" | "created_by_name">,
  can: ReturnType<typeof useCan>,
  myName: string,
): Action[] {
  // The order names its creator but carries no user id. Without orders.read_all a user sees only their own orders.
  const mine = !can("orders.read_all") || o.created_by_name === myName;
  const actions: Action[] = [];
  if (o.status === "pending_approval" && can("orders.approve")) actions.push("approve");
  if (o.status === "approved" && can("invoices.create")) actions.push("invoice");
  if (o.status === "invoiced" && can("orders.fulfil")) actions.push("dispatch");
  if (o.status === "dispatched" && can("orders.fulfil")) actions.push("deliver");
  const cancellable = o.status === "pending_approval" || o.status === "approved";
  if (cancellable && (can("orders.approve") || (mine && can("orders.create") && o.status === "pending_approval")))
    actions.push("cancel");
  return actions;
}
const ACTION_LABELS: Record<Action, string> = {
  approve: "Approve",
  cancel: "Cancel order",
  invoice: "Create invoice",
  dispatch: "Dispatch",
  deliver: "Mark delivered",
};

const STEPS = ["pending_approval", "approved", "invoiced", "dispatched", "delivered"] as const;

function Progress({ order }: { order: Order }) {
  const tz = useTimezone();
  if (order.status === "cancelled") {
    return (
      <Notice tone="wait" title="This order was cancelled" className="mb-5">
        {order.cancel_reason}
      </Notice>
    );
  }
  const at = STEPS.indexOf(order.status);
  const when = [order.ordered_at, order.approved_at, null, order.shipment?.dispatched_at, order.shipment?.delivered_at];
  const text = ["Placed", "Approved", "Invoiced", "Dispatched", "Delivered"];
  return (
    <ol aria-label="Progress" className="mb-6 grid grid-cols-5 gap-1">
      {STEPS.map((step, i) => {
        const done = i <= at;
        return (
          <li key={step} aria-current={i === at ? "step" : undefined}>
            <span aria-hidden className={cn("mb-1.5 block h-1 rounded-sm", done ? "bg-brand" : "bg-line")} />
            <span className={cn("flex items-center gap-1 text-sm", done ? "font-[600]" : "text-ink-3")}>
              {done && <Check aria-hidden className="hidden size-3.5 sm:block" strokeWidth={2.5} />}
              <span className="truncate">{text[i]}</span>
              {done && <span className="sr-only">, done</span>}
            </span>
            <span className="hidden text-xs text-ink-3 sm:block">{formatDateTime(when[i], tz)}</span>
          </li>
        );
      })}
    </ol>
  );
}

export function OrderPage() {
  const { id = "" } = useParams();
  const can = useCan();
  const me = useMe();
  const tz = me.organization.timezone;
  const navigate = useNavigate();
  const intent = useIntent();
  const order = useQuery({ queryKey: ["order", id], queryFn: ({ signal }) => api.orders.get(id, signal) });
  const [dialog, setDialog] = useState<Action | null>(null);
  const o = order.data;
  if (!o)
    return order.error ? <ErrorState error={order.error} onRetry={() => void order.refetch()} /> : <PageSkeleton />;

  const actions = orderActions(o, can, me.user.full_name);
  const main = actions.find((a) => a !== "cancel");
  const close = () => setDialog(null);
  const openChange = (open: boolean) => {
    if (!open) close();
  };

  return (
    <AppPage
      title={o.order_no}
      back={<BackLink to="/orders">Orders</BackLink>}
      meta={
        <>
          <Status value={o.status} labels={ORDER_STATUS} />
          {can("customers.read") ? (
            <TextLink to={`/customers/${o.customer_id}`}>{o.customer_name}</TextLink>
          ) : (
            <span>{o.customer_name}</span>
          )}
          <span>{CHANNELS[o.channel]}</span>
        </>
      }
      actions={
        <>
          {o.invoice_id && can("invoices.read", "pos.sell") && (
            <Button asChild>
              <Link to={`/invoices/${o.invoice_id}`}>Open invoice</Link>
            </Button>
          )}
          {main && (
            <Button variant="primary" onClick={() => setDialog(main)}>
              {ACTION_LABELS[main]}
            </Button>
          )}
          {actions.includes("cancel") && (
            <Menu
              label="More actions"
              items={[{ label: ACTION_LABELS.cancel, icon: Ban, danger: true, onSelect: () => setDialog("cancel") }]}
            />
          )}
        </>
      }
    >
      <Progress order={o} />
      <div className="grid items-start gap-5 xl:grid-cols-[minmax(0,1fr)_20rem]">
        <DataTable
          label="Items"
          rows={o.items}
          rowKey={(i) => i.id}
          columns={[
            {
              id: "item",
              header: "Item",
              cell: (i) => (
                <Two top={i.description} sub={[i.sku, i.hsn_code && `HSN ${i.hsn_code}`].filter(Boolean).join(", ")} />
              ),
            },
            { id: "qty", header: "Quantity", align: "right", cell: (i) => qty(i.quantity) },
            {
              id: "price",
              header: "Price",
              align: "right",
              from: "sm",
              cell: (i) => <Two top={inr(i.unit_price)} sub={i.price_includes_tax ? "with GST" : "plus GST"} />,
            },
            {
              id: "disc",
              header: "Discount",
              align: "right",
              from: "md",
              cell: (i) => !isZero(i.discount_percent) && percent(i.discount_percent),
            },
            { id: "taxable", header: "Taxable", align: "right", from: "lg", cell: (i) => inr(i.taxable) },
            { id: "gst", header: "GST", align: "right", from: "md", cell: (i) => percent(i.gst_rate) },
            { id: "total", header: "Total", align: "right", cell: (i) => inr(i.line_total) },
          ]}
        />
        <div className="flex flex-col gap-5">
          <Panel>
            <TotalsBlock totals={o.totals} />
          </Panel>
          <Panel title="Details">
            <Facts
              className="grid-cols-1!"
              items={[
                ["Invoice", o.invoice_no],
                ["Taken by", o.created_by_name],
                ["Ordered", formatDateTime(o.ordered_at, tz)],
                ["Ships from", o.warehouse_name],
                ["Place of supply", stateLabel(o.place_of_supply)],
                ["Marketplace order", o.external_ref],
                ["Carrier", o.shipment && [o.shipment.carrier, o.shipment.tracking_no].filter(Boolean).join(", ")],
                ["Notes", o.notes],
              ]}
            />
          </Panel>
        </div>
      </div>

      <Dialog
        open={dialog === "approve"}
        onOpenChange={openChange}
        title={`Approve ${o.order_no}`}
        description={`${o.customer_name}, ${inr(o.totals.grand_total)}`}
      >
        <ApproveForm order={o} onDone={close} />
      </Dialog>
      <Dialog
        open={dialog === "cancel"}
        onOpenChange={openChange}
        title={`Cancel ${o.order_no}?`}
        description="This cannot be undone. Reserved stock becomes available again."
      >
        <CancelForm order={o} onDone={close} />
      </Dialog>
      <Dialog open={dialog === "dispatch"} onOpenChange={openChange} title={`Dispatch ${o.order_no}`}>
        <DispatchForm order={o} onDone={close} />
      </Dialog>
      <ConfirmDialog
        open={dialog === "invoice"}
        onOpenChange={openChange}
        title="Create the invoice?"
        description={`${inr(o.totals.grand_total)} for ${o.customer_name}. The stock leaves ${o.warehouse_name}, and an issued GST invoice can only be corrected with a return.`}
        confirmLabel="Create invoice"
        describeError={errorMessage}
        onConfirm={async () => {
          const invoice = await api.orders.invoice(id, intent.current());
          intent.renew();
          toast.success(`Invoice ${invoice.invoice_no} created`);
          refreshAll();
          if (can("invoices.read")) void navigate(`/invoices/${invoice.id}`);
        }}
      />
      <ConfirmDialog
        open={dialog === "deliver"}
        onOpenChange={openChange}
        title="Mark as delivered?"
        description={`${o.order_no} for ${o.customer_name}${o.shipment ? `, sent with ${o.shipment.carrier}` : ""}.`}
        confirmLabel="Mark delivered"
        describeError={errorMessage}
        onConfirm={async () => {
          await api.orders.deliver(id, intent.current());
          intent.renew();
          toast.success("Order delivered");
          refreshAll();
        }}
      />
    </AppPage>
  );
}

function ApproveForm({ order, onDone }: { order: Order; onDone: () => void }) {
  const can = useCan();
  const customer = useQuery({
    queryKey: ["customer", order.customer_id],
    enabled: can("customers.read"),
    queryFn: ({ signal }) => api.customers.get(order.customer_id, signal),
  });
  const state = useApiForm({
    schema: z.object({ override_credit: z.boolean() }),
    defaults: { override_credit: false },
    submit: (v, intent) => api.orders.approve(order.id, v, intent),
    success: `${order.order_no} approved`,
    onDone,
  });
  const c = customer.data;
  return (
    <ApiFormView state={state}>
      <p>Approval reserves the stock and counts the order against the customer's credit.</p>
      {c && (
        <Facts
          items={[
            ["Outstanding", inr(c.outstanding)],
            ["Credit limit", c.credit_limit == null ? "No limit" : inr(c.credit_limit)],
            ["Credit days", c.credit_days],
          ]}
        />
      )}
      {c && c.status !== "approved" && (
        <Notice tone="wait">
          {c.name} is not an approved customer yet. <TextLink to={`/customers/${c.id}`}>Open customer</TextLink>
        </Notice>
      )}
      {can("orders.override_credit") && (
        <CheckField
          name="override_credit"
          label="Approve even if it goes over the credit limit"
          hint="Recorded in the audit log."
        />
      )}
      <DialogActions>
        <SubmitButton state={state}>Approve order</SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}

function CancelForm({ order, onDone }: { order: Order; onDone: () => void }) {
  const state = useApiForm({
    schema: z.object({ reason: s.text(500) }),
    defaults: { reason: "" },
    submit: (v, intent) => api.orders.cancel(order.id, v.reason, intent),
    success: `${order.order_no} cancelled`,
    onDone,
  });
  return (
    <ApiFormView state={state}>
      <TextAreaField name="reason" label="Reason" required autoFocus />
      <DialogActions>
        <Button onClick={onDone}>Keep order</Button>
        <Button type="submit" variant="danger" pending={state.pending}>
          Cancel order
        </Button>
      </DialogActions>
    </ApiFormView>
  );
}

function DispatchForm({ order, onDone }: { order: Order; onDone: () => void }) {
  const state = useApiForm({
    schema: z.object({ carrier: s.text(120), tracking_no: s.optionalText(120) }),
    defaults: { carrier: "", tracking_no: "" },
    submit: (v, intent) => api.orders.dispatch(order.id, v, intent),
    success: `${order.order_no} dispatched`,
    onDone,
  });
  return (
    <ApiFormView state={state}>
      <TextField name="carrier" label="Carrier" hint="Courier, transporter, or your own vehicle." required autoFocus />
      <TextField name="tracking_no" label="Tracking or LR number" />
      <DialogActions>
        <SubmitButton state={state}>Dispatch order</SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}
