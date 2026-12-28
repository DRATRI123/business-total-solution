import type { InvoiceSummary, PaymentDirection, PaymentInput, PaymentMethod } from "@businessos/api-client";
import { dec, formatDate, inr, isDecimal, sum, today, utcToZoned, zonedToUtc } from "@businessos/format";
import { Checkbox, DecimalInput, Dialog, DialogActions, Notice, cn } from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { useWatch } from "react-hook-form";
import { z } from "zod";
import { api, errorMessage } from "../lib/api";
import {
  ApiFormView,
  CustomField,
  DecimalField,
  FormGrid,
  SelectField,
  SubmitButton,
  TextAreaField,
  TextField,
  useApiForm,
} from "../lib/forms";
import { METHODS, options } from "../lib/labels";
import { CustomerPicker, SupplierPicker } from "../lib/pickers";
import * as s from "../lib/schema";
import { useCan, useTimezone } from "../lib/session-store";

interface PartyRef {
  id: string;
  name: string;
}
export interface PaymentDialogProps {
  open: boolean;
  onClose: () => void;
  direction: PaymentDirection;
  party?: PartyRef;
  /** Settles this invoice only. */
  invoice?: { id: string; invoice_no: string; amount_due: string };
}

export function PaymentDialog(props: PaymentDialogProps) {
  const incoming = props.direction === "in";
  return (
    <Dialog
      open={props.open}
      onOpenChange={(o) => !o && props.onClose()}
      title={incoming ? "Record payment" : "Pay supplier"}
      description={
        props.invoice
          ? `${props.party?.name}, invoice ${props.invoice.invoice_no}, ${inr(props.invoice.amount_due)} due`
          : props.party?.name
      }
    >
      <PaymentForm {...props} />
    </Dialog>
  );
}

const schema = z
  .object({
    party_id: z.string(),
    amount: s.decimal({ above: true }),
    method: z.string().transform((v) => v as PaymentMethod),
    reference: s.optionalText(120),
    paid_at: z.string().min(1, "Required"),
    notes: s.optionalText(500),
    settle: z.enum(["oldest", "chosen", "account"]),
  })
  .superRefine((v, ctx) => {
    if (!v.party_id) ctx.addIssue({ code: "custom", path: ["party_id"], message: "Required" });
    if (v.method === "cheque" && !v.reference)
      ctx.addIssue({ code: "custom", path: ["reference"], message: "Enter the cheque number" });
  });

