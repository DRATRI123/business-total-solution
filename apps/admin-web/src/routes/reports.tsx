import type { GstSummary } from "@businessos/api-client";
import { downloadCsv, formatDate, inr, isNegative, isZero, percent, qty, sum, today } from "@businessos/format";
import {
  Button,
  DataTable,
  Dialog,
  DialogActions,
  EmptyState,
  Field,
  Input,
  Panel,
  SearchInput,
  Stat,
  StatBand,
} from "@businessos/ui";
import { SegmentedBar } from "@businessos/ui/charts";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { Download } from "lucide-react";
import { useState } from "react";
import { Navigate } from "react-router";
import { z } from "zod";
import { api } from "../lib/api";
import { ApiFormView, SubmitButton, TextField, useApiForm } from "../lib/forms";
import { humanize } from "../lib/labels";
import { AppPage, RangePicker, SectionNav, TextLink, useRange, Two } from "../lib/list";
import { useCan, useTimezone } from "../lib/session-store";

export function ReportsPage() {
  const can = useCan();
  return <Navigate to={can("reports.read") ? "/reports/gst" : "/reports/trial-balance"} replace />;
}

function ReportsNav() {
  const can = useCan();
  return (
    <SectionNav
      label="Reports"
      items={[
        ["/reports/gst", "GST summary", can("reports.read")],
        ["/reports/aging", "Receivables aging", can("reports.read")],
        ["/reports/trial-balance", "Trial balance", can("accounting.read")],
      ]}
    />
  );
}

const ExportButton = ({ disabled, onClick }: { disabled: boolean; onClick: () => void }) => (
  <Button icon={Download} disabled={disabled} onClick={onClick}>
    Export CSV
  </Button>
);

type GstRow = GstSummary["outward"][number];
export function GstPage() {
  const state = useRange("month");
  const { range, valid } = state;
  const report = useQuery({
    queryKey: ["gst", range],
    enabled: valid,
    queryFn: ({ signal }) => api.reports.gstSummary(range, signal),
    placeholderData: keepPreviousData,
  });
  const d = report.data;
  const total = (k: "taxable" | "cgst" | "sgst" | "igst") => inr(sum(d?.outward.map((r) => r[k]) ?? []));
  return (
    <AppPage
      title="GST summary"
      actions={
        <>
          <RangePicker state={state} />
          <ExportButton
            disabled={!d?.outward.length || report.isPlaceholderData}
            onClick={() =>
              d &&
              downloadCsv<GstRow>(`gst-summary-${d.from}-to-${d.to}.csv`, d.outward, [
                { header: "HSN", value: (r) => r.hsn_code },
                { header: "GST rate %", value: (r) => r.gst_rate, numeric: true },
                { header: "Quantity", value: (r) => r.quantity, numeric: true },
                { header: "Taxable value", value: (r) => r.taxable, numeric: true },
                { header: "CGST", value: (r) => r.cgst, numeric: true },
                { header: "SGST", value: (r) => r.sgst, numeric: true },
                { header: "IGST", value: (r) => r.igst, numeric: true },
              ])
            }
          />
        </>
      }
    >
      <ReportsNav />
      {d && (
        <StatBand className="mb-5">
          <Stat label="GST on sales" value={inr(d.output_tax)} />
          <Stat label="GST on purchases" value={inr(d.input_tax)} />
          <Stat
            label={isNegative(d.net_payable) ? "Credit to carry forward" : "Net GST payable"}
            value={inr(d.net_payable.replace(/^-/, ""))}
            note={`${formatDate(d.from)} to ${formatDate(d.to)}`}
          />
        </StatBand>
      )}
      <h2 className="title-type mb-2 text-lg">Sales by HSN and rate, after returns</h2>
      <DataTable
        label="Outward supplies"
        rows={d?.outward}
        pending={report.isPending}
        stale={report.isPlaceholderData}
        error={report.error}
        onRetry={() => void report.refetch()}
        rowKey={(r) => `${r.hsn_code}-${r.gst_rate}`}
        empty={<EmptyState title="No sales in this period">Choose a different period above.</EmptyState>}
        columns={[
          {
            id: "hsn",
            header: "HSN",
            cell: (r) => r.hsn_code ?? <span className="text-ink-3">No code</span>,
            footer: "Total",
          },
          { id: "rate", header: "GST", align: "right", cell: (r) => percent(r.gst_rate) },
          { id: "qty", header: "Quantity", align: "right", from: "md", cell: (r) => qty(r.quantity) },
          { id: "taxable", header: "Taxable", align: "right", cell: (r) => inr(r.taxable), footer: total("taxable") },
          { id: "cgst", header: "CGST", align: "right", from: "sm", cell: (r) => inr(r.cgst), footer: total("cgst") },
          { id: "sgst", header: "SGST", align: "right", from: "sm", cell: (r) => inr(r.sgst), footer: total("sgst") },
          { id: "igst", header: "IGST", align: "right", from: "sm", cell: (r) => inr(r.igst), footer: total("igst") },
        ]}
      />
      <p className="mt-3 text-sm text-ink-3">A summary for checking. Your GST returns are filed on the GST portal.</p>
    </AppPage>
  );
}

