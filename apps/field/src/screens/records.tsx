import type { MutationKind } from "@businessos/api-client";
import { formatDate, formatDateTime, inr, isZero, qty } from "@businessos/format";
import {
  Badge,
  Button,
  ConfirmDialog,
  DataTable,
  EmptyState,
  ErrorState,
  Facts,
  Field,
  Notice,
  PageHeader,
  PageSkeleton,
  Panel,
  Select,
  Textarea,
  toast,
} from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { useState, type ReactNode } from "react";
import { Link, Navigate, useNavigate, useParams, useSearchParams } from "react-router";
import { refresh, useCan, useTimezone } from "../lib/data";
import { Problem } from "../lib/form";
import { KINDS, METHODS, STATUS, explain, options, refusal, sentence, tenderProblem } from "../lib/labels";
import { native, type DraftOf, type LocalRecord, type RecordFilter, type RecordStatus } from "../lib/native";
import { CustomerFormPage, OrderPage, PaymentPage, VisitPage, type RecordOf } from "./forms";
import { CustomerPicker, Tenders, TotalsBlock, Two, blankEntry, toTenders, type Entry, type Party } from "./parts";
import { PrintButton, Receipt } from "./receipt";

const about = (r: LocalRecord) =>
  r.kind === "customer.create" ? r.payload.name : (r.customer_name ?? "Walk-in customer");
const amount = (r: LocalRecord) => {
  const v = r.server_total ?? r.grand_total;
  return v && inr(v);
};

export function RecordList({ filter, empty }: { filter: RecordFilter; empty?: ReactNode }) {
  const tz = useTimezone();
  const navigate = useNavigate();
  const found = useQuery({ queryKey: ["records", filter], queryFn: () => native.records(filter) });
  return (
    <DataTable
      label="Records"
      rows={found.data}
      rowKey={(r) => r.id}
      pending={found.isPending}
      error={found.error && new Error(explain(found.error))}
      onRetry={() => void found.refetch()}
      onOpen={(r) => void navigate(`/records/${r.id}`)}
      empty={empty}
      columns={[
        {
          id: "what",
          header: "Record",
          cell: (r) => (
            <Two
              top={
                <Link to={`/records/${r.id}`} className="font-[600] hover:underline">
                  {KINDS[r.kind]} {r.document_no}
                </Link>
              }
              sub={
                <>
                  {about(r)}, {formatDateTime(r.created_at, tz)}
                </>
              }
            />
          ),
        },
        { id: "amount", header: "Amount", align: "right", cell: amount },
        {
          id: "status",
          header: "Status",
          cell: (r) => {
            const [label, tone] = STATUS[r.status];
            return (
              <span className="flex flex-wrap gap-1">
                <Badge tone={tone} className="whitespace-normal">
                  {label}
                </Badge>
                {r.total_differs && <Badge tone="wait">Total changed</Badge>}
              </span>
            );
          },
        },
      ]}
    />
  );
}

export function RecordsPage() {
  const [params, setParams] = useSearchParams();
  const [limit, setLimit] = useState(50);
  const kind = params.get("kind");
  const status = params.get("status");
  const set = (key: string, value: string) =>
    setParams(
      (p) => {
        if (value) p.set(key, value);
        else p.delete(key);
        return p;
      },
      { replace: true },
    );
  const filter = {
    kind: (kind || null) as MutationKind | null,
    status: (status || null) as RecordStatus | null,
    limit,
  };
  const count = useQuery({ queryKey: ["records", filter], queryFn: () => native.records(filter) }).data?.length;
  return (
    <>
      <PageHeader title="My records" meta="Everything you made on this device" />
      <div className="mb-4 grid max-w-lg grid-cols-2 gap-3">
        <Field label="Kind">
          <Select
            value={kind ?? ""}
            onChange={(e) => set("kind", e.target.value)}
            placeholder="All"
            options={options(KINDS)}
          />
        </Field>
        <Field label="Status">
          <Select
            value={status ?? ""}
            onChange={(e) => set("status", e.target.value)}
            placeholder="All"
            options={Object.entries(STATUS).map(([k, [label]]) => [k, label] as const)}
          />
        </Field>
      </div>
      <RecordList
        filter={filter}
        empty={<EmptyState title="Nothing here">Records you make appear at once.</EmptyState>}
      />
      {count === limit && limit < 500 && (
        <div className="mt-3 text-center">
          <Button onClick={() => setLimit(limit + 50)}>Show more</Button>
        </div>
      )}
    </>
  );
}

