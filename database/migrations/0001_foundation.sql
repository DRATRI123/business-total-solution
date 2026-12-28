-- BusinessOS foundation. Conventions: docs/DATABASE_DESIGN.md
-- Tenant isolation is enforced twice:
--   1. row level security keyed on the transaction-local setting app.org_id
--   2. composite (organization_id, id) foreign keys (FK checks bypass RLS)

CREATE FUNCTION app_current_org() RETURNS uuid LANGUAGE sql STABLE AS
$$ SELECT nullif(current_setting('app.org_id', true), '')::uuid $$;

CREATE FUNCTION app_auth_scope() RETURNS boolean LANGUAGE sql STABLE AS
$$ SELECT coalesce(current_setting('app.auth_scope', true), '') = 'on' $$;

CREATE FUNCTION forbid_change() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  RAISE EXCEPTION '% is append-only', TG_TABLE_NAME USING ERRCODE = 'integrity_constraint_violation';
END $$;

CREATE FUNCTION touch_updated_at() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN NEW.updated_at := now(); RETURN NEW; END $$;

CREATE FUNCTION enable_tenant_rls(tbl regclass) RETURNS void LANGUAGE plpgsql AS $$
BEGIN
  EXECUTE format('ALTER TABLE %s ENABLE ROW LEVEL SECURITY', tbl);
  EXECUTE format('ALTER TABLE %s FORCE ROW LEVEL SECURITY', tbl);
  EXECUTE format('CREATE POLICY tenant_isolation ON %s USING (organization_id = app_current_org()) WITH CHECK (organization_id = app_current_org())', tbl);
END $$;

------------------------------------------------------------------ identity
CREATE TABLE organizations (
  id uuid PRIMARY KEY,
  name text NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
  legal_name text,
  gstin text CHECK (gstin ~ '^[0-9]{2}[A-Z0-9]{13}$'),
  state_code text NOT NULL CHECK (state_code ~ '^[0-9]{2}$'),
  address text, phone text, email text,
  currency text NOT NULL DEFAULT 'INR',
  timezone text NOT NULL DEFAULT 'Asia/Kolkata',
  created_at timestamptz NOT NULL DEFAULT now(),
  updated_at timestamptz NOT NULL DEFAULT now()
);
ALTER TABLE organizations ENABLE ROW LEVEL SECURITY;
ALTER TABLE organizations FORCE ROW LEVEL SECURITY;
CREATE POLICY tenant_isolation ON organizations USING (id = app_current_org() OR app_auth_scope());

CREATE TABLE roles (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  name text NOT NULL,
  is_system boolean NOT NULL DEFAULT false,
  permissions text[] NOT NULL DEFAULT '{}',
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, name),
  UNIQUE (organization_id, id)
);

CREATE TABLE territories (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  parent_id uuid,
  name text NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id), UNIQUE (organization_id, name),
  FOREIGN KEY (organization_id, parent_id) REFERENCES territories(organization_id, id)
);

------------------------------------------------------------------ catalogue
CREATE TABLE categories (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  parent_id uuid,
  name text NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id),
  UNIQUE NULLS NOT DISTINCT (organization_id, parent_id, name),
  FOREIGN KEY (organization_id, parent_id) REFERENCES categories(organization_id, id)
);

CREATE TABLE products (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  category_id uuid,
  name text NOT NULL,
  brand text, description text,
  hsn_code text CHECK (hsn_code ~ '^[0-9]{4,8}$'),
  gst_rate numeric(6,3) NOT NULL CHECK (gst_rate BETWEEN 0 AND 100),
  unit text NOT NULL DEFAULT 'pcs',
  track_batches boolean NOT NULL DEFAULT false,
  is_active boolean NOT NULL DEFAULT true,
  version integer NOT NULL DEFAULT 1,
  created_at timestamptz NOT NULL DEFAULT now(),
  updated_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id),
  FOREIGN KEY (organization_id, category_id) REFERENCES categories(organization_id, id)
);
CREATE INDEX ON products (organization_id, lower(name));

CREATE TABLE product_variants (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  product_id uuid NOT NULL,
  sku text NOT NULL,
  barcode text,
  name text NOT NULL DEFAULT '',
  mrp numeric(18,2) CHECK (mrp >= 0),                 -- always GST-inclusive
  sale_price numeric(18,4) NOT NULL CHECK (sale_price >= 0),
  sale_price_includes_tax boolean NOT NULL DEFAULT true,
  purchase_price numeric(18,4) NOT NULL DEFAULT 0 CHECK (purchase_price >= 0),
  reorder_level numeric(18,3) NOT NULL DEFAULT 0 CHECK (reorder_level >= 0),
  is_active boolean NOT NULL DEFAULT true,
  created_at timestamptz NOT NULL DEFAULT now(),
  updated_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id), UNIQUE (organization_id, sku),
  FOREIGN KEY (organization_id, product_id) REFERENCES products(organization_id, id)
);
CREATE UNIQUE INDEX ON product_variants (organization_id, barcode) WHERE barcode IS NOT NULL;
CREATE INDEX ON product_variants (organization_id, product_id);

