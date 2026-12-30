import { formatDateTime, inr, isZero, percent, qty } from "@businessos/format";
import { Button } from "@businessos/ui";
import { Printer } from "lucide-react";
import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { useSession, useTimezone } from "../lib/data";
import { METHODS } from "../lib/labels";
import type { Receipt as Data } from "../lib/native";

const money = (v: string) => inr(v, { symbol: false });
const Row = ({ label, value, className = "" }: { label: ReactNode; value: ReactNode; className?: string }) => (
  <p className={`flex justify-between gap-2 ${className}`}>
    <span>{label}</span>
    <span className="text-right">{value}</span>
  </p>
);

/** Android's web view has no printing. */
export function PrintButton() {
  if (useSession().platform === "android") return null;
  return (
    <Button size="lg" icon={Printer} onClick={() => window.print()}>
      Print receipt
    </Button>
  );
}

/** 80 mm thermal receipt: black on white, no fills. */
export function Receipt({ receipt: r }: { receipt: Data }) {
  const tz = useTimezone();
  const ref = useRef<HTMLElement>(null);
  // `size` has no automatic height, so the page is made as long as the receipt.
  const [height, setHeight] = useState(200);
  useLayoutEffect(() => {
    if (ref.current) setHeight(Math.ceil((ref.current.offsetHeight * 25.4) / 96) + 6);
  }, [r]);
  const section = "mt-1.5 border-t border-dashed border-black pt-1.5";
  return (
    <>
      <style>{`@page { size: 80mm ${height}mm; margin: 0 }`}</style>
      <article
        ref={ref}
        aria-label="Receipt"
        className="mx-auto w-[80mm] max-w-full bg-white px-[4mm] py-[4mm] text-[9.5pt] leading-[1.35] text-black tabular-nums shadow-pop print:mx-0 print:shadow-none"
      >
        <header className="text-center">
          <p className="text-[13pt] font-[700]">{r.seller}</p>
          {r.seller_address && <p className="whitespace-pre-line">{r.seller_address}</p>}
          {r.seller_phone && <p>Phone {r.seller_phone}</p>}
          {r.seller_gstin && <p>GSTIN {r.seller_gstin}</p>}
          <p className="mt-1.5 font-[650]">{r.seller_gstin ? "Tax invoice" : "Invoice"}</p>
        </header>
        <div className={section}>
          <Row label="Bill" value={r.bill_no} />
          <Row label="Date" value={formatDateTime(r.billed_at, tz)} />
          <Row label="Customer" value={r.customer ?? "Walk-in customer"} />
          {r.customer_gstin && <Row label="GSTIN" value={r.customer_gstin} />}
        </div>
        <ul className={section}>
          {r.lines.map((l) => (
            <li key={l.variant_id} className="mb-1">
              <p>{l.name}</p>
              <Row
                label={`${qty(l.quantity)} x ${money(l.unit_price)}${isZero(l.discount_percent) ? "" : ` less ${percent(l.discount_percent)}`}`}
                value={money(l.line_total)}
              />
            </li>
          ))}
        </ul>
        <div className={section}>
          {!isZero(r.totals.round_off) && <Row label="Round off" value={money(r.totals.round_off)} />}
          <Row label="Total" value={inr(r.totals.grand_total)} className="text-[13pt] font-[700]" />
        </div>
        <div className={section}>
          {r.paid.map((t, n) => (
            <Row key={n} label={METHODS[t.method]} value={money(t.amount)} />
          ))}
          {!isZero(r.change) && <Row label="Change" value={money(r.change)} />}
          {!isZero(r.balance_due) && <Row label="Balance due" value={money(r.balance_due)} className="font-[650]" />}
        </div>
        {r.seller_gstin && (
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
                {r.hsn.map((h) => (
                  <tr key={`${h.hsn_code} ${h.gst_rate}`} className="text-right">
                    <td className="text-left">{h.hsn_code}</td>
                    <td>{percent(h.gst_rate)}</td>
                    <td>{money(h.taxable)}</td>
                    <td>{money(h.tax)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
            <p>
              {isZero(r.totals.igst_total)
                ? `CGST ${money(r.totals.cgst_total)}, SGST ${money(r.totals.sgst_total)}`
                : `IGST ${money(r.totals.igst_total)}`}
            </p>
          </div>
        )}
        <footer className={`${section} text-center`}>
          <p>Total quantity {qty(r.quantity)}. Thank you.</p>
        </footer>
      </article>
    </>
  );
}