function useRecord() {
  const { id = "" } = useParams();
  return useQuery({ queryKey: ["record", id], queryFn: () => native.record(id) });
}

export function RecordPage() {
  const tz = useTimezone();
  const can = useCan();
  const { data: r, error } = useRecord();
  if (error) return <ErrorState error={new Error(explain(error))} />;
  if (!r) return <PageSkeleton />;
  const [label, tone] = STATUS[r.status];
  return (
    <>
      <PageHeader
        title={
          <>
            {KINDS[r.kind]} {r.document_no}
          </>
        }
        back={
          <Link to="/records" className="text-brand-ink underline underline-offset-3">
            My records
          </Link>
        }
        meta={
          <>
            <Badge tone={tone}>{label}</Badge> {formatDateTime(r.created_at, tz)}
          </>
        }
        actions={
          <>
            {r.kind === "pos_sale.create" && <PrintButton />}
            {r.kind === "order.create" && r.status !== "discarded" && can("visits.create") && (
              <Button asChild>
                <Link to={`/new/visit?customer=${r.payload.customer_id}&order=${r.id}`}>Record a visit for it</Link>
              </Button>
            )}
          </>
        }
      />
      <div className="flex flex-col gap-4 print:hidden">
        {r.status === "rejected" && <Refusal record={r} dependents={[]} />}
        {r.status === "discarded" && <Notice title="Discarded">{r.discard_reason}</Notice>}
        {r.status !== "rejected" && r.affected_by.length > 0 && (
          <Notice tone="wait">It depends on a refused record.</Notice>
        )}
        {r.total_differs && (
          <Notice tone="wait" title="The total is not what you saw here">
            You saw {inr(r.grand_total)}. The server made it {inr(r.server_total)}, and that is the valid amount. Tell
            the customer.
          </Notice>
        )}
        {r.warnings.length > 0 && (
          <Notice tone="wait">
            {r.warnings.map((w) => (
              <p key={w}>{sentence(w)}</p>
            ))}
          </Notice>
        )}
      </div>
      <div className="mt-4">{r.kind === "pos_sale.create" ? <SavedReceipt id={r.id} /> : <Details record={r} />}</div>
    </>
  );
}

function SavedReceipt({ id }: { id: string }) {
  const { data, error } = useQuery({ queryKey: ["receipt", id], queryFn: () => native.receipt(id) });
  return error ? <Problem>{explain(error)}</Problem> : data && <Receipt receipt={data} />;
}

