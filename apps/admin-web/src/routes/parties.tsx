import { ApiError, type Customer, type PartyLedger, type Supplier } from "@businessos/api-client";
import { downloadCsv, formatDate, inr, isNegative, isZero, stateLabel, plain } from "@businessos/format";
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
  Tabs,
  toast,
} from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { Download } from "lucide-react";
import { useState, type ReactNode } from "react";
import { Link, useNavigate, useParams, useSearchParams, Navigate } from "react-router";
import { z } from "zod";
import { api, errorMessage, refreshAll } from "../lib/api";
import {
  ApiFormView,
  CheckField,
  DecimalField,
  FormGrid,
  SelectField,
  SubmitButton,
  TextAreaField,
  TextField,
  useApiForm,
} from "../lib/forms";
import { useListState } from "../lib/hooks";
import { CUSTOMER_TYPES, PARTY_STATUS, options, refType } from "../lib/labels";
import {
  AppPage,
  BackLink,
  FilterSelect,
  Filters,
  PagedTable,
  RangePicker,
  Status,
  TextLink,
  Two,
  useRange,
} from "../lib/list";
import { StateField, treeOptions, usePriceLists, useTerritories } from "../lib/pickers";
import * as s from "../lib/schema";
import { useCan } from "../lib/session-store";
import { ApplyAdvanceDialog, useAdvance } from "./advance";
import { PaymentDialog } from "./payment-dialog";

const Balance = ({ value, kind }: { value: string; kind: "customer" | "supplier" }) =>
  isNegative(value) ? (
    <Two top={inr(value.replace("-", ""))} sub={kind === "customer" ? "advance" : "paid ahead"} />
  ) : (
    <>{inr(value)}</>
  );

export function CustomersPage() {
  const can = useCan();
  const navigate = useNavigate();
  const list = useListState(["customer_type", "status", "territory_id"]);
  const territories = useTerritories();
  const [creating, setCreating] = useState(false);
  const button = can("customers.write") && (
    <Button variant="primary" data-create onClick={() => setCreating(true)}>
      New customer
    </Button>
  );
  return (
    <AppPage title="Customers" actions={button}>
      <Filters list={list} search="Search name, code, phone or GSTIN">
        <FilterSelect list={list} name="customer_type" label="Type" all="All types" options={options(CUSTOMER_TYPES)} />
        <FilterSelect list={list} name="status" label="Status" all="Any status" options={options(PARTY_STATUS)} />
        {!!territories.data?.length && (
          <FilterSelect
            list={list}
            name="territory_id"
            label="Territory"
            all="All territories"
            options={treeOptions(territories.data)}
          />
        )}
      </Filters>
      <PagedTable
        name="customers"
        label="Customers"
        list={list}
        fetch={(signal) => api.customers.list(list.query, signal)}
        rowKey={(c) => c.id}
        onOpen={(c) => void navigate(`/customers/${c.id}`)}
        empty={
          <EmptyState title="No customers yet" action={button}>
            Add the distributors, retailers and doctors you sell to.
          </EmptyState>
        }
        columns={[
          {
            id: "name",
            header: "Customer",
            cell: (c) => <Two top={<TextLink to={`/customers/${c.id}`}>{c.name}</TextLink>} sub={c.code} />,
          },
          { id: "type", header: "Type", from: "sm", cell: (c) => CUSTOMER_TYPES[c.customer_type] },
          { id: "phone", header: "Phone", from: "lg", cell: (c) => c.phone },
          { id: "state", header: "State", from: "lg", cell: (c) => stateLabel(c.state_code) },
          {
            id: "status",
            header: "Status",
            from: "sm",
            cell: (c) => <Status value={c.status} labels={PARTY_STATUS} />,
          },
          {
            id: "outstanding",
            header: "Outstanding",
            align: "right",
            cell: (c) => <Balance value={c.outstanding} kind="customer" />,
          },
        ]}
      />
      <Dialog open={creating} onOpenChange={setCreating} title="New customer" kind="sheet" size="lg">
        <CustomerForm onDone={(c) => void navigate(`/customers/${c.id}`)} />
      </Dialog>
    </AppPage>
  );
}