CREATE TABLE price_lists (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  name text NOT NULL,
  channel text,                                      -- default list for a channel when set
  prices_include_tax boolean NOT NULL DEFAULT false,
  is_active boolean NOT NULL DEFAULT true,
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id), UNIQUE (organization_id, name)
);
CREATE UNIQUE INDEX ON price_lists (organization_id, channel) WHERE channel IS NOT NULL AND is_active;

CREATE TABLE price_list_items (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  price_list_id uuid NOT NULL,
  variant_id uuid NOT NULL,
  min_qty numeric(18,3) NOT NULL DEFAULT 1 CHECK (min_qty > 0),
  price numeric(18,4) NOT NULL CHECK (price >= 0),
  UNIQUE (organization_id, price_list_id, variant_id, min_qty),
  FOREIGN KEY (organization_id, price_list_id) REFERENCES price_lists(organization_id, id) ON DELETE CASCADE,
  FOREIGN KEY (organization_id, variant_id) REFERENCES product_variants(organization_id, id)
);

------------------------------------------------------------------ parties
CREATE TABLE parties (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  kind text NOT NULL CHECK (kind IN ('customer','supplier')),
  customer_type text CHECK (customer_type IN ('consumer','retailer','wholesaler','distributor','dealer','doctor','institution')),
  code text NOT NULL,
  name text NOT NULL,
  contact_person text, phone text, email text,
  gstin text CHECK (gstin ~ '^[0-9]{2}[A-Z0-9]{13}$'),
  drug_license_no text,
  state_code text NOT NULL CHECK (state_code ~ '^[0-9]{2}$'),
  billing_address text, shipping_address text,
  credit_limit numeric(18,2) CHECK (credit_limit >= 0),   -- NULL = not enforced, 0 = no credit
  credit_days integer NOT NULL DEFAULT 0 CHECK (credit_days BETWEEN 0 AND 365),
  price_list_id uuid, territory_id uuid,
  status text NOT NULL DEFAULT 'approved' CHECK (status IN ('pending','approved','blocked')),
  email_opt_in boolean NOT NULL DEFAULT false,
  sms_opt_in boolean NOT NULL DEFAULT false,
  whatsapp_opt_in boolean NOT NULL DEFAULT false,
  version integer NOT NULL DEFAULT 1,
  created_by uuid,
  created_at timestamptz NOT NULL DEFAULT now(),
  updated_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id), UNIQUE (organization_id, kind, code),
  CHECK ((kind = 'customer') = (customer_type IS NOT NULL)),
  FOREIGN KEY (organization_id, price_list_id) REFERENCES price_lists(organization_id, id),
  FOREIGN KEY (organization_id, territory_id) REFERENCES territories(organization_id, id)
);
CREATE INDEX ON parties (organization_id, kind, lower(name));

CREATE TABLE users (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  email text NOT NULL,
  full_name text NOT NULL,
  phone text,
  password_hash text NOT NULL,
  role_id uuid NOT NULL,
  territory_id uuid,
  party_id uuid,                                    -- set for portal users
  is_active boolean NOT NULL DEFAULT true,
  last_login_at timestamptz,
  created_at timestamptz NOT NULL DEFAULT now(),
  updated_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id),
  FOREIGN KEY (organization_id, role_id) REFERENCES roles(organization_id, id),
  FOREIGN KEY (organization_id, territory_id) REFERENCES territories(organization_id, id),
  FOREIGN KEY (organization_id, party_id) REFERENCES parties(organization_id, id)
);
CREATE UNIQUE INDEX users_email_key ON users (lower(email));

CREATE TABLE refresh_tokens (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL,
  user_id uuid NOT NULL,
  family_id uuid NOT NULL,
  token_hash bytea NOT NULL UNIQUE,
  expires_at timestamptz NOT NULL,
  used_at timestamptz, revoked_at timestamptz,
  created_at timestamptz NOT NULL DEFAULT now(),
  FOREIGN KEY (organization_id, user_id) REFERENCES users(organization_id, id)
);
CREATE INDEX ON refresh_tokens (family_id);

------------------------------------------------------------------ platform
CREATE TABLE devices (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  code text NOT NULL CHECK (code ~ '^[A-Z][0-9]{2}$'),  -- invoice series prefix
  name text NOT NULL,
  warehouse_id uuid,
  registered_by uuid,
  is_active boolean NOT NULL DEFAULT true,
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id), UNIQUE (organization_id, code)
);

