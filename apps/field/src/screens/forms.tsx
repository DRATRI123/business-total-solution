/** Each form makes a new record, or corrects a refused one when `record` is given. */
import type { CustomerInput } from "@businessos/api-client";
import { STATES, dec, inr, isDecimal, stateLabel, utcToZoned, zonedToUtc } from "@businessos/format";
import {
  Button,
  DecimalInput,
  EmptyState,
  Field,
  Input,
  Notice,
  PageHeader,
  Panel,
  Select,
  Textarea,
} from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { useRef, useState, type ReactNode } from "react";
import { useNavigate, useSearchParams } from "react-router";
import { refresh, useOrderQuote, useSession, useTimezone } from "../lib/data";
import { Problem, blank, tell, useForm } from "../lib/form";
import { CUSTOMER_TYPES, METHODS, ORDER_CHANNELS, explain, options } from "../lib/labels";
import { native, type Draft, type DraftOf, type LocalRecord } from "../lib/native";
import {
  CustomerPicker,
  LinesTable,
  Scanner,
  TotalsBlock,
  addItem,
  toItems,
  toLines,
  type Line,
  type Party,
} from "./parts";

export type RecordOf<K extends Draft["kind"]> = LocalRecord & DraftOf<K>;

/** Saves on this device and goes on to the record. */
function useSave(record: LocalRecord | undefined) {
  const navigate = useNavigate();
  return async (draft: Draft, message: string) => {
    const saved = record ? await native.retry(record.id, draft) : await native.save(draft);
    tell(message);
    refresh();
    // Going back must not open the finished form again.
    void navigate(draft.kind === "customer.create" ? `/customers/${saved.id}` : `/records/${saved.id}`, {
      replace: true,
    });
  };
}

/** The customer of the link (`?customer=`) or of the record, until another one is picked. */
function useCustomer(record?: LocalRecord) {
  const [params] = useSearchParams();
  const id = record ? record.customer_id : params.get("customer");
  const [picked, setPicked] = useState<Party | null>(null);
  const start = useQuery({ queryKey: ["customer", id], queryFn: () => native.customer(id!), enabled: !!id });
  const chosen = picked ?? start.data ?? null;
  // Up-to-date balance, also after a sync.
  const details = useQuery({
    queryKey: ["customer", chosen?.id],
    queryFn: () => native.customer(chosen!.id),
    enabled: !!chosen,
  });
  return { chosen, details: details.data, setPicked };
}

const Form = ({ title, children }: { title: string; children: ReactNode }) => (
  <div className="mx-auto max-w-xl">
    <PageHeader title={title} />
    {children}
  </div>
);

const needCustomer = (c: Party | null) => {
  if (!c) throw new Error("Choose a customer.");
  return c.id;
};

export function OrderPage({ record }: { record?: RecordOf<"order.create"> }) {
  const old = record?.payload;
  const { chosen, setPicked } = useCustomer(record);
  const save = useSave(record);
  const [lines, setLines] = useState<Line[]>(() => (record && old ? toLines(record, old.items) : []));
  const scanRef = useRef<HTMLInputElement>(null);
  const items = toItems(lines);
  const f = useForm({ channel: old?.channel ?? "mr", notes: old?.notes ?? "" }, async (v, id) => {
    if (!items) throw new Error("Add at least one product with a quantity.");
    const payload = {
      ...old,
      id,
      channel: v.channel,
      customer_id: needCustomer(chosen),
      notes: blank(v.notes),
      items,
    };
    await save({ kind: "order.create", payload }, "Order saved");
  });
  const { quote, current, error } = useOrderQuote(
    items && chosen
      ? { channel: f.values.channel, customer_id: chosen.id, warehouse_id: old?.warehouse_id, items }
      : null,
  );
  return (
    <>
      <PageHeader title={record ? "Correct order" : "Take order"} />
      <div className="grid items-start gap-5 lg:grid-cols-[minmax(0,1fr)_23rem]">
        <div className="flex min-w-0 flex-col gap-4">
          <Field label="Customer" required>
            <CustomerPicker value={chosen} onPick={setPicked} />
          </Field>
          <Scanner inputRef={scanRef} onAdd={(hit) => setLines((l) => addItem(l, hit))} />
          <LinesTable
            lines={lines}
            quoted={quote?.lines}
            short={quote?.short ?? []}
            current={current}
            onChange={setLines}
            scanRef={scanRef}
            empty={<EmptyState title="No products yet">Type a product name and press Enter.</EmptyState>}
          />
        </div>
        <form {...f.form}>
          <Panel>
            <div className="flex flex-col gap-4">
              <Field label="Order type" hint="It can decide the price list">
                <Select {...f.bind("channel")} options={options(ORDER_CHANNELS as Record<string, string>)} />
              </Field>
              <Field label="Notes">
                <Textarea maxLength={2000} rows={2} {...f.bind("notes")} />
              </Field>
              {error ? (
                <Problem>{explain(error)}</Problem>
              ) : (
                quote && (
                  <>
                    <TotalsBlock totals={quote.totals} stale={!current} />
                    <p className="flex justify-between text-ink-2">
                      <span>Credit left now</span>
                      <span className="num">
                        {quote.credit_available == null ? "No limit" : inr(quote.credit_available)}
                      </span>
                    </p>
                    {current && quote.over_credit && (
                      <Notice tone="wait">
                        This order is above the credit that is left. The office may not approve it.
                      </Notice>
                    )}
                    {current && quote.short.length > 0 && (
                      <Notice tone="wait">Some items are short in stock. Delivery may take longer.</Notice>
                    )}
                  </>
                )
              )}
              <Problem>{f.problem}</Problem>
              <Button type="submit" variant="primary" size="lg" pending={f.pending} disabled={!chosen || !items}>
                {record ? "Send again" : "Save order"}
              </Button>
              <p className="text-sm text-ink-3">The server prices the order when it arrives.</p>
            </div>
          </Panel>
        </form>
      </div>
    </>
  );
}

