-- One row per invoice line whose goods had not arrived. Its cost is a guess for the open part, and what the goods really
-- cost for the part that later arrivals covered, oldest sale first. Both parts shrink when goods are returned.
CREATE TABLE stock_shortfalls (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  warehouse_id uuid NOT NULL,
  variant_id uuid NOT NULL,
  open_quantity numeric(18,3) NOT NULL CHECK (open_quantity >= 0),
  open_cost numeric(18,2) NOT NULL,
  known_quantity numeric(18,3) NOT NULL DEFAULT 0 CHECK (known_quantity >= 0),
  known_cost numeric(18,2) NOT NULL DEFAULT 0,
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id),
  FOREIGN KEY (organization_id, warehouse_id) REFERENCES warehouses(organization_id, id),
  FOREIGN KEY (organization_id, variant_id) REFERENCES product_variants(organization_id, id)
);
CREATE INDEX ON stock_shortfalls (organization_id, warehouse_id, variant_id, id) WHERE open_quantity > 0;
SELECT enable_tenant_rls('stock_shortfalls');

-- Lines sold short before this migration have none; they are returned at what the goods cost by then.
ALTER TABLE invoice_items ADD COLUMN shortfall_id uuid,
  ADD FOREIGN KEY (organization_id, shortfall_id) REFERENCES stock_shortfalls(organization_id, id);

-- Books kept before 0007 rounded averages, so their inventory account can differ from the value of the goods. Posting that
-- is the accountant's decision: it is listed in the audit log.
DO $$
DECLARE t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['organizations','accounts','journal_lines','stock_balances','audit_log'] LOOP
    EXECUTE format('ALTER TABLE %I NO FORCE ROW LEVEL SECURITY', t);
  END LOOP;
END $$;
INSERT INTO audit_log (organization_id, action, entity, entity_id, details)
SELECT id, 'stock_value.differs_from_books', 'organization', id, jsonb_build_object('inventory_account', booked, 'stock_value', value)
FROM (SELECT o.id,
    (SELECT coalesce(sum(l.debit - l.credit), 0) FROM journal_lines l JOIN accounts a ON a.organization_id = l.organization_id AND a.id = l.account_id
     WHERE l.organization_id = o.id AND a.code = '1200') AS booked,
    (SELECT coalesce(sum(b.value), 0) FROM stock_balances b WHERE b.organization_id = o.id) AS value
  FROM organizations o) x
WHERE booked <> value;
DO $$
DECLARE t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['organizations','accounts','journal_lines','stock_balances','audit_log'] LOOP
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
  END LOOP;
END $$;