CREATE TABLE document_sequences (
  organization_id uuid NOT NULL REFERENCES organizations(id),
  series text NOT NULL, fiscal_year text NOT NULL,
  last_no bigint NOT NULL DEFAULT 0,
  PRIMARY KEY (organization_id, series, fiscal_year)
);

CREATE TABLE idempotency_keys (
  organization_id uuid NOT NULL REFERENCES organizations(id),
  key text NOT NULL CHECK (length(key) BETWEEN 8 AND 200),
  scope text NOT NULL,                              -- operation name
  user_id uuid NOT NULL,
  request_hash bytea NOT NULL,
  response jsonb NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (organization_id, scope, key)
);

CREATE TABLE audit_log (
  id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  user_id uuid, action text NOT NULL,
  entity text NOT NULL, entity_id uuid,
  details jsonb NOT NULL DEFAULT '{}',
  created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX ON audit_log (organization_id, created_at DESC);
CREATE INDEX ON audit_log (organization_id, entity, entity_id);

------------------------------------------------------------------ inventory
CREATE TABLE warehouses (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  code text NOT NULL, name text NOT NULL,
  state_code text NOT NULL CHECK (state_code ~ '^[0-9]{2}$'),
  address text,
  is_default boolean NOT NULL DEFAULT false,
  is_active boolean NOT NULL DEFAULT true,
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id), UNIQUE (organization_id, code)
);
CREATE UNIQUE INDEX ON warehouses (organization_id) WHERE is_default;
ALTER TABLE devices ADD FOREIGN KEY (organization_id, warehouse_id) REFERENCES warehouses(organization_id, id);

CREATE TABLE batches (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  variant_id uuid NOT NULL,
  batch_no text NOT NULL,
  mfg_date date, expiry_date date,
  mrp numeric(18,2),
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id), UNIQUE (organization_id, variant_id, batch_no),
  CHECK (expiry_date IS NULL OR mfg_date IS NULL OR expiry_date > mfg_date),
  FOREIGN KEY (organization_id, variant_id) REFERENCES product_variants(organization_id, id)
);

-- Projection of stock_movements + active reservations. Written only by the stock kernel.
CREATE TABLE stock_balances (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  warehouse_id uuid NOT NULL, variant_id uuid NOT NULL, batch_id uuid,
  on_hand numeric(18,3) NOT NULL DEFAULT 0,          -- negative only via offline POS sync
  reserved numeric(18,3) NOT NULL DEFAULT 0 CHECK (reserved >= 0),
  avg_cost numeric(18,4) NOT NULL DEFAULT 0 CHECK (avg_cost >= 0),
  UNIQUE NULLS NOT DISTINCT (organization_id, warehouse_id, variant_id, batch_id),
  FOREIGN KEY (organization_id, warehouse_id) REFERENCES warehouses(organization_id, id),
  FOREIGN KEY (organization_id, variant_id) REFERENCES product_variants(organization_id, id),
  FOREIGN KEY (organization_id, batch_id) REFERENCES batches(organization_id, id)
);
CREATE INDEX ON stock_balances (organization_id, variant_id);

CREATE TABLE stock_movements (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  warehouse_id uuid NOT NULL, variant_id uuid NOT NULL, batch_id uuid,
  quantity numeric(18,3) NOT NULL CHECK (quantity <> 0),   -- signed
  kind text NOT NULL CHECK (kind IN ('opening','purchase','sale','sale_return','purchase_return','transfer_out','transfer_in','adjustment')),
  unit_cost numeric(18,4) NOT NULL DEFAULT 0,
  ref_type text NOT NULL, ref_id uuid NOT NULL,
  reason text, created_by uuid,
  created_at timestamptz NOT NULL DEFAULT now(),
  FOREIGN KEY (organization_id, warehouse_id) REFERENCES warehouses(organization_id, id),
  FOREIGN KEY (organization_id, variant_id) REFERENCES product_variants(organization_id, id),
  FOREIGN KEY (organization_id, batch_id) REFERENCES batches(organization_id, id)
);
CREATE INDEX ON stock_movements (organization_id, variant_id, created_at DESC);
CREATE INDEX ON stock_movements (organization_id, ref_type, ref_id);
CREATE INDEX ON stock_movements (organization_id, created_at DESC);

CREATE TABLE stock_transfers (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  transfer_no text NOT NULL,
  from_warehouse_id uuid NOT NULL, to_warehouse_id uuid NOT NULL,
  notes text, created_by uuid NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id), UNIQUE (organization_id, transfer_no),
  CHECK (from_warehouse_id <> to_warehouse_id),
  FOREIGN KEY (organization_id, from_warehouse_id) REFERENCES warehouses(organization_id, id),
  FOREIGN KEY (organization_id, to_warehouse_id) REFERENCES warehouses(organization_id, id)
);