export function PaymentPage({ record }: { record?: RecordOf<"payment.create"> }) {
  const old = record?.payload;
  const tz = useTimezone();
  const { chosen, details, setPicked } = useCustomer(record);
  const save = useSave(record);
  const f = useForm(
    {
      amount: old ? dec(old.amount).toFixed() : "",
      method: old?.method ?? "cash",
      reference: old?.reference ?? "",
      notes: old?.notes ?? "",
      paid_at: old?.paid_at ? utcToZoned(new Date(old.paid_at), tz) : "",
    },
    async (v, id) => {
      const payload = {
        ...old,
        id,
        paid_at: v.paid_at ? zonedToUtc(v.paid_at, tz) : null,
        direction: "in" as const,
        party_id: needCustomer(chosen),
        method: v.method,
        amount: v.amount.trim(),
        reference: blank(v.reference),
        notes: blank(v.notes),
        // Only the office sees which invoices are open.
        allocations: null,
      };
      await save({ kind: "payment.create", payload }, "Payment saved");
    },
    (v): { amount?: string } => (isDecimal(v.amount) ? {} : { amount: "Enter an amount, for example 1500." }),
  );
  return (
    <Form title={record ? "Correct payment" : "Collect payment"}>
      <form {...f.form} className="flex flex-col gap-4">
        <Problem>{f.problem}</Problem>
        <Field
          label="Customer"
          hint={details && `Owes ${inr(details.estimated_outstanding)} by the last sync and your own records`}
          required
        >
          <CustomerPicker value={chosen} onPick={setPicked} />
        </Field>
        <Field label="Amount" error={f.error("amount")} required>
          <DecimalInput prefix="₹" {...f.bind("amount")} />
        </Field>
        {record && (
          <Field label="Received" error={f.error("paid_at")} required>
            <Input type="datetime-local" {...f.bind("paid_at")} />
          </Field>
        )}
        <Field label="Paid by" required>
          <Select {...f.bind("method")} options={options(METHODS)} />
        </Field>
        {f.values.method !== "cash" && (
          <Field label={f.values.method === "cheque" ? "Cheque number" : "Reference"} error={f.error("reference")}>
            <Input maxLength={200} {...f.bind("reference")} />
          </Field>
        )}
        <Field label="Notes" error={f.error("notes")}>
          <Textarea maxLength={2000} rows={2} {...f.bind("notes")} />
        </Field>
        <Button type="submit" variant="primary" size="lg" pending={f.pending}>
          {record ? "Send again" : "Save payment"}
        </Button>
      </form>
    </Form>
  );
}

