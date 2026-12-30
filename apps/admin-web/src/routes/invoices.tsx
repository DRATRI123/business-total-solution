import { priceNote } from "../lib/invoice";
import type { CreditNote, Invoice } from "@businessos/api-client";
import {
  dec,
  formatDate,
  formatExpiry,
  formatTimestampDate,
  inr,
  isDecimal,
  isZero,
  percent,
  qty,
  stateLabel,
} from "@businessos/format";
import {
  Button,
  DataTable,
  Dialog,
  DialogActions,
  EmptyState,
  ErrorState,
  Facts,
  Notice,
  PageSkeleton,
  Panel,
  Stat,
  StatBand,
  type Column,
} from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { Printer } from "lucide-react";
import { useState } from "react";
import { useWatch } from "react-hook-form";
import { Link, useNavigate, useParams } from "react-router";
import { z } from "zod";
import { api } from "../lib/api";
import { ApiFormView, CheckField, DecimalField, SubmitButton, TextAreaField, useApiForm } from "../lib/forms";
import { useListState } from "../lib/hooks";
import { PAYMENT_STATUS, options } from "../lib/labels";
import {
  AppPage,
  BackLink,
  DateFilter,
  FilterSelect,
  Filters,
  PagedTable,
  SectionNav,
  Status,
  TextLink,
  Two,
  DocNo,
} from "../lib/list";
import { TotalsBlock } from "../lib/quote";
import * as s from "../lib/schema";
import { useCan, useTimezone } from "../lib/session-store";
import { CustomerFilter } from "./orders";
import { AdvanceForInvoice } from "./advance";
import { PaymentDialog } from "./payment-dialog";

function InvoicesNav() {
  const can = useCan();
  return (
    <SectionNav
      label="Invoice pages"
      items={[
        ["/invoices", "Invoices", true],
        ["/credit-notes", "Credit notes", can("invoices.read")],
      ]}
    />
  );
}

export function InvoicesPage() {
  const can = useCan();
  const navigate = useNavigate();
  const list = useListState(["payment_status", "customer_id", "from", "to"]);
  return (
    <AppPage title={can("invoices.read") ? "Invoices" : "My counter bills"}>
      <InvoicesNav />
      <Filters list={list} search="Search invoice number or customer">
        <FilterSelect
          list={list}
          name="payment_status"
          label="Payment"
          all="Any payment status"
          options={options(PAYMENT_STATUS)}
        />
        <CustomerFilter list={list} />
        <DateFilter list={list} />
      </Filters>
      <PagedTable
        name="invoices"
        label="Invoices"
        list={list}
        fetch={(signal) => api.invoices.list(list.query, signal)}
        rowKey={(i) => i.id}
        onOpen={(i) => void navigate(`/invoices/${i.id}`)}
        empty={
          <EmptyState title="No invoices yet">
            Invoices are created from approved orders{can("pos.sell") && ", and by every counter sale"}.
          </EmptyState>
        }
        columns={[
          {
            id: "no",
            header: "Invoice",
            cell: (i) => (
              <Two
                top={
                  <TextLink to={`/invoices/${i.id}`}>
                    <DocNo no={i.invoice_no} />
                  </TextLink>
                }
                sub={formatDate(i.invoice_date)}
              />
            ),
          },
          { id: "customer", header: "Customer", cell: (i) => i.customer_name },
          { id: "due", header: "Due", from: "md", cell: (i) => formatDate(i.due_date) },
          {
            id: "status",
            header: "Payment",
            from: "sm",
            cell: (i) => <Status value={i.payment_status} labels={PAYMENT_STATUS} />,
          },
          { id: "total", header: "Total", align: "right", from: "sm", cell: (i) => inr(i.grand_total) },
          { id: "left", header: "Amount due", align: "right", cell: (i) => inr(i.amount_due) },
        ]}
      />
    </AppPage>
  );
}