------------------------------------------------------------------ purchasing
CREATE TABLE purchase_orders (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  po_no text NOT NULL,
  supplier_id uuid NOT NULL, warehouse_id uuid NOT NULL,
  status text NOT NULL CHECK (status IN ('ordered','partially_received','received','cancelled')),
  expected_date date, notes text,
  taxable_total numeric(18,2) NOT NULL, tax_total numeric(18,2) NOT NULL, grand_total numeric(18,2) NOT NULL,
  created_by uuid NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id), UNIQUE (organization_id, po_no),
  FOREIGN KEY (organization_id, supplier_id) REFERENCES parties(organization_id, id),
  FOREIGN KEY (organization_id, warehouse_id) REFERENCES warehouses(organization_id, id)
);
CREATE TABLE purchase_order_items (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  purchase_order_id uuid NOT NULL, variant_id uuid NOT NULL,
  quantity numeric(18,3) NOT NULL CHECK (quantity > 0),
  received_qty numeric(18,3) NOT NULL DEFAULT 0,
  unit_cost numeric(18,4) NOT NULL CHECK (unit_cost >= 0),   -- tax exclusive
  gst_rate numeric(6,3) NOT NULL,
  CHECK (received_qty BETWEEN 0 AND quantity),
  UNIQUE (organization_id, id),
  FOREIGN KEY (organization_id, purchase_order_id) REFERENCES purchase_orders(organization_id, id),
  FOREIGN KEY (organization_id, variant_id) REFERENCES product_variants(organization_id, id)
);
CREATE INDEX ON purchase_order_items (organization_id, purchase_order_id);

-- A goods receipt is also the supplier bill: it posts stock, input GST and accounts payable.
CREATE TABLE goods_receipts (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  receipt_no text NOT NULL,
  purchase_order_id uuid, supplier_id uuid NOT NULL, warehouse_id uuid NOT NULL,
  supplier_invoice_no text NOT NULL, supplier_invoice_date date NOT NULL,
  taxable_total numeric(18,2) NOT NULL,
  cgst_total numeric(18,2) NOT NULL, sgst_total numeric(18,2) NOT NULL, igst_total numeric(18,2) NOT NULL,
  grand_total numeric(18,2) NOT NULL,
  created_by uuid NOT NULL, created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id), UNIQUE (organization_id, receipt_no),
  UNIQUE (organization_id, supplier_id, supplier_invoice_no),
  FOREIGN KEY (organization_id, purchase_order_id) REFERENCES purchase_orders(organization_id, id),
  FOREIGN KEY (organization_id, supplier_id) REFERENCES parties(organization_id, id),
  FOREIGN KEY (organization_id, warehouse_id) REFERENCES warehouses(organization_id, id)
);
CREATE TABLE goods_receipt_items (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  goods_receipt_id uuid NOT NULL, purchase_order_item_id uuid,
  variant_id uuid NOT NULL, batch_id uuid,
  quantity numeric(18,3) NOT NULL CHECK (quantity > 0),
  unit_cost numeric(18,4) NOT NULL, gst_rate numeric(6,3) NOT NULL,
  taxable numeric(18,2) NOT NULL, cgst numeric(18,2) NOT NULL, sgst numeric(18,2) NOT NULL, igst numeric(18,2) NOT NULL,
  line_total numeric(18,2) NOT NULL,
  FOREIGN KEY (organization_id, goods_receipt_id) REFERENCES goods_receipts(organization_id, id),
  FOREIGN KEY (organization_id, purchase_order_item_id) REFERENCES purchase_order_items(organization_id, id),
  FOREIGN KEY (organization_id, variant_id) REFERENCES product_variants(organization_id, id),
  FOREIGN KEY (organization_id, batch_id) REFERENCES batches(organization_id, id)
);
CREATE INDEX ON goods_receipt_items (organization_id, goods_receipt_id);

