import type { Invoice, InvoiceParty } from "@businessos/api-client";
import {
  amountInWords,
  dec,
  formatDate,
  formatExpiry,
  inr,
  isZero,
  percent,
  qty,
  stateLabel,
  sum,
  type Numeric,
} from "@businessos/format";
import { Button, ErrorState, Field, PageSkeleton, Select } from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { Printer } from "lucide-react";
import { useState } from "react";
import { useParams } from "react-router";
import { api } from "../lib/api";
import { useDocumentTitle } from "../lib/hooks";
import { hsnSummary } from "../lib/invoice";
import { BackLink } from "../lib/list";
import { Receipt } from "./pos/receipt";

const COPIES = ["Original for recipient", "Duplicate for transporter", "Triplicate for supplier"] as const;

export function InvoicePrintPage() {
  const { id = "" } = useParams();
  const invoice = useQuery({ queryKey: ["invoice", id], queryFn: ({ signal }) => api.invoices.get(id, signal) });
  const [format, setFormat] = useState<"a4" | "receipt">("a4");
  const [copy, setCopy] = useState<string>(COPIES[0]);
  // Browsers suggest the title as the PDF's file name.
  useDocumentTitle(invoice.data?.invoice_no.replaceAll("/", "-") ?? "Invoice");
  if (!invoice.data) {
    return (
      <div className="p-8">
        {invoice.error ? <ErrorState error={invoice.error} onRetry={() => void invoice.refetch()} /> : <PageSkeleton />}
      </div>
    );
  }
  return (
    <div className="min-h-dvh pb-10 print:pb-0">
      <div className="sticky top-0 z-10 mb-6 flex flex-wrap items-end gap-3 border-b border-line bg-surface px-4 py-3 print:hidden">
        <div className="mr-auto self-center">
          <BackLink to={`/invoices/${id}`}>Back to {invoice.data.invoice_no}</BackLink>
        </div>
        <Field label="Paper" hideLabel>
          <Select
            value={format}
            onChange={(e) => setFormat(e.target.value as typeof format)}
            options={[
              ["a4", "A4 tax invoice"],
              ["receipt", "80 mm receipt"],
            ]}
          />
        </Field>
        {format === "a4" && (
          <Field label="Copy" hideLabel>
            <Select
              value={copy}
              onChange={(e) => setCopy(e.target.value)}
              options={COPIES.map((c) => [c, c] as const)}
            />
          </Field>
        )}
        <Button variant="primary" icon={Printer} onClick={() => window.print()}>
          Print
        </Button>
      </div>
      {format === "a4" ? <TaxInvoice invoice={invoice.data} copy={copy} /> : <Receipt invoice={invoice.data} />}
    </div>
  );
}

const Party = ({ title, p }: { title: string; p: InvoiceParty }) => (
  <div>
    <p className="text-[8.5pt] text-[#555]">{title}</p>
    <p className="text-[11pt] font-[650]">{p.name}</p>
    {p.address && <p className="whitespace-pre-line">{p.address}</p>}
    <p>State: {stateLabel(p.state_code)}</p>
    <p>GSTIN: {p.gstin ?? "Unregistered"}</p>
    {p.drug_license_no && <p>Drug licence: {p.drug_license_no}</p>}
    {(p.phone || p.email) && <p>{[p.phone, p.email].filter(Boolean).join(", ")}</p>}
  </div>
);

const money = (v: Numeric) => inr(v, { symbol: false });