function Details({ record: r }: { record: LocalRecord }) {
  const tz = useTimezone();
  const customer = r.customer_id && (
    <Link to={`/customers/${r.customer_id}`} className="text-brand-ink underline underline-offset-3">
      {r.customer_name}
    </Link>
  );
  return (
    <>
      <Panel>
        <Facts
          items={[
            r.kind !== "customer.create" && ["Customer", customer],
            ...(r.kind === "payment.create"
              ? ([
                  ["Amount", inr(r.payload.amount)],
                  ["Paid by", METHODS[r.payload.method]],
                  ["Reference", r.payload.reference],
                ] as const)
              : []),
            ...(r.kind === "visit.create"
              ? ([
                  ["Visited", formatDateTime(r.payload.visited_at, tz)],
                  ["Purpose", r.payload.purpose],
                  ["Outcome", r.payload.outcome],
                  ["Next visit", formatDate(r.payload.next_visit_date)],
                ] as const)
              : []),
            ...(r.kind === "customer.create"
              ? ([
                  ["Name", r.payload.name],
                  ["Phone", r.payload.phone],
                ] as const)
              : []),
            "notes" in r.payload && ["Notes", r.payload.notes],
          ]}
        />
      </Panel>
      {r.priced && (
        <div className="mt-4 grid items-start gap-5 lg:grid-cols-[minmax(0,1fr)_20rem]">
          <DataTable
            label="Items"
            rows={r.priced.lines}
            rowKey={(l) => l.variant_id}
            columns={[
              { id: "item", header: "Item", cell: (l) => <Two top={l.name} sub={l.sku} /> },
              { id: "qty", header: "Quantity", align: "right", cell: (l) => `${qty(l.quantity)} ${l.unit}` },
              { id: "price", header: "Price", align: "right", from: "sm", cell: (l) => inr(l.unit_price) },
              { id: "total", header: "Total", align: "right", cell: (l) => inr(l.line_total) },
            ]}
          />
          <Panel>
            <TotalsBlock totals={r.priced.totals} />
          </Panel>
        </div>
      )}
    </>
  );
}

export function RefusedPage() {
  const { data, error } = useQuery({ queryKey: ["refused"], queryFn: native.refused });
  if (error) return <ErrorState error={new Error(explain(error))} />;
  if (!data) return <PageSkeleton />;
  return (
    <>
      <PageHeader title="Refused records" meta="The server did not accept these. Each one needs a decision from you." />
      {data.length === 0 ? (
        <EmptyState title="Nothing was refused">Records the server does not accept appear here.</EmptyState>
      ) : (
        <ul className="flex flex-col gap-4">
          {data.map(({ record, dependents }) => (
            <li key={record.id}>
              <Panel
                title={
                  <Link to={`/records/${record.id}`} className="hover:underline">
                    {KINDS[record.kind]} {record.document_no} for {about(record)} {amount(record)}
                  </Link>
                }
              >
                <Refusal record={record} dependents={dependents} />
              </Panel>
            </li>
          ))}
        </ul>
      )}
    </>
  );
}

function Refusal({ record, dependents }: { record: LocalRecord; dependents: LocalRecord[] }) {
  const { reason, help } = refusal(record);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [discarding, setDiscarding] = useState(false);
  const [why, setWhy] = useState("");
  const isBill = record.kind === "pos_sale.create";
  const again = async () => {
    setPending(true);
    setError(null);
    try {
      await native.retry(record.id, null);
      toast.success("Sending again");
      refresh();
    } catch (e) {
      setError(explain(e));
    } finally {
      setPending(false);
    }
  };
  return (
    <div className="flex flex-col gap-3">
      <Notice tone="bad" title={reason}>
        {help}
      </Notice>
      {record.affected_by.length > 0 && (
        <Notice tone="wait">
          It depends on another record that was refused or discarded. Deal with that one first.
        </Notice>
      )}
      {dependents.length > 0 && (
        <div className="text-sm">
          <p className="font-[600]">These wait for it:</p>
          <ul className="list-disc pl-5">
            {dependents.map((d) => (
              <li key={d.id}>
                <Link to={`/records/${d.id}`} className="underline underline-offset-3">
                  {KINDS[d.kind]} {d.document_no} for {about(d)} {amount(d)}
                </Link>
              </li>
            ))}
          </ul>
        </div>
      )}
      <Problem>{error}</Problem>
      <div className="flex flex-wrap gap-2">
        <Button asChild variant="primary">
          <Link to={`/records/${record.id}/edit`}>Correct and send again</Link>
        </Button>
        <Button pending={pending} onClick={() => void again()}>
          Send again unchanged
        </Button>
        <Button variant="ghost" onClick={() => setDiscarding(true)}>
          Discard
        </Button>
      </div>
      <ConfirmDialog
        open={discarding}
        onOpenChange={setDiscarding}
        title="Discard this record?"
        description={
          <>
            It will never reach the server.
            {isBill &&
              " The customer has this bill in hand, so tell the office: the sale will be missing from the books."}
            {dependents.length > 0 && ` ${dependents.length} other records depend on it and will be refused too.`}
          </>
        }
        confirmLabel="Discard"
        cancelLabel="Keep it"
        danger
        describeError={explain}
        onConfirm={async () => {
          await native.discard(record.id, why);
          toast.success("Discarded");
          refresh();
        }}
      >
        <Field label="Reason" required>
          <Textarea maxLength={500} rows={2} value={why} onChange={(e) => setWhy(e.target.value)} />
        </Field>
      </ConfirmDialog>
    </div>
  );
}