------------------------------------------------------------------ sales
CREATE TABLE sales_orders (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  order_no text NOT NULL,
  channel text NOT NULL CHECK (channel IN ('retail','wholesale','distributor','dealer','mr','field_sales','direct','ecommerce','marketplace','customer_portal','distributor_portal','pos','phone','whatsapp')),
  customer_id uuid NOT NULL, warehouse_id uuid NOT NULL,
  status text NOT NULL CHECK (status IN ('pending_approval','approved','invoiced','dispatched','delivered','cancelled')),
  place_of_supply text NOT NULL CHECK (place_of_supply ~ '^[0-9]{2}$'),
  subtotal numeric(18,2) NOT NULL, discount_total numeric(18,2) NOT NULL,
  taxable_total numeric(18,2) NOT NULL,
  cgst_total numeric(18,2) NOT NULL, sgst_total numeric(18,2) NOT NULL, igst_total numeric(18,2) NOT NULL,
  round_off numeric(18,2) NOT NULL, grand_total numeric(18,2) NOT NULL CHECK (grand_total >= 0),
  notes text, external_ref text, cancel_reason text,
  ordered_at timestamptz NOT NULL DEFAULT now(),
  approved_by uuid, approved_at timestamptz,
  created_by uuid NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id), UNIQUE (organization_id, order_no),
  FOREIGN KEY (organization_id, customer_id) REFERENCES parties(organization_id, id),
  FOREIGN KEY (organization_id, warehouse_id) REFERENCES warehouses(organization_id, id),
  FOREIGN KEY (organization_id, created_by) REFERENCES users(organization_id, id)
);
CREATE INDEX ON sales_orders (organization_id, status, ordered_at DESC);
CREATE INDEX ON sales_orders (organization_id, customer_id);
CREATE INDEX ON sales_orders (organization_id, created_by, ordered_at DESC);
CREATE UNIQUE INDEX ON sales_orders (organization_id, channel, external_ref) WHERE external_ref IS NOT NULL;

CREATE TABLE sales_order_items (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  order_id uuid NOT NULL, line_no integer NOT NULL,
  variant_id uuid NOT NULL,
  description text NOT NULL, hsn_code text,
  quantity numeric(18,3) NOT NULL CHECK (quantity > 0),
  unit_price numeric(18,4) NOT NULL CHECK (unit_price >= 0),
  price_includes_tax boolean NOT NULL,
  discount_percent numeric(6,3) NOT NULL DEFAULT 0 CHECK (discount_percent BETWEEN 0 AND 100),
  gst_rate numeric(6,3) NOT NULL,
  discount numeric(18,2) NOT NULL, taxable numeric(18,2) NOT NULL,
  cgst numeric(18,2) NOT NULL, sgst numeric(18,2) NOT NULL, igst numeric(18,2) NOT NULL,
  line_total numeric(18,2) NOT NULL,
  UNIQUE (organization_id, id), UNIQUE (organization_id, order_id, line_no),
  FOREIGN KEY (organization_id, order_id) REFERENCES sales_orders(organization_id, id),
  FOREIGN KEY (organization_id, variant_id) REFERENCES product_variants(organization_id, id)
);

CREATE TABLE stock_reservations (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  order_id uuid NOT NULL, order_item_id uuid NOT NULL,
  warehouse_id uuid NOT NULL, variant_id uuid NOT NULL, batch_id uuid,
  quantity numeric(18,3) NOT NULL CHECK (quantity > 0),
  status text NOT NULL DEFAULT 'active' CHECK (status IN ('active','consumed','released')),
  created_at timestamptz NOT NULL DEFAULT now(), updated_at timestamptz NOT NULL DEFAULT now(),
  FOREIGN KEY (organization_id, order_id) REFERENCES sales_orders(organization_id, id),
  FOREIGN KEY (organization_id, order_item_id) REFERENCES sales_order_items(organization_id, id),
  FOREIGN KEY (organization_id, warehouse_id) REFERENCES warehouses(organization_id, id),
  FOREIGN KEY (organization_id, variant_id) REFERENCES product_variants(organization_id, id),
  FOREIGN KEY (organization_id, batch_id) REFERENCES batches(organization_id, id)
);
CREATE INDEX ON stock_reservations (organization_id, order_id) WHERE status = 'active';

CREATE TABLE invoices (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  invoice_no text NOT NULL CHECK (length(invoice_no) <= 16),  -- GST rule 46(b)
  order_id uuid NOT NULL, customer_id uuid NOT NULL, warehouse_id uuid NOT NULL,
  device_id uuid,
  invoice_date date NOT NULL, due_date date NOT NULL,
  place_of_supply text NOT NULL,
  seller jsonb NOT NULL, buyer jsonb NOT NULL,       -- snapshots at issue time
  subtotal numeric(18,2) NOT NULL, discount_total numeric(18,2) NOT NULL,
  taxable_total numeric(18,2) NOT NULL,
  cgst_total numeric(18,2) NOT NULL, sgst_total numeric(18,2) NOT NULL, igst_total numeric(18,2) NOT NULL,
  round_off numeric(18,2) NOT NULL, grand_total numeric(18,2) NOT NULL,
  amount_settled numeric(18,2) NOT NULL DEFAULT 0,   -- payments + credit notes
  created_by uuid NOT NULL, created_at timestamptz NOT NULL DEFAULT now(),
  CHECK (amount_settled BETWEEN 0 AND grand_total),
  UNIQUE (organization_id, id), UNIQUE (organization_id, invoice_no), UNIQUE (organization_id, order_id),
  FOREIGN KEY (organization_id, order_id) REFERENCES sales_orders(organization_id, id),
  FOREIGN KEY (organization_id, customer_id) REFERENCES parties(organization_id, id),
  FOREIGN KEY (organization_id, warehouse_id) REFERENCES warehouses(organization_id, id),
  FOREIGN KEY (organization_id, device_id) REFERENCES devices(organization_id, id)
);
CREATE INDEX ON invoices (organization_id, invoice_date DESC);
CREATE INDEX ON invoices (organization_id, customer_id) WHERE amount_settled < grand_total;

