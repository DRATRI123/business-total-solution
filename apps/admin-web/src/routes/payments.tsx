import type { PaymentDirection } from "@businessos/api-client";
import { dec, formatDateTime, inr } from "@businessos/format";
import { Button, EmptyState } from "@businessos/ui";
import { useState } from "react";
import { api } from "../lib/api";
import { useListState } from "../lib/hooks";
import { METHODS, options } from "../lib/labels";
import { AppPage, FilterSelect, Filters, PagedTable, TextLink, Two, DocNo } from "../lib/list";
import { useCan, useTimezone } from "../lib/session-store";
import { PaymentDialog } from "./payment-dialog";

export function PaymentsPage() {
  const can = useCan();
  const tz = useTimezone();
  const list = useListState(["direction", "method"]);
  const [dialog, setDialog] = useState<PaymentDirection | null>(null);
  const canPay = can("payments.create") && can("purchases.write", "accounting.read") && can("suppliers.read");
  return (
    <AppPage
      title="Payments"
      actions={
        <>
          {canPay && <Button onClick={() => setDialog("out")}>Pay supplier</Button>}
          {can("payments.create") && can("customers.read") && (
            <Button variant="primary" data-create onClick={() => setDialog("in")}>
              Record payment
            </Button>
          )}
        </>
      }
    >
      <Filters list={list} search="Search number, party or reference">
        <FilterSelect
          list={list}
          name="direction"
          label="Direction"
          all="Received and paid"
          options={[
            ["in", "Received"],
            ["out", "Paid out"],
          ]}
        />
        <FilterSelect list={list} name="method" label="Method" all="All methods" options={options(METHODS)} />
      </Filters>
      <PagedTable
        name="payments"
        label="Payments"
        list={list}
        fetch={(signal) => api.payments.list(list.query, signal)}
        rowKey={(p) => p.id}
        empty={
          <EmptyState title="No payments yet">
            Receipts from customers and payments to suppliers appear here.
          </EmptyState>
        }
        columns={[
          {
            id: "no",
            header: "Number",
            cell: (p) => <Two top={<DocNo no={p.payment_no} />} sub={formatDateTime(p.paid_at, tz)} />,
          },
          {
            id: "party",
            header: "Party",
            cell: (p) =>
              can(p.direction === "in" ? "customers.read" : "suppliers.read") ? (
                <TextLink to={`/${p.direction === "in" ? "customers" : "suppliers"}/${p.party_id}`}>
                  {p.party_name}
                </TextLink>
              ) : (
                p.party_name
              ),
          },
          {
            id: "method",
            header: "Method",
            from: "sm",
            cell: (p) => <Two top={METHODS[p.method]} sub={p.reference} />,
          },
          { id: "by", header: "Recorded by", from: "lg", cell: (p) => <Two top={p.created_by_name} sub={p.notes} /> },
          {
            id: "account",
            header: "On account",
            align: "right",
            from: "md",
            cell: (p) => {
              const left = dec(p.amount).minus(dec(p.allocated));
              return p.direction === "in" && left.gt(0) && inr(left);
            },
          },
          {
            id: "amount",
            header: "Amount",
            align: "right",
            cell: (p) => <Two top={inr(p.amount)} sub={p.direction === "in" ? "received" : "paid out"} />,
          },
        ]}
      />
      {dialog && <PaymentDialog open onClose={() => setDialog(null)} direction={dialog} />}
    </AppPage>
  );
}