export function InvoicePage() {
  const { id = "" } = useParams();
  const can = useCan();
  const tz = useTimezone();
  const invoice = useQuery({ queryKey: ["invoice", id], queryFn: ({ signal }) => api.invoices.get(id, signal) });
  const [dialog, setDialog] = useState<"payment" | "return" | null>(null);
  const i = invoice.data;
  if (!i)
    return invoice.error ? (
      <ErrorState error={invoice.error} onRetry={() => void invoice.refetch()} />
    ) : (
      <PageSkeleton />
    );
  const returnable = i.items.some((l) => dec(l.quantity).gt(dec(l.returned_qty)));
  return (
    <AppPage
      title={i.invoice_no}
      back={<BackLink to="/invoices">Invoices</BackLink>}
      meta={
        <>
          <Status value={i.payment_status} labels={PAYMENT_STATUS} />
          {can("customers.read") ? (
            <TextLink to={`/customers/${i.customer_id}`}>{i.buyer.name}</TextLink>
          ) : (
            <span>{i.buyer.name}</span>
          )}
          {can("orders.read") && <TextLink to={`/orders/${i.order_id}`}>Order</TextLink>}
        </>
      }
      actions={
        <>
          {returnable && can("returns.create") && <Button onClick={() => setDialog("return")}>Return goods</Button>}
          <Button asChild>
            <Link to={`/invoices/${id}/print`}>
              <Printer aria-hidden className="size-4" /> Print
            </Link>
          </Button>
          {!isZero(i.amount_due) && can("payments.create") && (
            <Button variant="primary" onClick={() => setDialog("payment")}>
              Record payment
            </Button>
          )}
        </>
      }
    >
      <StatBand className="mb-5">
        <Stat label="Total" value={inr(i.totals.grand_total)} />
        <Stat label="Settled" value={inr(i.amount_settled)} />
        <Stat
          label="Amount due"
          value={inr(i.amount_due)}
          note={isZero(i.amount_due) ? undefined : `by ${formatDate(i.due_date)}`}
        />
        <Stat label="Invoice date" value={formatDate(i.invoice_date)} />
      </StatBand>
      <AdvanceForInvoice invoice={i} />
      <div className="grid items-start gap-5 xl:grid-cols-[minmax(0,1fr)_20rem]">
        <div className="flex min-w-0 flex-col gap-5">
          <DataTable
            label="Items"
            rows={i.items}
            rowKey={(l) => l.id}
            columns={[
              {
                id: "item",
                header: "Item",
                cell: (l) => (
                  <Two
                    top={l.description}
                    sub={[
                      l.hsn_code && `HSN ${l.hsn_code}`,
                      l.batch_no && `Batch ${l.batch_no}`,
                      l.expiry_date && `Exp ${formatExpiry(l.expiry_date)}`,
                    ]
                      .filter(Boolean)
                      .join(", ")}
                  />
                ),
              },
              {
                id: "qty",
                header: "Quantity",
                align: "right",
                cell: (l) => (
                  <Two top={qty(l.quantity)} sub={!isZero(l.returned_qty) && `${qty(l.returned_qty)} returned`} />
                ),
              },
              {
                id: "price",
                header: "Price",
                align: "right",
                from: "sm",
                cell: (l) => <Two top={inr(l.unit_price)} sub={priceNote(l)} />,
              },

              { id: "taxable", header: "Taxable", align: "right", from: "md", cell: (l) => inr(l.taxable) },
              { id: "gst", header: "GST", align: "right", from: "md", cell: (l) => percent(l.gst_rate) },
              { id: "total", header: "Total", align: "right", cell: (l) => inr(l.line_total) },
            ]}
          />
          {i.credit_notes.length > 0 && (
            <section>
              <h2 className="title-type mb-2 text-lg">Credit notes</h2>
              <DataTable
                label="Credit notes"
                rows={i.credit_notes}
                rowKey={(c) => c.id}
                columns={[
                  {
                    id: "no",
                    header: "Credit note",
                    cell: (c) => (
                      <Two top={<DocNo no={c.credit_note_no} />} sub={formatTimestampDate(c.created_at, tz)} />
                    ),
                  },
                  { id: "reason", header: "Reason", cell: (c) => c.reason },
                  CREDIT_AMOUNT,
                ]}
              />
            </section>
          )}
        </div>
        <div className="flex flex-col gap-5">
          <Panel>
            <TotalsBlock totals={i.totals} />
          </Panel>
          <Panel title="Billed to">
            <Facts
              className="grid-cols-1!"
              items={[
                ["Name", i.buyer.name],
                ["GSTIN", i.buyer.gstin ?? "Not registered"],
                ["Address", i.buyer.address],
                ["Place of supply", stateLabel(i.place_of_supply)],
                ["Drug licence", i.buyer.drug_license_no],
              ]}
            />
          </Panel>
        </div>
      </div>
      {dialog === "payment" && (
        <PaymentDialog
          open
          onClose={() => setDialog(null)}
          kind="receipt"
          party={{ id: i.customer_id, name: i.buyer.name }}
          invoice={{ id, invoice_no: i.invoice_no, amount_due: i.amount_due }}
        />
      )}
      <Dialog
        open={dialog === "return"}
        onOpenChange={(o) => !o && setDialog(null)}
        title={`Return goods from ${i.invoice_no}`}
        description="Creates a GST credit note. This cannot be undone."
        size="lg"
      >
        <ReturnForm invoice={i} onDone={() => setDialog(null)} />
      </Dialog>
    </AppPage>
  );
}

/** What the invoice did not need becomes the customer's advance. */
const CREDIT_AMOUNT: Column<CreditNote> = {
  id: "total",
  header: "Amount",
  align: "right",
  cell: (c) => {
    const rest = dec(c.grand_total).minus(dec(c.settled_on_invoice));
    return <Two top={inr(c.grand_total)} sub={rest.gt(0) && `${inr(rest)} to advance`} />;
  },
};