const AGES = [
  ["current", "Not due yet"],
  ["days_1_30", "1 to 30 days late"],
  ["days_31_60", "31 to 60"],
  ["days_61_90", "61 to 90"],
  ["days_over_90", "Over 90"],
] as const;

export function AgingPage() {
  const tz = useTimezone();
  const can = useCan();
  const [q, setQ] = useState("");
  const report = useQuery({ queryKey: ["aging"], queryFn: ({ signal }) => api.reports.receivablesAging(signal) });
  const all = report.data ?? [];
  const rows = all.filter((r) => r.customer_name.toLowerCase().includes(q.trim().toLowerCase()));
  const total = (k: (typeof AGES)[number][0] | "total", of = rows) => sum(of.map((r) => r[k])).toFixed(2);
  return (
    <AppPage
      title="Receivables aging"
      actions={
        <ExportButton
          disabled={rows.length === 0}
          onClick={() =>
            downloadCsv(`receivables-aging-${today(tz)}.csv`, rows, [
              { header: "Customer", value: (r) => r.customer_name },
              ...AGES.map(([k, header]) => ({ header, value: (r: (typeof all)[number]) => r[k], numeric: true })),
              { header: "Total", value: (r) => r.total, numeric: true },
            ])
          }
        />
      }
    >
      <ReportsNav />
      {all.length > 0 && (
        <Panel className="mb-5">
          <p className="text-ink-2">
            {isNegative(total("total", all)) ? "Customers have paid ahead" : "Customers owe you"}
          </p>
          <p className="figure-type mt-0.5 mb-4 text-3xl">{inr(total("total", all).replace("-", ""))}</p>
          <SegmentedBar parts={AGES.map(([k, label]) => ({ label, value: total(k, all) }))} />
        </Panel>
      )}
      {all.length > 10 && (
        <SearchInput
          data-page-search
          value={q}
          onValueChange={setQ}
          label="Search customers"
          className="mb-3 w-full sm:w-72"
        />
      )}
      <DataTable
        label="Receivables by age"
        rows={report.data && rows}
        pending={report.isPending}
        error={report.error}
        onRetry={() => void report.refetch()}
        rowKey={(r) => r.customer_id}
        empty={
          q ? (
            <EmptyState title="No matches">No customer with that name owes anything.</EmptyState>
          ) : (
            <EmptyState title="Nobody owes you anything">Unpaid invoices appear here by how late they are.</EmptyState>
          )
        }
        columns={[
          {
            id: "name",
            header: "Customer",
            cell: (r) =>
              can("customers.read") ? (
                <TextLink to={`/customers/${r.customer_id}`}>{r.customer_name}</TextLink>
              ) : (
                r.customer_name
              ),
            footer: "Total",
          },
          ...AGES.map(([k, header]) => ({
            id: k,
            header,
            align: "right" as const,
            from: "md" as const,
            cell: (r: (typeof all)[number]) => !isZero(r[k]) && inr(r[k]),
            footer: inr(total(k)),
          })),
          {
            id: "total",
            header: "Total",
            align: "right",
            cell: (r) => (
              <Two top={<span className="font-[600]">{inr(r.total)}</span>} sub={isNegative(r.total) && "paid ahead"} />
            ),
            footer: inr(total("total")),
          },
        ]}
      />
    </AppPage>
  );
}

