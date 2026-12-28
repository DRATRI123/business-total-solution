import type { Customer } from "@businessos/api-client";
import { formatDate, formatDateTime, today, utcToZoned, zonedToUtc } from "@businessos/format";
import { Button, Dialog, DialogActions, EmptyState } from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { z } from "zod";
import { api } from "../lib/api";
import { ApiFormView, CustomField, FormGrid, SubmitButton, TextAreaField, TextField, useApiForm } from "../lib/forms";
import { useListState } from "../lib/hooks";
import { AppPage, DateFilter, FilterSelect, Filters, PagedTable, TextLink, Two } from "../lib/list";
import { CustomerPicker } from "../lib/pickers";
import * as s from "../lib/schema";
import { useCan, useTimezone } from "../lib/session-store";
import { CustomerFilter } from "./orders";

export function VisitsPage() {
  const can = useCan();
  const tz = useTimezone();
  const list = useListState(["user_id", "customer_id", "from", "to"]);
  const [logging, setLogging] = useState(false);
  const everyone = can("visits.read_all");
  const users = useQuery({
    queryKey: ["users", "all"],
    enabled: everyone && can("users.read"),
    queryFn: ({ signal }) => api.users.list({ per_page: 200 }, signal),
  });
  return (
    <AppPage
      title={everyone ? "Field visits" : "My visits"}
      actions={
        can("customers.read") && (
          <Button variant="primary" data-create onClick={() => setLogging(true)}>
            Log a visit
          </Button>
        )
      }
    >
      <Filters list={list}>
        {users.data && (
          <FilterSelect
            list={list}
            name="user_id"
            label="Person"
            all="Everyone"
            options={users.data.items.map((u) => [u.id, u.full_name] as const)}
          />
        )}
        <CustomerFilter list={list} />
        <DateFilter list={list} />
      </Filters>
      <PagedTable
        name="visits"
        label="Visits"
        list={list}
        fetch={(signal) => api.visits.list(list.query, signal)}
        rowKey={(v) => v.id}
        empty={
          <EmptyState title="No visits yet">Visits logged here or in the field app are listed by date.</EmptyState>
        }
        columns={[
          { id: "when", header: "When", className: "whitespace-nowrap", cell: (v) => formatDateTime(v.visited_at, tz) },
          {
            id: "customer",
            header: "Customer",
            cell: (v) =>
              can("customers.read") ? (
                <TextLink to={`/customers/${v.customer_id}`}>{v.customer_name}</TextLink>
              ) : (
                v.customer_name
              ),
          },
          ...(everyone
            ? [{ id: "by", header: "By", from: "md" as const, cell: (v: { user_name: string }) => v.user_name }]
            : []),
          { id: "purpose", header: "Purpose", from: "sm", cell: (v) => <Two top={v.purpose} sub={v.outcome} /> },
          { id: "notes", header: "Notes", from: "lg", className: "max-w-sm", cell: (v) => v.notes },
          { id: "next", header: "Next visit", from: "md", cell: (v) => formatDate(v.next_visit_date) },
          {
            id: "order",
            header: "Order",
            from: "lg",
            cell: (v) =>
              v.order_id && can("orders.read") && <TextLink to={`/orders/${v.order_id}`}>Open order</TextLink>,
          },
        ]}
      />
      <Dialog open={logging} onOpenChange={setLogging} title="Log a visit">
        <VisitForm onDone={() => setLogging(false)} />
      </Dialog>
    </AppPage>
  );
}

function VisitForm({ onDone }: { onDone: () => void }) {
  const tz = useTimezone();
  const [customer, setCustomer] = useState<Customer | null>(null);
  const [now] = useState(() => utcToZoned(new Date(), tz));
  const state = useApiForm({
    schema: z.object({
      customer_id: s.id("Choose a customer"),
      visited_at: z.string().min(1, "Required"),
      purpose: s.text(200),
      outcome: s.optionalText(500),
      notes: s.optionalText(2000),
      next_visit_date: s.optionalDate,
    }),
    defaults: { customer_id: "", visited_at: now, purpose: "", outcome: "", notes: "", next_visit_date: "" },
    submit: (v, intent) => api.visits.create({ ...v, id: intent, visited_at: zonedToUtc(v.visited_at, tz) }),
    success: "Visit logged",
    onDone,
  });
  return (
    <ApiFormView state={state}>
      <CustomField name="customer_id" label="Customer" required>
        {({ onChange, ref }) => (
          <CustomerPicker
            label={customer?.name ?? null}
            triggerRef={ref}
            onPick={(c) => {
              setCustomer(c);
              onChange(c.id);
            }}
          />
        )}
      </CustomField>
      <FormGrid>
        <TextField name="visited_at" label="Date and time" type="datetime-local" max={now} required />
        <TextField name="next_visit_date" label="Next visit" type="date" min={today(tz)} />
      </FormGrid>
      <TextField name="purpose" label="Purpose" placeholder="Product detailing, order follow-up, collection" required />
      <TextField name="outcome" label="Outcome" />
      <TextAreaField name="notes" label="Notes" />
      <DialogActions>
        <SubmitButton state={state}>Log visit</SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}