CREATE FUNCTION invoice_guard() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  IF TG_OP = 'DELETE' OR to_jsonb(NEW) - 'amount_settled' IS DISTINCT FROM to_jsonb(OLD) - 'amount_settled' THEN
    RAISE EXCEPTION 'issued invoices are immutable; raise a credit note' USING ERRCODE = 'integrity_constraint_violation';
  END IF;
  RETURN NEW;
END $$;
CREATE TRIGGER invoices_immutable BEFORE UPDATE OR DELETE ON invoices FOR EACH ROW EXECUTE FUNCTION invoice_guard();

CREATE TABLE invoice_items (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  invoice_id uuid NOT NULL, line_no integer NOT NULL,
  variant_id uuid NOT NULL, batch_id uuid,
  description text NOT NULL, hsn_code text, batch_no text, expiry_date date,
  quantity numeric(18,3) NOT NULL CHECK (quantity > 0),
  unit_price numeric(18,4) NOT NULL, price_includes_tax boolean NOT NULL,
  discount_percent numeric(6,3) NOT NULL, gst_rate numeric(6,3) NOT NULL,
  discount numeric(18,2) NOT NULL, taxable numeric(18,2) NOT NULL,
  cgst numeric(18,2) NOT NULL, sgst numeric(18,2) NOT NULL, igst numeric(18,2) NOT NULL,
  line_total numeric(18,2) NOT NULL, unit_cost numeric(18,4) NOT NULL DEFAULT 0,
  UNIQUE (organization_id, id), UNIQUE (organization_id, invoice_id, line_no),
  FOREIGN KEY (organization_id, invoice_id) REFERENCES invoices(organization_id, id),
  FOREIGN KEY (organization_id, variant_id) REFERENCES product_variants(organization_id, id),
  FOREIGN KEY (organization_id, batch_id) REFERENCES batches(organization_id, id)
);

CREATE TABLE credit_notes (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  credit_note_no text NOT NULL CHECK (length(credit_note_no) <= 16),
  invoice_id uuid NOT NULL, customer_id uuid NOT NULL,
  reason text NOT NULL,
  taxable_total numeric(18,2) NOT NULL,
  cgst_total numeric(18,2) NOT NULL, sgst_total numeric(18,2) NOT NULL, igst_total numeric(18,2) NOT NULL,
  round_off numeric(18,2) NOT NULL, grand_total numeric(18,2) NOT NULL,
  created_by uuid NOT NULL, created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id), UNIQUE (organization_id, credit_note_no),
  FOREIGN KEY (organization_id, invoice_id) REFERENCES invoices(organization_id, id),
  FOREIGN KEY (organization_id, customer_id) REFERENCES parties(organization_id, id)
);
CREATE TABLE credit_note_items (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  credit_note_id uuid NOT NULL, invoice_item_id uuid NOT NULL,
  quantity numeric(18,3) NOT NULL CHECK (quantity > 0),
  restock boolean NOT NULL,
  taxable numeric(18,2) NOT NULL, cgst numeric(18,2) NOT NULL, sgst numeric(18,2) NOT NULL, igst numeric(18,2) NOT NULL,
  line_total numeric(18,2) NOT NULL,
  FOREIGN KEY (organization_id, credit_note_id) REFERENCES credit_notes(organization_id, id),
  FOREIGN KEY (organization_id, invoice_item_id) REFERENCES invoice_items(organization_id, id)
);
CREATE INDEX ON credit_note_items (organization_id, invoice_item_id);

CREATE TABLE shipments (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  order_id uuid NOT NULL,
  carrier text NOT NULL, tracking_no text,
  dispatched_at timestamptz NOT NULL DEFAULT now(), delivered_at timestamptz,
  created_by uuid NOT NULL,
  UNIQUE (organization_id, order_id),
  FOREIGN KEY (organization_id, order_id) REFERENCES sales_orders(organization_id, id)
);

