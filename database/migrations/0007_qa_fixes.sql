-- Nothing may be posted on or before this date.
ALTER TABLE organizations ADD COLUMN books_closed_until date;

-- Whether the seller had a GSTIN when the order was priced; it is invoiced only while that still holds.
ALTER TABLE sales_orders ADD COLUMN seller_registered boolean NOT NULL DEFAULT true;

-- Suppliers restart their numbers every fiscal year (April to March), and "inv-1" is "INV-1".
ALTER TABLE goods_receipts DROP CONSTRAINT goods_receipts_organization_id_supplier_id_supplier_invoice_key;
CREATE UNIQUE INDEX goods_receipts_supplier_invoice_no_key ON goods_receipts (organization_id, supplier_id,
  upper(supplier_invoice_no), (extract(year FROM supplier_invoice_date - interval '3 months')));

CREATE INDEX ON sales_orders (organization_id, ordered_at DESC);
CREATE INDEX ON payments (organization_id, paid_at DESC, id DESC);
CREATE INDEX ON visits (organization_id, visited_at DESC);
