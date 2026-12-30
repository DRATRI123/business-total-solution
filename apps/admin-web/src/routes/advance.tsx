import type { ApplyAdvanceRequest } from "@businessos/api-client";
import { dec, inr } from "@businessos/format";
import { Button, Dialog, DialogActions, Notice } from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { useWatch } from "react-hook-form";
import { z } from "zod";
import { api } from "../lib/api";
import { ApiFormView, SelectField, SubmitButton, useApiForm } from "../lib/forms";
import { useCan } from "../lib/session-store";
import { Allocations, checkAllocations } from "./payment-dialog";

/** The customer's unused money, or null while unknown, without access or when there is none. */
export function useAdvance(customerId: string | undefined, wanted = true) {
  const can = useCan();
  const { data } = useQuery({
    queryKey: ["advance", customerId],
    enabled: wanted && !!customerId && can("payments.read"),
    queryFn: ({ signal }) => api.customers.advance(customerId!, signal),
  });
  return wanted && data && dec(data.available).gt(0) ? data.available : null;
}

export function ApplyAdvanceDialog({
  open,
  onClose,
  customer,
  available,
}: {
  open: boolean;
  onClose: () => void;
  customer: { id: string; name: string };
  available: string;
}) {
  return (
    <Dialog
      open={open}
      onOpenChange={(o) => !o && onClose()}
      title="Use advance"
      description={`${customer.name} has ${inr(available)} in advance.`}
    >
      <ApplyForm customerId={customer.id} available={available} onClose={onClose} />
    </Dialog>
  );
}

const applySchema = z.object({ settle: z.enum(["oldest", "chosen"]) });

function ApplyForm({ customerId, available, onClose }: { customerId: string; available: string; onClose: () => void }) {
  const can = useCan();
  const [chosen, setChosen] = useState<Record<string, string>>({});
  const state = useApiForm({
    schema: applySchema,
    defaults: { settle: "oldest" },
    submit: ({ settle }, intent) => {
      let allocations: ApplyAdvanceRequest["allocations"] = null;
      if (settle === "chosen") {
        const result = checkAllocations(chosen, available, "advance");
        if (typeof result === "string") return Promise.reject(new Error(result));
        if (result.length === 0) return Promise.reject(new Error("Tick at least one invoice."));
        allocations = result;
      }
      return api.customers.applyAdvance(customerId, { allocations }, intent);
    },
    success: (r) =>
      dec(r.applied).gt(0)
        ? `${inr(r.applied)} used, ${inr(r.available)} still in advance`
        : "There are no unpaid invoices to use the advance for",
    onDone: onClose,
  });
  const settle = useWatch({ control: state.form.control, name: "settle" });
  return (
    <ApiFormView state={state}>
      <SelectField
        name="settle"
        label="Use the advance for"
        options={[
          ["oldest", "Oldest invoices first"],
          ...(can("invoices.read") ? ([["chosen", "Invoices I choose"]] as const) : []),
        ]}
      />
      {settle === "chosen" && (
        <Allocations partyId={customerId} chosen={chosen} onChange={setChosen} amount={available} />
      )}
      <DialogActions>
        <SubmitButton state={state}>Use advance</SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}

/** Offers the customer's advance on an unpaid invoice. */
export function AdvanceForInvoice({
  invoice,
}: {
  invoice: { id: string; customer_id: string; amount_due: string; invoice_no: string };
}) {
  const can = useCan();
  const available = useAdvance(invoice.customer_id, dec(invoice.amount_due).gt(0));
  if (!available) return null;
  const amount = dec(available).lt(dec(invoice.amount_due)) ? available : invoice.amount_due;
  return (
    <Notice className="mb-5" title={`The customer has ${inr(available)} in advance`}>
      {can("payments.create") && <UseHere key={amount} invoice={invoice} amount={amount} />}
    </Notice>
  );
}

function UseHere({
  invoice,
  amount,
}: {
  invoice: { id: string; customer_id: string; invoice_no: string };
  amount: string;
}) {
  const state = useApiForm({
    schema: z.object({}),
    defaults: {},
    submit: (_, intent) =>
      api.customers.applyAdvance(invoice.customer_id, { allocations: [{ invoice_id: invoice.id, amount }] }, intent),
    success: (r) => `${inr(r.applied)} of the advance used for ${invoice.invoice_no}`,
    onDone: () => undefined,
  });
  return (
    <ApiFormView state={state} className="mt-2 flex flex-col items-start gap-2">
      <Button type="submit" size="sm" pending={state.form.formState.isSubmitting}>
        Use {inr(amount)} for this invoice
      </Button>
    </ApiFormView>
  );
}
