-- The customer's balance was pulled again while this record was undecided, so it may already include it.
ALTER TABLE documents ADD COLUMN balance_seen INTEGER NOT NULL DEFAULT 0;
-- What the server computed, and whether that differs from the total computed here.
ALTER TABLE documents ADD COLUMN server_total TEXT;
ALTER TABLE documents ADD COLUMN total_differs INTEGER NOT NULL DEFAULT 0;
-- Tills saved before the server reported this; the next sync fills it in.
UPDATE meta SET value = json_insert(value, '$.fiscal_year', '') WHERE key = 'device';
