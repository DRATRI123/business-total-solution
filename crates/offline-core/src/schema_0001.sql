CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT, WITHOUT ROWID;

CREATE TABLE sync_state (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  cursor TEXT,
  generation INTEGER NOT NULL,       -- master rows carry the generation of the full pull that last saw them
  resyncing INTEGER NOT NULL,        -- a full pull has started and not yet completed
  last_success TEXT,
  last_error TEXT
) STRICT;
INSERT INTO sync_state VALUES (1, NULL, 1, 1, NULL, NULL);

-- Master data: search columns plus the full contract record as JSON. Decimals are always text.
CREATE TABLE catalog (
  rid INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL, sku TEXT NOT NULL, barcode TEXT,
  active INTEGER NOT NULL, gen INTEGER NOT NULL, data TEXT NOT NULL
) STRICT;
CREATE INDEX catalog_barcode ON catalog (barcode) WHERE barcode IS NOT NULL;
CREATE VIRTUAL TABLE catalog_fts USING fts5(name, sku, tokenize = 'unicode61 remove_diacritics 2', prefix = '1 2 3');
CREATE TRIGGER catalog_ai AFTER INSERT ON catalog BEGIN
  INSERT INTO catalog_fts (rowid, name, sku) VALUES (new.rid, new.name, new.sku);
END;
CREATE TRIGGER catalog_ad AFTER DELETE ON catalog BEGIN DELETE FROM catalog_fts WHERE rowid = old.rid; END;
CREATE TRIGGER catalog_au AFTER UPDATE OF name, sku ON catalog WHEN old.name <> new.name OR old.sku <> new.sku BEGIN
  UPDATE catalog_fts SET name = new.name, sku = new.sku WHERE rowid = new.rid;
END;

CREATE TABLE customers (
  rid INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL, terms TEXT NOT NULL,   -- terms: code, contact, phone
  is_local INTEGER NOT NULL,                 -- created here, not yet received from the server
  gen INTEGER NOT NULL, data TEXT NOT NULL
) STRICT;
CREATE VIRTUAL TABLE customers_fts USING fts5(name, terms, tokenize = 'unicode61 remove_diacritics 2', prefix = '1 2 3');
CREATE TRIGGER customers_ai AFTER INSERT ON customers BEGIN
  INSERT INTO customers_fts (rowid, name, terms) VALUES (new.rid, new.name, new.terms);
END;
CREATE TRIGGER customers_ad AFTER DELETE ON customers BEGIN DELETE FROM customers_fts WHERE rowid = old.rid; END;
CREATE TRIGGER customers_au AFTER UPDATE OF name, terms ON customers WHEN old.name <> new.name OR old.terms <> new.terms BEGIN
  UPDATE customers_fts SET name = new.name, terms = new.terms WHERE rowid = new.rid;
END;

CREATE TABLE price_lists (
  id TEXT PRIMARY KEY, channel TEXT, active INTEGER NOT NULL, gen INTEGER NOT NULL, data TEXT NOT NULL
) STRICT, WITHOUT ROWID;
CREATE TABLE price_list_items (
  id TEXT PRIMARY KEY, price_list_id TEXT NOT NULL, variant_id TEXT NOT NULL,
  min_qty TEXT NOT NULL, price TEXT NOT NULL, gen INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX price_list_items_variant ON price_list_items (variant_id, price_list_id);
CREATE INDEX price_list_items_list ON price_list_items (price_list_id);

CREATE TABLE warehouses (
  id TEXT PRIMARY KEY, is_default INTEGER NOT NULL, active INTEGER NOT NULL, gen INTEGER NOT NULL, data TEXT NOT NULL
) STRICT, WITHOUT ROWID;

-- As last reported by the server; local sales it does not know yet are in stock_effects.
CREATE TABLE stock_levels (
  warehouse_id TEXT NOT NULL, variant_id TEXT NOT NULL, available TEXT NOT NULL,
  PRIMARY KEY (warehouse_id, variant_id)
) STRICT, WITHOUT ROWID;

CREATE TABLE invoice_serials (
  series TEXT NOT NULL, fiscal_year TEXT NOT NULL, last_serial INTEGER NOT NULL,
  PRIMARY KEY (series, fiscal_year)
) STRICT, WITHOUT ROWID;

CREATE TABLE documents (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL,
  mutation_id TEXT NOT NULL,         -- the current outbox entry
  status TEXT NOT NULL CHECK (status IN ('pending','applied','rejected','discarded')),
  fingerprint TEXT NOT NULL,         -- of the caller's input, to tell a repeated call from an id clash
  customer_id TEXT, customer_name TEXT,
  related_id TEXT,                   -- the order a visit refers to
  document_no TEXT, grand_total TEXT,
  payload TEXT NOT NULL, priced TEXT,
  credit_effect TEXT,                -- change to the customer's balance the server has not reported back yet
  error_code TEXT, error_message TEXT, warnings TEXT NOT NULL DEFAULT '[]',
  discard_reason TEXT,
  created_at TEXT NOT NULL, settled_at TEXT
) STRICT, WITHOUT ROWID;
CREATE INDEX documents_status ON documents (status, created_at);
CREATE INDEX documents_customer ON documents (customer_id);
CREATE INDEX documents_related ON documents (related_id) WHERE related_id IS NOT NULL;
CREATE UNIQUE INDEX documents_bill_no ON documents (document_no) WHERE kind = 'pos_sale.create';

CREATE TABLE outbox (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  mutation_id TEXT NOT NULL UNIQUE,
  document_id TEXT NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
  kind TEXT NOT NULL, payload TEXT NOT NULL, created_at TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('pending','applied','rejected','superseded','discarded')),
  settled_at TEXT
) STRICT;
CREATE INDEX outbox_pending ON outbox (seq) WHERE status = 'pending';
CREATE INDEX outbox_document ON outbox (document_id);

CREATE TABLE stock_effects (
  document_id TEXT NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
  warehouse_id TEXT NOT NULL, variant_id TEXT NOT NULL, quantity TEXT NOT NULL,
  PRIMARY KEY (warehouse_id, variant_id, document_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX stock_effects_document ON stock_effects (document_id);