const returnSchema = z
  .object({
    reason: s.text(500),
    items: z.array(
      z.object({
        invoice_item_id: z.string(),
        left: z.string(),
        quantity: s.optionalDecimal({ places: 3 }),
        restock: z.boolean(),
      }),
    ),
  })
  .superRefine((v, ctx) => {
    v.items.forEach((l, i) => {
      if (l.quantity && dec(l.quantity).gt(dec(l.left)))
        ctx.addIssue({ code: "custom", path: ["items", i, "quantity"], message: `At most ${qty(l.left)}` });
    });
  });

function ReturnForm({ invoice, onDone }: { invoice: Invoice; onDone: () => void }) {
  const [lines] = useState(() =>
    invoice.items
      .map((l) => ({ ...l, left: dec(l.quantity).minus(dec(l.returned_qty)).toFixed() }))
      .filter((l) => dec(l.left).gt(0)),
  );
  const state = useApiForm({
    schema: returnSchema,
    defaults: {
      reason: "",
      items: lines.map((l) => ({ invoice_item_id: l.id, left: l.left, quantity: "", restock: true })),
    },
    submit: (v, intent) => {
      const items = v.items
        .filter((l) => l.quantity && !isZero(l.quantity))
        .map(({ invoice_item_id, quantity, restock }) => ({ invoice_item_id, quantity: quantity!, restock }));
      if (items.length === 0) return Promise.reject(new Error("Enter the quantity returned for at least one item."));
      return api.invoices.return(invoice.id, { reason: v.reason, items }, intent);
    },
    success: (c) => {
      const rest = dec(c.grand_total).minus(dec(c.settled_on_invoice));
      return `Credit note ${c.credit_note_no} for ${inr(c.grand_total)} created${rest.gt(0) ? `, ${inr(rest)} added to the customer's advance` : ""}`;
    },
    onDone,
  });
  const items = useWatch({ control: state.form.control, name: "items" });
  return (
    <ApiFormView state={state}>
      <DataTable
        label="Items to return"
        rows={lines}
        rowKey={(l) => l.id}
        columns={[
          {
            id: "item",
            header: "Item",
            cell: (l) => (
              <Two
                top={l.description}
                sub={[l.batch_no && `Batch ${l.batch_no}`, `${qty(l.left)} can be returned`].filter(Boolean).join(", ")}
              />
            ),
          },
          {
            id: "qty",
            header: "Returned",
            align: "right",
            className: "w-28",
            cell: (l, i) => (
              <DecimalField
                name={`items.${i}.quantity`}
                label={`Returned quantity of ${l.description}`}
                hideLabel
                placeholder="0"
              />
            ),
          },
          {
            id: "restock",
            header: "Goods",
            className: "min-w-36",
            cell: (_, i) => {
              const q = items[i]?.quantity ?? "";
              return (
                <CheckField
                  name={`items.${i}.restock`}
                  label="Back to stock"
                  disabled={!isDecimal(q) || isZero(q)}
                  className="pt-1.5"
                />
              );
            },
          },
        ]}
      />
      <Button
        size="sm"
        className="self-start"
        onClick={() =>
          lines.forEach((l, i) =>
            state.form.setValue(`items.${i}.quantity`, l.left, { shouldDirty: true, shouldValidate: true }),
          )
        }
      >
        Return everything
      </Button>
      <Notice>Untick “Back to stock” for damaged or expired goods, so that they are not sold again.</Notice>
      <TextAreaField name="reason" label="Reason" required rows={2} />
      <DialogActions>
        <SubmitButton state={state}>Create credit note</SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}

export function CreditNotesPage() {
  const list = useListState();
  const tz = useTimezone();
  return (
    <AppPage title="Credit notes">
      <InvoicesNav />
      <Filters list={list} search="Search number, invoice or customer" />
      <PagedTable
        name="credit-notes"
        label="Credit notes"
        list={list}
        fetch={(signal) => api.creditNotes(list.query, signal)}
        rowKey={(c) => c.id}
        empty={<EmptyState title="No credit notes yet">Returning goods from an invoice creates one.</EmptyState>}
        columns={[
          {
            id: "no",
            header: "Credit note",
            cell: (c) => <Two top={<DocNo no={c.credit_note_no} />} sub={formatTimestampDate(c.created_at, tz)} />,
          },
          {
            id: "invoice",
            header: "Invoice",
            cell: (c) => (
              <TextLink to={`/invoices/${c.invoice_id}`}>
                <DocNo no={c.invoice_no} />
              </TextLink>
            ),
          },
          { id: "customer", header: "Customer", from: "sm", cell: (c) => c.customer_name },
          { id: "reason", header: "Reason", from: "md", cell: (c) => c.reason },
          { id: "taxable", header: "Taxable", align: "right", from: "lg", cell: (c) => inr(c.taxable_total) },
          {
            id: "round",
            header: "Round off",
            align: "right",
            from: "xl",
            cell: (c) => !isZero(c.round_off) && inr(c.round_off),
          },
          CREDIT_AMOUNT,
        ]}
      />
    </AppPage>
  );
}