export function EditRecordPage() {
  const { data: r, error } = useRecord();
  if (error) return <ErrorState error={new Error(explain(error))} />;
  if (!r) return <PageSkeleton />;
  if (r.status !== "rejected") return <Navigate to={`/records/${r.id}`} replace />;
  switch (r.kind) {
    case "order.create":
      return <OrderPage record={r} />;
    case "payment.create":
      return <PaymentPage record={r} />;
    case "visit.create":
      return <VisitPage record={r} />;
    case "customer.create":
      return <CustomerFormPage record={r} />;
    case "pos_sale.create":
      return <CorrectSale record={r} />;
  }
}

/** The customer has the printed bill, so only who bought and how it was paid can change. */
function CorrectSale({ record }: { record: RecordOf<"pos_sale.create"> }) {
  const navigate = useNavigate();
  const sale: DraftOf<"pos_sale.create">["payload"] = record.payload;
  const [customer, setCustomer] = useState<Party | null>(
    sale.customer_id ? { id: sale.customer_id, name: record.customer_name ?? "Customer" } : null,
  );
  const [entries, setEntries] = useState<Entry[]>(() =>
    sale.tenders.length
      ? sale.tenders.map((t) => ({ method: t.method, amount: t.amount, reference: t.reference ?? "" }))
      : [blankEntry()],
  );
  const [error, setError] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const tenders = toTenders(entries);
  const customerId = customer?.id ?? null;
  const settled = useQuery({
    queryKey: ["settle", record.id, customerId, tenders],
    queryFn: () => native.settleRecord(record.id, customerId, tenders),
  });
  const s = settled.data;
  const problem = s && (tenderProblem(s) ?? (!isZero(s.change) ? "The payments are more than the bill." : null));
  const send = async () => {
    if (!s || problem) return;
    setPending(true);
    setError(null);
    try {
      await native.retry(record.id, {
        kind: "pos_sale.create",
        payload: { ...sale, customer_id: customerId, tenders: s.tenders },
      });
      toast.success("Sending again");
      refresh();
      void navigate(`/records/${record.id}`, { replace: true });
    } catch (e) {
      setError(explain(e));
    } finally {
      setPending(false);
    }
  };
  return (
    <form
      className="mx-auto flex max-w-xl flex-col gap-4"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        void send();
      }}
    >
      <PageHeader title={`Correct bill ${record.document_no}`} meta={`Total ${inr(record.grand_total)}`} />
      <Notice>
        The customer has the printed bill, so its items and total stay. You can change the customer and the payment.
      </Notice>
      <Field label="Customer">
        <CustomerPicker
          value={customer}
          placeholder="Walk-in customer"
          onPick={setCustomer}
          onClear={() => setCustomer(null)}
        />
      </Field>
      <Tenders entries={entries} onChange={setEntries} settlement={s ?? null} />
      {problem && <Notice tone="wait">{problem}</Notice>}
      <Problem>{error ?? (settled.error && explain(settled.error))}</Problem>
      <Button type="submit" variant="primary" size="lg" pending={pending} disabled={!s || !!problem}>
        Send again
      </Button>
    </form>
  );
}
