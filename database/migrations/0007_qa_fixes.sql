-- Nothing may be posted on or before this date.
ALTER TABLE organizations ADD COLUMN books_closed_until date;

-- Row security applies to the owner of the tables too, and some of them are append-only. Both are switched off for the
-- corrections of existing rows below and restored at the end; everything here commits together.
DO $$
DECLARE t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['roles','organizations','warehouses','products','product_variants','sales_orders','sales_order_items',
    'goods_receipts','audit_log','stock_balances','invoice_items','credit_note_items']
  LOOP
    EXECUTE format('ALTER TABLE %I NO FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I DISABLE TRIGGER USER', t);
  END LOOP;
END $$;

-- Roles are copied when an organization is created.
UPDATE roles SET permissions = array_append(permissions, 'accounting.close')
WHERE is_system AND name = 'Accountant' AND NOT 'accounting.close' = ANY(permissions);

-- Whether the seller had a GSTIN when the order was priced; it is invoiced only while that still holds.
-- Existing orders: GST on any line means yes, none on goods that are taxed means no; otherwise as it is today.
ALTER TABLE sales_orders ADD COLUMN seller_registered boolean;
UPDATE sales_orders o SET seller_registered = CASE
  WHEN EXISTS (SELECT 1 FROM sales_order_items i WHERE i.organization_id = o.organization_id AND i.order_id = o.id AND i.gst_rate > 0)
    THEN true
  WHEN EXISTS (SELECT 1 FROM sales_order_items i
      JOIN product_variants v ON v.organization_id = i.organization_id AND v.id = i.variant_id
      JOIN products p ON p.organization_id = v.organization_id AND p.id = v.product_id
      WHERE i.organization_id = o.organization_id AND i.order_id = o.id AND p.gst_rate > 0)
    THEN false
  ELSE (SELECT coalesce(w.gstin, CASE WHEN w.state_code = g.state_code THEN g.gstin END) IS NOT NULL
        FROM warehouses w JOIN organizations g ON g.id = w.organization_id
        WHERE w.organization_id = o.organization_id AND w.id = o.warehouse_id)
END;
ALTER TABLE sales_orders ALTER COLUMN seller_registered SET NOT NULL;

-- Suppliers restart their numbers every fiscal year (April to March), and "inv-1" is "INV-1". Bills that the old rule let in
-- twice cannot be deleted: they are exempt, marked, and listed in the audit log for the accountant.
ALTER TABLE goods_receipts DROP CONSTRAINT goods_receipts_organization_id_supplier_id_supplier_invoice_key;
ALTER TABLE goods_receipts ADD COLUMN repeats_supplier_invoice boolean NOT NULL DEFAULT false;
UPDATE goods_receipts r SET repeats_supplier_invoice = true
FROM (SELECT id, row_number() OVER (PARTITION BY organization_id, supplier_id, upper(supplier_invoice_no),
        extract(year FROM supplier_invoice_date - interval '3 months') ORDER BY created_at, id) AS n FROM goods_receipts) x
WHERE x.id = r.id AND x.n > 1;
INSERT INTO audit_log (organization_id, action, entity, entity_id, details)
SELECT organization_id, 'goods_receipt.repeated_supplier_invoice', 'goods_receipt', id,
  jsonb_build_object('number', receipt_no, 'supplier_id', supplier_id, 'supplier_invoice_no', supplier_invoice_no, 'grand_total', grand_total)
FROM goods_receipts WHERE repeats_supplier_invoice;
CREATE UNIQUE INDEX goods_receipts_supplier_invoice_no_key ON goods_receipts (organization_id, supplier_id,
  upper(supplier_invoice_no), (extract(year FROM supplier_invoice_date - interval '3 months')))
  WHERE NOT repeats_supplier_invoice;

-- What a balance stands for in the inventory account. avg_cost is this divided by on_hand, rounded, and values goods that
-- were sold before they arrived.
ALTER TABLE stock_balances ADD COLUMN value numeric(18,2) NOT NULL DEFAULT 0;
UPDATE stock_balances SET value = round(on_hand * avg_cost, 2);

-- The amounts posted to cost of goods. sold_short: the goods had not arrived yet and `cost` is a guess.
ALTER TABLE invoice_items ADD COLUMN cost numeric(18,2) NOT NULL DEFAULT 0,
  ADD COLUMN sold_short boolean NOT NULL DEFAULT false;
UPDATE invoice_items SET cost = round(quantity * unit_cost, 2);
ALTER TABLE invoice_items ALTER COLUMN cost DROP DEFAULT, ALTER COLUMN sold_short DROP DEFAULT;
ALTER TABLE credit_note_items ADD COLUMN cost numeric(18,2) NOT NULL DEFAULT 0;
UPDATE credit_note_items c SET cost = round(c.quantity * t.unit_cost, 2)
FROM invoice_items t WHERE t.organization_id = c.organization_id AND t.id = c.invoice_item_id AND c.restock;
ALTER TABLE credit_note_items ALTER COLUMN cost DROP DEFAULT;

DO $$
DECLARE t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['roles','organizations','warehouses','products','product_variants','sales_orders','sales_order_items',
    'goods_receipts','audit_log','stock_balances','invoice_items','credit_note_items']
  LOOP
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I ENABLE TRIGGER USER', t);
  END LOOP;
END $$;

-- What goods sold before they arrived cost beyond the guess, per product; the same amounts are in the journal per document.
CREATE TABLE stock_cost_corrections (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  variant_id uuid NOT NULL,
  ref_type text NOT NULL, ref_id uuid NOT NULL,
  amount numeric(18,2) NOT NULL CHECK (amount <> 0),
  created_at timestamptz NOT NULL DEFAULT now(),
  FOREIGN KEY (organization_id, variant_id) REFERENCES product_variants(organization_id, id)
);
CREATE INDEX ON stock_cost_corrections (organization_id, created_at);
SELECT enable_tenant_rls('stock_cost_corrections');
CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON stock_cost_corrections FOR EACH ROW EXECUTE FUNCTION forbid_change();

CREATE INDEX ON sales_orders (organization_id, ordered_at DESC);
CREATE INDEX ON payments (organization_id, paid_at DESC, id DESC);
CREATE INDEX ON visits (organization_id, visited_at DESC);