------------------------------------------------------------------ finance
CREATE TABLE payments (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  payment_no text NOT NULL,
  direction text NOT NULL CHECK (direction IN ('in','out')),
  party_id uuid NOT NULL,
  method text NOT NULL CHECK (method IN ('cash','upi','card','bank_transfer','cheque')),
  amount numeric(18,2) NOT NULL CHECK (amount > 0),
  reference text, notes text,
  paid_at timestamptz NOT NULL,
  created_by uuid NOT NULL, created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id), UNIQUE (organization_id, payment_no),
  FOREIGN KEY (organization_id, party_id) REFERENCES parties(organization_id, id)
);
CREATE INDEX ON payments (organization_id, party_id, paid_at DESC);

CREATE TABLE payment_allocations (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  payment_id uuid NOT NULL, invoice_id uuid NOT NULL,
  amount numeric(18,2) NOT NULL CHECK (amount > 0),
  UNIQUE (organization_id, payment_id, invoice_id),
  FOREIGN KEY (organization_id, payment_id) REFERENCES payments(organization_id, id),
  FOREIGN KEY (organization_id, invoice_id) REFERENCES invoices(organization_id, id)
);

CREATE TABLE accounts (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  code text NOT NULL, name text NOT NULL,
  kind text NOT NULL CHECK (kind IN ('asset','liability','equity','income','expense')),
  UNIQUE (organization_id, id), UNIQUE (organization_id, code)
);
CREATE TABLE journal_entries (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  entry_date date NOT NULL,
  ref_type text NOT NULL, ref_id uuid NOT NULL,
  narration text NOT NULL,
  created_by uuid, created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id), UNIQUE (organization_id, ref_type, ref_id)
);
CREATE TABLE journal_lines (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  entry_id uuid NOT NULL, account_id uuid NOT NULL, party_id uuid,
  debit numeric(18,2) NOT NULL DEFAULT 0 CHECK (debit >= 0),
  credit numeric(18,2) NOT NULL DEFAULT 0 CHECK (credit >= 0),
  CHECK ((debit = 0) <> (credit = 0)),
  FOREIGN KEY (organization_id, entry_id) REFERENCES journal_entries(organization_id, id),
  FOREIGN KEY (organization_id, account_id) REFERENCES accounts(organization_id, id),
  FOREIGN KEY (organization_id, party_id) REFERENCES parties(organization_id, id)
);
CREATE INDEX ON journal_lines (organization_id, entry_id);
CREATE INDEX ON journal_lines (organization_id, account_id, party_id);

CREATE FUNCTION journal_must_balance() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE diff numeric;
BEGIN
  SELECT coalesce(sum(debit) - sum(credit), 0) INTO diff FROM journal_lines
   WHERE organization_id = NEW.organization_id AND entry_id = NEW.entry_id;
  IF diff <> 0 THEN
    RAISE EXCEPTION 'journal entry % is unbalanced by %', NEW.entry_id, diff USING ERRCODE = 'integrity_constraint_violation';
  END IF;
  RETURN NULL;
END $$;
CREATE CONSTRAINT TRIGGER journal_balanced AFTER INSERT ON journal_lines
  DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION journal_must_balance();

------------------------------------------------------------------ field force
CREATE TABLE visits (
  id uuid PRIMARY KEY,
  organization_id uuid NOT NULL REFERENCES organizations(id),
  user_id uuid NOT NULL, customer_id uuid NOT NULL,
  visited_at timestamptz NOT NULL,
  latitude numeric(9,6) CHECK (latitude BETWEEN -90 AND 90),
  longitude numeric(9,6) CHECK (longitude BETWEEN -180 AND 180),
  purpose text NOT NULL, outcome text, notes text,
  next_visit_date date, order_id uuid,
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (organization_id, id),
  FOREIGN KEY (organization_id, user_id) REFERENCES users(organization_id, id),
  FOREIGN KEY (organization_id, customer_id) REFERENCES parties(organization_id, id),
  FOREIGN KEY (organization_id, order_id) REFERENCES sales_orders(organization_id, id)
);
CREATE INDEX ON visits (organization_id, user_id, visited_at DESC);

------------------------------------------------------------------ sync
-- Result of every mutation pushed by an offline client; replays return the stored result.
CREATE TABLE sync_mutations (
  organization_id uuid NOT NULL REFERENCES organizations(id),
  mutation_id uuid NOT NULL,
  user_id uuid NOT NULL, device_id uuid,
  kind text NOT NULL, payload jsonb NOT NULL,
  status text NOT NULL CHECK (status IN ('applied','rejected')),
  error_code text, error_message text, result jsonb,
  warnings text[] NOT NULL DEFAULT '{}',
  client_created_at timestamptz NOT NULL,
  processed_at timestamptz NOT NULL DEFAULT now(),
  resolved_at timestamptz, resolution_note text,
  PRIMARY KEY (organization_id, mutation_id),
  FOREIGN KEY (organization_id, device_id) REFERENCES devices(organization_id, id)
);
CREATE INDEX ON sync_mutations (organization_id, processed_at DESC) WHERE status = 'rejected' AND resolved_at IS NULL;

