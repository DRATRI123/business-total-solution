import type { InvoiceItem } from "@businessos/api-client";
import { dec, isZero, percent, sum } from "@businessos/format";

type TaxedLine = Pick<InvoiceItem, "hsn_code" | "gst_rate" | "taxable" | "cgst" | "sgst" | "igst">;

export interface HsnRow {
  hsn: string;
  rate: string;
  taxable: string;
  cgst: string;
  sgst: string;
  igst: string;
  tax: string;
}

/** The tax table of a GST invoice: one row per HSN code and rate. Adds up amounts the server already rounded. */
export function hsnSummary(items: readonly TaxedLine[]): HsnRow[] {
  const groups = new Map<string, TaxedLine[]>();
  for (const item of items) {
    const key = `${item.hsn_code ?? ""}|${dec(item.gst_rate).toFixed()}`;
    const group = groups.get(key);
    if (group) group.push(item);
    else groups.set(key, [item]);
  }
  return [...groups].map(([key, rows]) => {
    const [hsn = "", rate = "0"] = key.split("|");
    const total = (k: "taxable" | "cgst" | "sgst" | "igst") => sum(rows.map((r) => r[k]));
    return {
      hsn,
      rate,
      taxable: total("taxable").toFixed(2),
      cgst: total("cgst").toFixed(2),
      sgst: total("sgst").toFixed(2),
      igst: total("igst").toFixed(2),
      tax: sum([total("cgst"), total("sgst"), total("igst")]).toFixed(2),
    };
  });
}

export const priceNote = (l: { price_includes_tax: boolean; discount_percent: string }) =>
  `${l.price_includes_tax ? "with GST" : "plus GST"}${isZero(l.discount_percent) ? "" : `, ${percent(l.discount_percent)} off`}`;
