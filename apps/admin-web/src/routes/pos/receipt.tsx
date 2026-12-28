import type { Invoice } from "@businessos/api-client";
import { dec, formatDateTime, formatExpiry, inr, isZero, percent, qty, sum, type Numeric } from "@businessos/format";
import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { hsnSummary } from "../../lib/invoice";
import { METHODS } from "../../lib/labels";
import { useTimezone } from "../../lib/session-store";
import type { TenderResult } from "./tender";

const money = (v: Numeric) => inr(v, { symbol: false });
const Row = ({ label, value, className = "" }: { label: ReactNode; value: ReactNode; className?: string }) => (
  <p className={`flex justify-between gap-2 ${className}`}>
    <span>{label}</span>
    <span className="text-right">{value}</span>
  </p>
);

/** 80 mm thermal receipt: black on white, no fills. Print it with window.print(). */
export function Receipt({ invoice: i, payment }: { invoice: Invoice; payment?: TenderResult }) {
  const tz = useTimezone();
  const ref = useRef<HTMLElement>(null);
  // `size` has no automatic height, so the page is made as long as the receipt.
  const [height, setHeight] = useState(200);
  useLayoutEffect(() => {
    if (ref.current) setHeight(Math.ceil((ref.current.offsetHeight * 25.4) / 96) + 6);
  }, [i, payment]);
  const section = "mt-1.5 border-t border-dashed border-black pt-1.5";
  return (
    <>
      <style>{`@page { size: 80mm ${height}mm; margin: 0 }`}</style>
      <article
        ref={ref}
        aria-label="Receipt"
        className="mx-auto w-[80mm] bg-white px-[4mm] py-[4mm] text-[9.5pt] leading-[1.35] text-black tabular-nums shadow-pop print:mx-0 print:shadow-none"
      >
        <header className="text-center">
          <p className="text-[13pt] font-[700]">{i.seller.name}</p>
          {i.seller.address && <p className="whitespace-pre-line">{i.seller.address}</p>}
          {i.seller.phone && <p>Phone {i.seller.phone}</p>}
          {i.seller.gstin && <p>GSTIN {i.seller.gstin}</p>}
          <p className="mt-1.5 font-[650]">{i.seller.gstin ? "Tax invoice" : "Invoice"}</p>
        </header>
        <div className={section}>
          <Row label="Bill" value={i.invoice_no} />
          <Row label="Date" value={formatDateTime(i.created_at, tz)} />
          <Row label="Customer" value={i.buyer.name} />
          {i.buyer.gstin && <Row label="GSTIN" value={i.buyer.gstin} />}
        </div>
        <ul className={section}>
          {i.items.map((l) => (
            <li key={l.id} className="mb-1">
              <p>{l.description}</p>
              {l.batch_no && (
                <p className="text-[8pt]">
                  Batch {l.batch_no}
                  {l.expiry_date && `, exp ${formatExpiry(l.expiry_date)}`}
                </p>
              )}
              <Row
                label={`${qty(l.quantity)} x ${money(l.unit_price)}${isZero(l.discount_percent) ? "" : ` less ${percent(l.discount_percent)}`}`}
                value={money(l.line_total)}
              />
            </li>
          ))}
        </ul>
        <div className={section}>
          {!isZero(i.totals.round_off) && <Row label="Round off" value={money(i.totals.round_off)} />}
          <Row label="Total" value={inr(i.totals.grand_total)} className="text-[13pt] font-[700]" />
        </div>
        <div className={section}>
          {payment ? (
            <>
              {payment.tenders.map((t, n) => (
                <Row
                  key={n}
                  label={METHODS[t.method]}
                  value={money(t.method === "cash" ? dec(t.amount).plus(payment.change) : t.amount)}
                />
              ))}
              {payment.change.gt(0) && <Row label="Change" value={money(payment.change)} />}
            </>
          ) : (
            <Row label="Paid" value={money(i.amount_settled)} />
          )}
          {!isZero(i.amount_due) && <Row label="Balance due" value={money(i.amount_due)} className="font-[650]" />}
        </div>
        {i.seller.gstin && (
          <div className={`${section} text-[8pt]`}>
            <table className="w-full">
              <caption className="sr-only">GST</caption>
              <thead>
                <tr className="text-right *:font-[600]">
                  <th className="text-left">HSN</th>
                  <th>GST</th>
                  <th>Taxable</th>
                  <th>Tax</th>
                </tr>
              </thead>
              <tbody>
                {hsnSummary(i.items).map((r) => (
                  <tr key={r.hsn + r.rate} className="text-right">
                    <td className="text-left">{r.hsn}</td>
                    <td>{percent(r.rate)}</td>
                    <td>{money(r.taxable)}</td>
                    <td>{money(r.tax)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
            <p>
              {isZero(i.totals.igst_total)
                ? `CGST ${money(i.totals.cgst_total)}, SGST ${money(i.totals.sgst_total)}`
                : `IGST ${money(i.totals.igst_total)}`}
            </p>
          </div>
        )}
        <footer className={`${section} text-center`}>
          <p>Total quantity {qty(sum(i.items.map((l) => l.quantity)))}. Thank you.</p>
        </footer>
      </article>
    </>
  );
}