-- Change feed for pull sync. Cursor is (txid, seq): readers only see txid < pg_snapshot_xmin(),
-- so a slow transaction can never commit "behind" a cursor that was already handed out.
CREATE TABLE sync_changes (
  seq bigint GENERATED ALWAYS AS IDENTITY,
  txid xid8 NOT NULL DEFAULT pg_current_xact_id(),
  organization_id uuid NOT NULL,
  entity text NOT NULL CHECK (entity IN ('catalog_item','customer','price_list_item','price_list','warehouse')),
  entity_id uuid NOT NULL,
  deleted boolean NOT NULL DEFAULT false,
  PRIMARY KEY (organization_id, txid, seq)
);

CREATE FUNCTION log_sync_change() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE r record;
BEGIN
  IF TG_OP = 'DELETE' THEN r := OLD; ELSE r := NEW; END IF;
  INSERT INTO sync_changes (organization_id, entity, entity_id, deleted)
  VALUES (r.organization_id, TG_ARGV[0], r.id, TG_OP = 'DELETE');
  RETURN NULL;
END $$;
CREATE FUNCTION log_product_sync_change() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  INSERT INTO sync_changes (organization_id, entity, entity_id)
  SELECT organization_id, 'catalog_item', id FROM product_variants
   WHERE organization_id = NEW.organization_id AND product_id = NEW.id;
  RETURN NULL;
END $$;
CREATE TRIGGER sync_feed AFTER INSERT OR UPDATE OR DELETE ON product_variants FOR EACH ROW EXECUTE FUNCTION log_sync_change('catalog_item');
CREATE TRIGGER sync_feed AFTER UPDATE ON products FOR EACH ROW EXECUTE FUNCTION log_product_sync_change();
CREATE TRIGGER sync_feed AFTER INSERT OR UPDATE OR DELETE ON price_lists FOR EACH ROW EXECUTE FUNCTION log_sync_change('price_list');
CREATE TRIGGER sync_feed AFTER INSERT OR UPDATE OR DELETE ON price_list_items FOR EACH ROW EXECUTE FUNCTION log_sync_change('price_list_item');
CREATE TRIGGER sync_feed AFTER INSERT OR UPDATE OR DELETE ON warehouses FOR EACH ROW EXECUTE FUNCTION log_sync_change('warehouse');
CREATE TRIGGER sync_feed_w AFTER INSERT OR UPDATE ON parties FOR EACH ROW WHEN (NEW.kind = 'customer') EXECUTE FUNCTION log_sync_change('customer');

------------------------------------------------------------------ guards
DO $$
DECLARE t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['roles','territories','categories','products','product_variants','price_lists','price_list_items',
    'parties','devices','document_sequences','idempotency_keys','audit_log','warehouses','batches','stock_balances',
    'stock_movements','stock_transfers','purchase_orders','purchase_order_items','goods_receipts','goods_receipt_items',
    'sales_orders','sales_order_items','stock_reservations','invoices','invoice_items','credit_notes','credit_note_items',
    'shipments','payments','payment_allocations','accounts','journal_entries','journal_lines','visits','sync_mutations','sync_changes']
  LOOP PERFORM enable_tenant_rls(t::regclass); END LOOP;

  FOREACH t IN ARRAY ARRAY['stock_movements','audit_log','journal_entries','journal_lines','payments','payment_allocations',
    'invoice_items','credit_notes','credit_note_items','goods_receipts','goods_receipt_items']
  LOOP EXECUTE format('CREATE TRIGGER append_only BEFORE UPDATE OR DELETE ON %I FOR EACH ROW EXECUTE FUNCTION forbid_change()', t); END LOOP;

  FOREACH t IN ARRAY ARRAY['organizations','products','product_variants','parties','users','purchase_orders','sales_orders','stock_reservations']
  LOOP EXECUTE format('CREATE TRIGGER touch BEFORE UPDATE ON %I FOR EACH ROW EXECUTE FUNCTION touch_updated_at()', t); END LOOP;

  -- login and token refresh happen before the tenant is known
  FOREACH t IN ARRAY ARRAY['users','refresh_tokens'] LOOP
    EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE %I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('CREATE POLICY tenant_isolation ON %I USING (organization_id = app_current_org() OR app_auth_scope())', t);
  END LOOP;
END $$;