/** Always black on white, whatever the theme: this is paper. */
export function TaxInvoice({ invoice: i, copy }: { invoice: Invoice; copy: string }) {
  const t = i.totals;
  const inter = !isZero(t.igst_total);
  const summary = hsnSummary(i.items);
  const hasDiscount = !isZero(t.discount_total);
  const hasBatch = i.items.some((l) => l.batch_no);
  const cell = "border-r border-[#bbb] px-1.5 py-1 align-top last:border-r-0";
  const num = `${cell} num text-right`;
  const taxes: [string, string][] = inter
    ? [["IGST", t.igst_total]]
    : [
        ["CGST", t.cgst_total],
        ["SGST", t.sgst_total],
      ];
  return (
    <div className="overflow-x-auto print:overflow-visible">
      <style>{"@page { size: A4; margin: 10mm }"}</style>
      <article className="mx-auto w-[190mm] bg-white p-[8mm] text-[9pt] leading-[1.4] text-black shadow-pop print:w-auto print:p-0 print:shadow-none">
        <header className="flex items-start justify-between gap-6 border-b-2 border-black pb-3">
          <div className="max-w-[60%]">
            <p className="title-type text-[17pt] leading-tight">{i.seller.name}</p>
            {i.seller.address && <p className="mt-1 whitespace-pre-line">{i.seller.address}</p>}
            <p>State: {stateLabel(i.seller.state_code)}</p>
            {i.seller.gstin && <p className="font-[650]">GSTIN: {i.seller.gstin}</p>}
            <p>{[i.seller.phone, i.seller.email].filter(Boolean).join(", ")}</p>
          </div>
          <div className="text-right">
            <h1 className="title-type text-[14pt]">{i.seller.gstin ? "Tax invoice" : "Invoice"}</h1>
            <p className="text-[#555]">{copy}</p>
          </div>
        </header>

        <section className="grid grid-cols-[1fr_66mm] gap-6 py-3">
          <Party title="Bill to" p={i.buyer} />
          <dl className="grid h-fit grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 [&_dd]:text-right [&_dd]:font-[600] [&_dt]:text-[#555]">
            <dt>Invoice number</dt>
            <dd className="num">{i.invoice_no}</dd>
            <dt>Invoice date</dt>
            <dd>{formatDate(i.invoice_date)}</dd>
            <dt>Due date</dt>
            <dd>{formatDate(i.due_date)}</dd>
            <dt>Place of supply</dt>
            <dd>{stateLabel(i.place_of_supply)}</dd>
            <dt>Reverse charge</dt>
            <dd>No</dd>
          </dl>
        </section>

        <table className="w-full border-collapse border border-[#777]">
          <thead className="border-b border-[#777] bg-[#f1f0f2] text-left text-[8pt] [print-color-adjust:exact]">
            <tr className="*:font-[600]">
              <th className={cell}>No.</th>
              <th className={cell}>Description</th>
              <th className={cell}>HSN</th>
              {hasBatch && <th className={cell}>Batch, expiry</th>}
              <th className={num}>Quantity</th>
              <th className={num}>Rate</th>
              {hasDiscount && <th className={num}>Discount</th>}
              <th className={num}>Taxable</th>
              <th className={num}>GST</th>
              <th className={num}>Amount</th>
            </tr>
          </thead>
          <tbody>
            {i.items.map((l) => (
              <tr key={l.id} className="break-inside-avoid border-b border-[#ddd]">
                <td className={cell}>{l.line_no}</td>
                <td className={cell}>{l.description}</td>
                <td className={cell}>{l.hsn_code}</td>
                {hasBatch && (
                  <td className={cell}>
                    {l.batch_no}
                    {l.expiry_date && <span className="block">{formatExpiry(l.expiry_date)}</span>}
                  </td>
                )}
                <td className={num}>{qty(l.quantity)}</td>
                <td className={num}>
                  {money(l.unit_price)}
                  {l.price_includes_tax && <span className="block text-[7.5pt] text-[#555]">with GST</span>}
                </td>
                {hasDiscount && <td className={num}>{!isZero(l.discount) && money(l.discount)}</td>}
                <td className={num}>{money(l.taxable)}</td>
                <td className={num}>{percent(l.gst_rate)}</td>
                <td className={num}>{money(l.line_total)}</td>
              </tr>
            ))}
          </tbody>
          <tfoot>
            <tr className="border-t border-[#777] font-[650]">
              <td className={cell} colSpan={hasBatch ? 4 : 3}>
                Total
              </td>
              <td className={num}>{qty(sum(i.items.map((l) => l.quantity)))}</td>
              <td className={num} />
              {hasDiscount && <td className={num}>{money(t.discount_total)}</td>}
              <td className={num}>{money(t.taxable_total)}</td>
              <td className={num} />
              <td className={num}>{money(sum(i.items.map((l) => l.line_total)))}</td>
            </tr>
          </tfoot>
        </table>

        <section className="mt-3 grid break-inside-avoid grid-cols-[1fr_66mm] gap-6">
          <div>
            <table className="w-full border-collapse border border-[#777] text-[8pt]">
              <caption className="pb-1 text-left text-[#555]">Tax by HSN code</caption>
              <thead className="border-b border-[#777] text-left">
                <tr className="*:font-[600]">
                  <th className={cell}>HSN</th>
                  <th className={num}>Rate</th>
                  <th className={num}>Taxable</th>
                  {taxes.map(([label]) => (
                    <th key={label} className={num}>
                      {label}
                    </th>
                  ))}
                  <th className={num}>Total tax</th>
                </tr>
              </thead>
              <tbody>
                {summary.map((r) => (
                  <tr key={r.hsn + r.rate} className="border-b border-[#ddd]">
                    <td className={cell}>{r.hsn || "None"}</td>
                    <td className={num}>{percent(r.rate)}</td>
                    <td className={num}>{money(r.taxable)}</td>
                    {(inter ? [r.igst] : [r.cgst, r.sgst]).map((v, n) => (
                      <td key={n} className={num}>
                        {money(v)}
                      </td>
                    ))}
                    <td className={num}>{money(r.tax)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
            <p className="mt-2 text-[8pt] text-[#555]">Amount in words</p>
            <p className="font-[600]">{amountInWords(t.grand_total)}</p>
          </div>
          <dl className="h-fit space-y-0.5">
            {[
              ["Taxable value", t.taxable_total] as const,
              ...taxes,
              ...(isZero(t.round_off) ? [] : [["Round off", t.round_off] as const]),
            ].map(([label, v]) => (
              <div key={label} className="flex justify-between">
                <dt>{label}</dt>
                <dd className="num">{money(v)}</dd>
              </div>
            ))}
            <div className="flex items-baseline justify-between border-t border-black pt-1 text-[12pt] font-[700]">
              <dt>Total</dt>
              <dd className="num ledger-total">{inr(t.grand_total)}</dd>
            </div>
            {dec(i.amount_settled).gt(0) && (
              <>
                <div className="flex justify-between pt-1">
                  <dt>Received or credited</dt>
                  <dd className="num">{money(i.amount_settled)}</dd>
                </div>
                <div className="flex justify-between font-[600]">
                  <dt>Balance due</dt>
                  <dd className="num">{money(i.amount_due)}</dd>
                </div>
              </>
            )}
          </dl>
        </section>

        <footer className="mt-10 flex break-inside-avoid items-end justify-between">
          <p className="text-[8pt] text-[#555]">Receiver's signature</p>
          <div className="text-right">
            <p>For {i.seller.name}</p>
            <p className="mt-10 border-t border-[#777] pt-1 text-[8pt] text-[#555]">Authorised signatory</p>
          </div>
        </footer>
      </article>
    </div>
  );
}