const customerSchema = z.object({
  code: s.optionalText(30),
  name: s.text(),
  customer_type: s.id("Choose a type").transform((v) => v as Customer["customer_type"]),
  contact_person: s.optionalText(120),
  phone: s.optionalPhone,
  email: s.optionalEmail,
  gstin: s.optionalGstin,
  drug_license_no: s.optionalText(60),
  state_code: s.stateCode,
  billing_address: s.optionalText(500),
  shipping_address: s.optionalText(500),
  credit_limit: s.optionalDecimal(),
  credit_days: s.wholeNumber(),
  price_list_id: s.optionalId,
  territory_id: s.optionalId,
  status: z.string().transform((v) => (v || null) as Customer["status"] | null),
  email_opt_in: z.boolean(),
  sms_opt_in: z.boolean(),
  whatsapp_opt_in: z.boolean(),
});

function CustomerForm({ customer, onDone }: { customer?: Customer; onDone: (c: Customer) => void }) {
  const can = useCan();
  // The version belongs to the values in this form, so both are fixed when it opens.
  const [start] = useState(customer);
  const terms = can("orders.override_credit");
  const priceLists = usePriceLists();
  const territories = useTerritories();
  const state = useApiForm({
    schema: customerSchema,
    defaults: {
      code: start?.code ?? "",
      name: start?.name ?? "",
      customer_type: start?.customer_type ?? "",
      contact_person: start?.contact_person ?? "",
      phone: start?.phone ?? "",
      email: start?.email ?? "",
      gstin: start?.gstin ?? "",
      drug_license_no: start?.drug_license_no ?? "",
      state_code: start?.state_code ?? "",
      billing_address: start?.billing_address ?? "",
      shipping_address: start?.shipping_address ?? "",
      credit_limit: start ? plain(start.credit_limit) : "0",
      credit_days: String(start?.credit_days ?? 0),
      price_list_id: start?.price_list_id ?? "",
      territory_id: start?.territory_id ?? "",
      status: start?.status ?? "",
      email_opt_in: start?.email_opt_in ?? false,
      sms_opt_in: start?.sms_opt_in ?? false,
      whatsapp_opt_in: start?.whatsapp_opt_in ?? false,
    },
    submit: (v) =>
      start
        ? api.customers.update(start.id, { ...v, version: start.version })
        : api.customers.create({ ...v, version: null }),
    success: start ? "Customer saved" : "Customer created",
    onDone,
  });
  return (
    <ApiFormView state={state} className="flex flex-col gap-6">
      <FormGrid>
        <TextField name="name" label="Name" required autoFocus className="sm:col-span-2" />
        <SelectField
          name="customer_type"
          label="Type"
          required
          placeholder="Choose a type"
          options={options(CUSTOMER_TYPES)}
        />
        <TextField name="code" label="Code" hint={start ? undefined : "Leave blank to number it automatically."} />
        <TextField name="contact_person" label="Contact person" />
        <TextField name="phone" label="Phone" type="tel" />
        <TextField name="email" label="Email" type="email" />
        <SelectField
          name="territory_id"
          label="Territory"
          placeholder="No territory"
          options={treeOptions(territories.data)}
        />
      </FormGrid>
      <fieldset>
        <legend className="title-type mb-3 text-lg">Tax and address</legend>
        <FormGrid>
          <StateField />
          <TextField
            name="gstin"
            label="GSTIN"
            maxLength={15}
            className="[&_input]:uppercase"
            hint="Must start with the state's code."
          />
          <TextField name="drug_license_no" label="Drug licence number" className="sm:col-span-2" />
          <TextAreaField name="billing_address" label="Billing address" />
          <TextAreaField name="shipping_address" label="Shipping address" />
        </FormGrid>
      </fieldset>
      {terms ? (
        <fieldset>
          <legend className="title-type mb-3 text-lg">Credit and prices</legend>
          <FormGrid>
            <DecimalField
              name="credit_limit"
              label="Credit limit"
              prefix="₹"
              hint="0 means no credit. Blank means no limit."
            />
            <DecimalField name="credit_days" label="Credit days" required hint="Sets the due date of invoices." />
            {can("pricing.read") && (
              <SelectField
                name="price_list_id"
                label="Price list"
                placeholder="Channel or standard price"
                options={(priceLists.data ?? []).map((p) => [p.id, p.name])}
              />
            )}
            <SelectField
              name="status"
              label="Status"
              {...(start ? {} : { placeholder: "Automatic" })}
              hint="Orders are approved only for approved customers."
              options={options(PARTY_STATUS)}
            />
          </FormGrid>
        </fieldset>
      ) : (
        !start && (
          <Notice>
            New distributors and dealers wait for approval. Someone who may set credit terms can add credit later.
          </Notice>
        )
      )}
      <fieldset className="flex flex-col gap-2">
        <legend className="title-type mb-2 text-lg">Marketing consent</legend>
        <p className="text-sm text-ink-2">Tick only what the customer has agreed to. Campaigns reach nobody else.</p>
        <CheckField name="email_opt_in" label="Email" />
        <CheckField name="sms_opt_in" label="SMS" />
        <CheckField name="whatsapp_opt_in" label="WhatsApp" />
      </fieldset>
      <DialogActions>
        <SubmitButton state={state}>{start ? "Save customer" : "Create customer"}</SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}

export function CustomerPage() {
  const { id = "" } = useParams();
  const can = useCan();
  const [params, setParams] = useSearchParams();
  const customer = useQuery({ queryKey: ["customer", id], queryFn: ({ signal }) => api.customers.get(id, signal) });
  const [dialog, setDialog] = useState<"edit" | "payment" | "apply" | "refund" | null>(null);
  const [approving, setApproving] = useState(false);
  const advance = useAdvance(id);
  const c = customer.data;
  if (!c)
    return customer.error ? (
      <ErrorState error={customer.error} onRetry={() => void customer.refetch()} />
    ) : (
      <PageSkeleton />
    );

  const approve = async () => {
    setApproving(true);
    try {
      const { id: _id, outstanding: _o, created_at: _c, ...input } = c;
      await api.customers.update(id, { ...input, status: "approved" });
      toast.success("Customer approved");
    } catch (e) {
      toast.error("Not approved", { description: errorMessage(e) });
    } finally {
      setApproving(false);
      refreshAll();
    }
  };

  const tabs = [...(can("payments.read") ? ([["ledger", "Ledger"]] as const) : []), ["details", "Details"] as const];
  const tab = tabs.find(([k]) => k === params.get("tab"))?.[0] ?? tabs[0]![0];
  return (
    <AppPage
      title={c.name}
      back={<BackLink to="/customers">Customers</BackLink>}
      meta={
        <>
          <Status value={c.status} labels={PARTY_STATUS} />
          <span>{c.code}</span>
          <span>{CUSTOMER_TYPES[c.customer_type]}</span>
          {can("orders.read") && <TextLink to={`/orders?customer_id=${id}`}>Orders</TextLink>}
          {can("invoices.read") && <TextLink to={`/invoices?customer_id=${id}`}>Invoices</TextLink>}
        </>
      }
      actions={
        <>
          {can("customers.write") && <Button onClick={() => setDialog("edit")}>Edit</Button>}
          {can("payments.create") && <Button onClick={() => setDialog("payment")}>Record payment</Button>}
          {c.status === "pending" && can("customers.write") && can("orders.override_credit") && (
            <Button variant="primary" pending={approving} onClick={() => void approve()}>
              Approve customer
            </Button>
          )}
          {can("orders.create") && c.status === "approved" && (
            <Button asChild variant="primary">
              <Link to={`/orders/new?customer_id=${id}`}>New order</Link>
            </Button>
          )}
        </>
      }
    >
      <StatBand className="mb-6">
        <Stat
          label={isNegative(c.outstanding) ? "Customer advance" : "Outstanding"}
          value={inr(c.outstanding.replace("-", ""))}
        />
        <Stat
          label="Credit limit"
          value={c.credit_limit == null ? "No limit" : isZero(c.credit_limit) ? "No credit" : inr(c.credit_limit)}
        />
        <Stat label="Credit days" value={c.credit_days} />
      </StatBand>
      {advance && (
        <Notice className="mb-6" title={`${inr(advance)} in advance`}>
          Money from receipts and returns that is not used for an invoice yet.
          {can("payments.create") && (
            <span className="mt-2 flex flex-wrap gap-2">
              <Button size="sm" onClick={() => setDialog("apply")}>
                Use advance
              </Button>
              {can("purchases.write", "accounting.read") && (
                <Button size="sm" onClick={() => setDialog("refund")}>
                  Refund
                </Button>
              )}
            </span>
          )}
        </Notice>
      )}
      <Tabs label="Customer" tabs={tabs} value={tab} onValueChange={(t) => setParams({ tab: t }, { replace: true })}>
        {tab === "ledger" ? (
          <Ledger id={id} kind="customer" name={c.name} />
        ) : (
          <Panel>
            <Facts
              items={[
                ["Contact person", c.contact_person],
                [
                  "Phone",
                  c.phone && (
                    <a href={`tel:${c.phone}`} className="underline underline-offset-3">
                      {c.phone}
                    </a>
                  ),
                ],
                [
                  "Email",
                  c.email && (
                    <a href={`mailto:${c.email}`} className="underline underline-offset-3">
                      {c.email}
                    </a>
                  ),
                ],
                ["GSTIN", c.gstin ?? "Not registered"],
                ["State", stateLabel(c.state_code)],
                ["Drug licence", c.drug_license_no],
                ["Billing address", c.billing_address],
                ["Shipping address", c.shipping_address],
                [
                  "Marketing consent",
                  [c.email_opt_in && "Email", c.sms_opt_in && "SMS", c.whatsapp_opt_in && "WhatsApp"]
                    .filter(Boolean)
                    .join(", ") || "None",
                ],
              ]}
            />
          </Panel>
        )}
      </Tabs>
      <Dialog
        open={dialog === "edit"}
        onOpenChange={(o) => !o && setDialog(null)}
        title="Edit customer"
        kind="sheet"
        size="lg"
      >
        <CustomerForm customer={c} onDone={() => setDialog(null)} />
      </Dialog>
      <PaymentDialog open={dialog === "payment"} onClose={() => setDialog(null)} kind="receipt" party={c} />
      {advance && (
        <>
          <ApplyAdvanceDialog
            open={dialog === "apply"}
            onClose={() => setDialog(null)}
            customer={c}
            available={advance}
          />
          <PaymentDialog
            open={dialog === "refund"}
            onClose={() => setDialog(null)}
            kind="refund"
            party={c}
            available={advance}
          />
        </>
      )}
    </AppPage>
  );
}

export function SuppliersPage() {
  const can = useCan();
  const navigate = useNavigate();
  const list = useListState(["status"]);
  const [creating, setCreating] = useState(false);
  const button = can("suppliers.write") && (
    <Button variant="primary" data-create onClick={() => setCreating(true)}>
      New supplier
    </Button>
  );
  return (
    <AppPage title="Suppliers" actions={button}>
      <Filters list={list} search="Search name, code, phone or GSTIN" />
      <PagedTable
        name="suppliers"
        label="Suppliers"
        list={list}
        fetch={(signal) => api.suppliers.list(list.query, signal)}
        rowKey={(c) => c.id}
        onOpen={(c) => void navigate(`/suppliers/${c.id}`)}
        empty={
          <EmptyState title="No suppliers yet" action={button}>
            Add a supplier before you order or receive goods.
          </EmptyState>
        }
        columns={[
          {
            id: "name",
            header: "Supplier",
            cell: (c) => <Two top={<TextLink to={`/suppliers/${c.id}`}>{c.name}</TextLink>} sub={c.code} />,
          },
          { id: "phone", header: "Phone", from: "md", cell: (c) => c.phone },
          { id: "gstin", header: "GSTIN", from: "lg", cell: (c) => c.gstin },
          { id: "state", header: "State", from: "sm", cell: (c) => stateLabel(c.state_code) },
          {
            id: "outstanding",
            header: "We owe",
            align: "right",
            cell: (c) => <Balance value={c.outstanding} kind="supplier" />,
          },
        ]}
      />
      <Dialog open={creating} onOpenChange={setCreating} title="New supplier" kind="sheet" size="lg">
        <SupplierForm onDone={(c) => void navigate(`/suppliers/${c.id}`)} />
      </Dialog>
    </AppPage>
  );
}

const supplierSchema = customerSchema.pick({
  code: true,
  name: true,
  contact_person: true,
  phone: true,
  email: true,
  gstin: true,
  state_code: true,
  billing_address: true,
  credit_days: true,
  status: true,
});

function SupplierForm({ supplier, onDone }: { supplier?: Supplier; onDone: (c: Supplier) => void }) {
  const [start] = useState(supplier);
  const state = useApiForm({
    schema: supplierSchema,
    defaults: {
      code: start?.code ?? "",
      name: start?.name ?? "",
      contact_person: start?.contact_person ?? "",
      phone: start?.phone ?? "",
      email: start?.email ?? "",
      gstin: start?.gstin ?? "",
      state_code: start?.state_code ?? "",
      billing_address: start?.billing_address ?? "",
      credit_days: String(start?.credit_days ?? 0),
      status: start?.status ?? "",
    },
    submit: (v) =>
      start
        ? api.suppliers.update(start.id, { ...v, version: start.version })
        : api.suppliers.create({ ...v, version: null }),
    success: start ? "Supplier saved" : "Supplier created",
    onDone,
  });
  return (
    <ApiFormView state={state}>
      <FormGrid>
        <TextField name="name" label="Name" required autoFocus className="sm:col-span-2" />
        <TextField name="code" label="Code" hint={start ? undefined : "Leave blank to number it automatically."} />
        <TextField name="contact_person" label="Contact person" />
        <TextField name="phone" label="Phone" type="tel" />
        <TextField name="email" label="Email" type="email" />
        <StateField />
        <TextField
          name="gstin"
          label="GSTIN"
          maxLength={15}
          className="[&_input]:uppercase"
          hint="Needed to claim input tax."
        />
        <TextAreaField name="billing_address" label="Address" className="sm:col-span-2" />
        <DecimalField name="credit_days" label="Credit days" required hint="How long they give you to pay." />
        {start && <SelectField name="status" label="Status" options={options(PARTY_STATUS)} />}
      </FormGrid>
      <DialogActions>
        <SubmitButton state={state}>{start ? "Save supplier" : "Create supplier"}</SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}

export function SupplierPage() {
  const { id = "" } = useParams();
  const can = useCan();
  const supplier = useQuery({ queryKey: ["supplier", id], queryFn: ({ signal }) => api.suppliers.get(id, signal) });
  const [dialog, setDialog] = useState<"edit" | "payment" | null>(null);
  const c = supplier.data;
  if (!c)
    // The payment list links refunds here too: the API does not say what kind of party was paid.
    return supplier.error instanceof ApiError && supplier.error.status === 404 && can("customers.read") ? (
      <Navigate to={`/customers/${id}`} replace />
    ) : supplier.error ? (
      <ErrorState error={supplier.error} onRetry={() => void supplier.refetch()} />
    ) : (
      <PageSkeleton />
    );
  return (
    <AppPage
      title={c.name}
      back={<BackLink to="/suppliers">Suppliers</BackLink>}
      meta={
        <>
          <Status value={c.status} labels={PARTY_STATUS} />
          <span>{c.code}</span>
          {can("purchases.read") && <TextLink to={`/purchases?supplier_id=${id}`}>Purchase orders</TextLink>}
        </>
      }
      actions={
        <>
          {can("suppliers.write") && <Button onClick={() => setDialog("edit")}>Edit</Button>}
          {can("payments.create") && can("purchases.write", "accounting.read") && (
            <Button variant="primary" onClick={() => setDialog("payment")}>
              Pay supplier
            </Button>
          )}
        </>
      }
    >
      <StatBand className="mb-6">
        <Stat label={isNegative(c.outstanding) ? "Paid ahead" : "We owe"} value={inr(c.outstanding.replace("-", ""))} />
        <Stat label="Credit days" value={c.credit_days} />
      </StatBand>
      <Panel className="mb-6">
        <Facts
          items={[
            ["Contact person", c.contact_person],
            ["Phone", c.phone],
            ["Email", c.email],
            ["GSTIN", c.gstin ?? "Not registered"],
            ["State", stateLabel(c.state_code)],
            ["Address", c.billing_address],
          ]}
        />
      </Panel>
      {can("payments.read") && <Ledger id={id} kind="supplier" name={c.name} />}
      <Dialog
        open={dialog === "edit"}
        onOpenChange={(o) => !o && setDialog(null)}
        title="Edit supplier"
        kind="sheet"
        size="lg"
      >
        <SupplierForm supplier={c} onDone={() => setDialog(null)} />
      </Dialog>
      <PaymentDialog open={dialog === "payment"} onClose={() => setDialog(null)} kind="supplier" party={c} />
    </AppPage>
  );
}

function Ledger({ id, kind, name }: { id: string; kind: "customer" | "supplier"; name: string }) {
  const can = useCan();
  const range = useRange("fy");
  const ledger = useQuery({
    queryKey: ["ledger", kind, id, range.range],
    enabled: range.valid,
    queryFn: ({ signal }) => (kind === "customer" ? api.customers : api.suppliers).ledger(id, range.range, signal),
  });
  const data = ledger.data;
  const link = (l: PartyLedger["lines"][number]): ReactNode =>
    l.ref_type === "invoice" && can("invoices.read") ? (
      <TextLink to={`/invoices/${l.ref_id}`}>{l.narration}</TextLink>
    ) : (
      l.narration
    );
  return (
    <section aria-label="Ledger">
      <div className="mb-3 flex flex-wrap items-end justify-between gap-3">
        <RangePicker state={range} />
        <Button
          icon={Download}
          disabled={!data?.lines.length}
          onClick={() =>
            data &&
            downloadCsv(`ledger ${name} ${range.range.from} to ${range.range.to}.csv`, data.lines, [
              { header: "Date", value: (l) => l.date },
              { header: "Document", value: (l) => refType(l.ref_type) },
              { header: "Narration", value: (l) => l.narration },
              { header: "Debit", value: (l) => l.debit, numeric: true },
              { header: "Credit", value: (l) => l.credit, numeric: true },
              { header: "Balance", value: (l) => l.balance, numeric: true },
            ])
          }
        >
          Export CSV
        </Button>
      </div>
      {data && (
        <p className="mb-2 flex justify-between px-4 text-ink-2 sm:px-5">
          <span>Opening balance</span>
          <span className="num">{inr(data.opening_balance)}</span>
        </p>
      )}
      <DataTable
        label={`Ledger of ${name}`}
        rows={data?.lines}
        pending={ledger.isPending}
        error={ledger.error}
        onRetry={() => void ledger.refetch()}
        rowKey={(l) => l.entry_id + l.ref_type}
        empty={<EmptyState title="No entries in this period">Try a longer period.</EmptyState>}
        columns={[
          { id: "date", header: "Date", className: "whitespace-nowrap", cell: (l) => formatDate(l.date) },
          { id: "text", header: "Entry", cell: (l) => <Two top={link(l)} sub={refType(l.ref_type)} /> },
          { id: "debit", header: "Debit", align: "right", from: "sm", cell: (l) => !isZero(l.debit) && inr(l.debit) },
          {
            id: "credit",
            header: "Credit",
            align: "right",
            from: "sm",
            cell: (l) => !isZero(l.credit) && inr(l.credit),
          },
          {
            id: "balance",
            header: "Balance",
            align: "right",
            cell: (l) => inr(l.balance),
            footer: data && <span className="ledger-total">{inr(data.closing_balance)}</span>,
          },
        ]}
      />
    </section>
  );
}