function PaymentForm({ onClose, direction, party: fixed, invoice }: PaymentDialogProps) {
  const can = useCan();
  const tz = useTimezone();
  const incoming = direction === "in";
  const [party, setParty] = useState<PartyRef | null>(fixed ?? null);
  const [chosen, setChosen] = useState<Record<string, string>>({});
  const [now] = useState(() => utcToZoned(new Date(), tz));

  const state = useApiForm({
    schema,
    defaults: {
      party_id: fixed?.id ?? "",
      amount: invoice?.amount_due ?? "",
      method: "upi",
      reference: "",
      paid_at: now,
      notes: "",
      settle: "oldest",
    },
    submit: ({ settle, paid_at, ...v }, intent) => {
      let allocations: PaymentInput["allocations"] = null;
      if (incoming && invoice) {
        // Anything above what is due stays on account.
        const due = dec(invoice.amount_due);
        allocations = [{ invoice_id: invoice.id, amount: dec(v.amount).gt(due) ? invoice.amount_due : v.amount }];
      } else if (incoming && settle === "account") allocations = [];
      else if (incoming && settle === "chosen") {
        allocations = Object.entries(chosen).map(([invoice_id, amount]) => ({ invoice_id, amount }));
        const problem = allocations.some((a) => !isDecimal(a.amount) || dec(a.amount).lte(0))
          ? "Enter an amount for each invoice you ticked."
          : sum(allocations.map((a) => a.amount)).gt(dec(v.amount))
            ? "The invoices add up to more than the payment."
            : null;
        if (problem) return Promise.reject(new Error(problem));
      }
      return api.payments.create({ id: intent, direction, ...v, paid_at: zonedToUtc(paid_at, tz), allocations });
    },
    success: (p) => `${incoming ? "Payment recorded" : "Supplier paid"}: ${p.payment_no}`,
    onDone: onClose,
  });
  const { amount, settle, method } = useWatch({ control: state.form.control });

  return (
    <ApiFormView state={state}>
      {!fixed && (
        <CustomField name="party_id" label={incoming ? "Customer" : "Supplier"} required>
          {({ onChange, ref }) => {
            const props = {
              label: party?.name ?? null,
              triggerRef: ref,
              onPick: (p: PartyRef) => {
                setParty(p);
                setChosen({});
                onChange(p.id);
              },
            };
            return incoming ? <CustomerPicker {...props} /> : <SupplierPicker {...props} />;
          }}
        </CustomField>
      )}
      <FormGrid>
        <DecimalField name="amount" label="Amount" prefix="₹" required autoFocus={!!fixed} />
        <SelectField name="method" label="Method" required options={options(METHODS)} />
        <TextField
          name="reference"
          label={
            {
              cash: "Reference",
              upi: "UPI reference",
              card: "Card slip number",
              bank_transfer: "UTR number",
              cheque: "Cheque number",
            }[method as PaymentMethod]
          }
          required={method === "cheque"}
        />
        <TextField name="paid_at" label="Date and time" type="datetime-local" max={`${today(tz)}T23:59`} required />
      </FormGrid>
      {incoming && !invoice && (
        <>
          <SelectField
            name="settle"
            label="Use this payment for"
            options={[
              ["oldest", "Oldest invoices first"],
              ...(can("invoices.read") ? ([["chosen", "Invoices I choose"]] as const) : []),
              ["account", "Keep on account as an advance"],
            ]}
          />
          {settle === "chosen" &&
            (party ? (
              <Allocations partyId={party.id} chosen={chosen} onChange={setChosen} amount={amount ?? ""} />
            ) : (
              <p className="text-sm text-ink-2">Choose a customer to see their unpaid invoices.</p>
            ))}
        </>
      )}
      {invoice && isDecimal(amount ?? "") && dec(amount).gt(dec(invoice.amount_due)) && (
        <Notice>
          {inr(dec(amount).minus(dec(invoice.amount_due)))} more than is due stays on the customer's account as an
          advance.
        </Notice>
      )}
      <TextAreaField name="notes" label="Notes" rows={2} />
      <DialogActions>
        <SubmitButton state={state}>{incoming ? "Record payment" : "Record payment to supplier"}</SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}

function Allocations({
  partyId,
  chosen,
  onChange,
  amount,
}: {
  partyId: string;
  chosen: Record<string, string>;
  onChange: (c: Record<string, string>) => void;
  amount: string;
}) {
  const invoices = useQuery({
    queryKey: ["open-invoices", partyId],
    queryFn: ({ signal }) => api.invoices.list({ customer_id: partyId, per_page: 200 }, signal),
  });
  if (invoices.error) return <Notice tone="bad">{errorMessage(invoices.error)}</Notice>;
  if (!invoices.data) return <p className="text-sm text-ink-2">Loading invoices</p>;
  const open = invoices.data.items.filter((i) => dec(i.amount_due).gt(0)).reverse();
  if (open.length === 0) return <p className="text-sm text-ink-2">This customer has no unpaid invoices.</p>;
  const left = dec(amount).minus(sum(Object.values(chosen)));
  const toggle = (i: InvoiceSummary, on: boolean) => {
    const next = { ...chosen };
    if (on) next[i.id] = left.gt(0) && left.lt(dec(i.amount_due)) ? left.toFixed(2) : i.amount_due;
    else delete next[i.id];
    onChange(next);
  };
  return (
    <div className="rounded-md border border-line">
      <ul className="max-h-60 divide-y divide-line overflow-y-auto">
        {open.map((i) => (
          <li key={i.id} className="flex items-center gap-3 px-3 py-2">
            <Checkbox
              className="min-w-0 flex-1"
              checked={i.id in chosen}
              onCheckedChange={(c) => toggle(i, c === true)}
              label={i.invoice_no}
              hint={`${inr(i.amount_due)} due ${formatDate(i.due_date)}`}
            />
            {i.id in chosen && (
              <DecimalInput
                aria-label={`Amount for ${i.invoice_no}`}
                className="w-32"
                value={chosen[i.id]}
                onChange={(e) => onChange({ ...chosen, [i.id]: e.target.value.trim() })}
              />
            )}
          </li>
        ))}
      </ul>
      <p
        className={cn(
          "num border-t border-line px-3 py-2 text-right text-sm",
          left.lt(0) ? "text-bad-ink" : "text-ink-2",
        )}
      >
        {left.lt(0) ? `${inr(left.abs())} too much` : `${inr(left)} stays on account`}
      </p>
    </div>
  );
}