function ClosedPeriodBar() {
  const can = useCan();
  const [open, setOpen] = useState(false);
  const period = useQuery({ queryKey: ["closed-period"], queryFn: ({ signal }) => api.reports.closedPeriod(signal) });
  if (!period.data) return null;
  const until = period.data.closed_until;
  return (
    <div className="mb-3 flex flex-wrap items-center gap-3">
      <p className="text-ink-2">{until ? `Books are closed up to ${formatDate(until)}.` : "No period is closed."}</p>
      {can("accounting.close") && <Button onClick={() => setOpen(true)}>Change closing date</Button>}
      <Dialog
        open={open}
        onOpenChange={setOpen}
        title="Close the books"
        description="Nothing can be booked on or before this date. Sync every till first: bills it has not sent yet are refused once their date is closed."
      >
        <ClosePeriodForm until={until ?? ""} onClose={() => setOpen(false)} />
      </Dialog>
    </div>
  );
}

const closeSchema = z.object({ closed_until: z.string() });

function ClosePeriodForm({ until, onClose }: { until: string; onClose: () => void }) {
  const state = useApiForm({
    schema: closeSchema,
    defaults: { closed_until: until },
    submit: (v) => api.reports.closePeriod({ closed_until: v.closed_until || null }),
    success: (r) => (r.closed_until ? `Books closed up to ${formatDate(r.closed_until)}` : "No period is closed"),
    onDone: onClose,
  });
  return (
    <ApiFormView state={state}>
      <TextField name="closed_until" type="date" label="Closed up to" hint="Leave empty to open every period." />
      <DialogActions>
        <SubmitButton state={state}>Save closing date</SubmitButton>
      </DialogActions>
    </ApiFormView>
  );
}

export function TrialBalancePage() {
  const tz = useTimezone();
  const [asOf, setAsOf] = useState(() => today(tz));
  const report = useQuery({
    queryKey: ["trial-balance", asOf],
    enabled: !!asOf,
    queryFn: ({ signal }) => api.reports.trialBalance(asOf, signal),
    placeholderData: keepPreviousData,
  });
  const d = report.data;
  return (
    <AppPage
      title="Trial balance"
      actions={
        <>
          <Field label="As of" hideLabel>
            <Input type="date" value={asOf} max={today(tz)} onChange={(e) => setAsOf(e.target.value)} />
          </Field>
          <ExportButton
            disabled={!d?.rows.length || report.isPlaceholderData}
            onClick={() =>
              d &&
              downloadCsv(`trial-balance-${d.as_of}.csv`, d.rows, [
                { header: "Code", value: (r) => r.code },
                { header: "Account", value: (r) => r.name },
                { header: "Kind", value: (r) => humanize(r.kind) },
                { header: "Debit", value: (r) => r.debit, numeric: true },
                { header: "Credit", value: (r) => r.credit, numeric: true },
              ])
            }
          />
        </>
      }
    >
      <ReportsNav />
      <ClosedPeriodBar />
      <DataTable
        label={`Trial balance as of ${formatDate(asOf)}`}
        rows={d?.rows}
        pending={report.isPending}
        stale={report.isPlaceholderData}
        error={report.error}
        onRetry={() => void report.refetch()}
        rowKey={(r) => r.account_id}
        empty={<EmptyState title="No entries up to this date" />}
        columns={[
          { id: "code", header: "Code", className: "w-20", cell: (r) => r.code },
          { id: "name", header: "Account", cell: (r) => r.name, footer: "Total" },
          { id: "kind", header: "Kind", from: "sm", cell: (r) => humanize(r.kind) },
          {
            id: "debit",
            header: "Debit",
            align: "right",
            cell: (r) => !isZero(r.debit) && inr(r.debit),
            footer: d && inr(d.total_debit),
          },
          {
            id: "credit",
            header: "Credit",
            align: "right",
            cell: (r) => !isZero(r.credit) && inr(r.credit),
            footer: d && inr(d.total_credit),
          },
        ]}
      />
    </AppPage>
  );
}