export function VisitPage({ record }: { record?: RecordOf<"visit.create"> }) {
  const old = record?.payload;
  const [params] = useSearchParams();
  const tz = useTimezone();
  const { chosen, setPicked } = useCustomer(record);
  const save = useSave(record);
  const f = useForm(
    {
      purpose: old?.purpose ?? "",
      visited_at: utcToZoned(old ? new Date(old.visited_at) : new Date(), tz),
      outcome: old?.outcome ?? "",
      notes: old?.notes ?? "",
      next_visit_date: old?.next_visit_date ?? "",
    },
    async (v, id) => {
      const payload = {
        ...old,
        id,
        customer_id: needCustomer(chosen),
        visited_at: zonedToUtc(v.visited_at, tz),
        purpose: v.purpose.trim(),
        outcome: blank(v.outcome),
        notes: blank(v.notes),
        next_visit_date: blank(v.next_visit_date),
        order_id: old?.order_id ?? params.get("order"),
      };
      await save({ kind: "visit.create", payload }, "Visit saved");
    },
    (v): { visited_at?: string } => (v.visited_at ? {} : { visited_at: "Enter date and time." }),
  );
  return (
    <Form title={record ? "Correct visit" : "Record visit"}>
      <form {...f.form} className="flex flex-col gap-4">
        <Problem>{f.problem}</Problem>
        <Field label="Customer" required>
          <CustomerPicker value={chosen} onPick={setPicked} />
        </Field>
        <Field label="Purpose" error={f.error("purpose")} required>
          <Input maxLength={200} list="purposes" {...f.bind("purpose")} />
        </Field>
        <datalist id="purposes">
          {["Order", "Collection", "Product introduction", "Samples", "Follow-up", "Complaint"].map((p) => (
            <option key={p} value={p} />
          ))}
        </datalist>
        <Field label="Date and time" error={f.error("visited_at")} required>
          <Input type="datetime-local" {...f.bind("visited_at")} />
        </Field>
        <Field label="Outcome" error={f.error("outcome")}>
          <Input maxLength={500} {...f.bind("outcome")} />
        </Field>
        <Field label="Notes" error={f.error("notes")}>
          <Textarea maxLength={2000} {...f.bind("notes")} />
        </Field>
        <Field label="Next visit">
          <Input type="date" {...f.bind("next_visit_date")} />
        </Field>
        <Button type="submit" variant="primary" size="lg" pending={f.pending}>
          {record ? "Send again" : "Save visit"}
        </Button>
      </form>
    </Form>
  );
}

const TEXTS = ["name", "contact_person", "phone", "email", "gstin", "drug_license_no", "billing_address"] as const;

export function CustomerFormPage({ record }: { record?: RecordOf<"customer.create"> }) {
  const old = record?.payload;
  const { me } = useSession();
  const save = useSave(record);
  const f = useForm(
    {
      ...(Object.fromEntries(TEXTS.map((k) => [k, old?.[k] ?? ""])) as Record<(typeof TEXTS)[number], string>),
      customer_type: old?.customer_type ?? "retailer",
      state_code: old?.state_code ?? me.organization.state_code,
    },
    async (v, id) => {
      const input: CustomerInput = {
        credit_days: 0,
        email_opt_in: false,
        sms_opt_in: false,
        whatsapp_opt_in: false,
        territory_id: me.user.territory_id,
        ...old,
        ...Object.fromEntries(TEXTS.map((k) => [k, blank(v[k])])),
        name: v.name.trim(),
        customer_type: v.customer_type,
        state_code: v.state_code,
      };
      await save({ kind: "customer.create", payload: { ...input, id } }, "Customer saved");
    },
  );
  const text = (name: (typeof TEXTS)[number], label: string, props: Partial<React.ComponentProps<"input">> = {}) => (
    <Field label={label} error={f.error(name)} required={name === "name"}>
      <Input maxLength={200} {...props} {...f.bind(name)} />
    </Field>
  );
  const waits = f.values.customer_type === "distributor" || f.values.customer_type === "dealer";
  return (
    <Form title={record ? "Correct customer" : "New customer"}>
      <form {...f.form} className="flex flex-col gap-4">
        <Problem>{f.problem}</Problem>
        {text("name", "Name", { autoFocus: true })}
        <Field
          label="Type"
          hint={waits ? "The office approves distributors and dealers before their orders are delivered" : undefined}
          required
        >
          <Select {...f.bind("customer_type")} options={options(CUSTOMER_TYPES)} />
        </Field>
        {text("contact_person", "Contact person")}
        {text("phone", "Phone", { type: "tel" })}
        {text("email", "Email", { type: "email" })}
        <Field label="State" error={f.error("state_code")} hint="Decides which GST applies" required>
          <Select {...f.bind("state_code")} options={STATES.map(([code]) => [code, stateLabel(code)] as const)} />
        </Field>
        {text("gstin", "GSTIN", { maxLength: 15, autoCapitalize: "characters", spellCheck: false })}
        {text("drug_license_no", "Drug licence number", { maxLength: 100 })}
        <Field label="Address" error={f.error("billing_address")}>
          <Textarea maxLength={1000} {...f.bind("billing_address")} />
        </Field>
        <Button type="submit" variant="primary" size="lg" pending={f.pending}>
          {record ? "Send again" : "Save customer"}
        </Button>
      </form>
    </Form>
  );
}
