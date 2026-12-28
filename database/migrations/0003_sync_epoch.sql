-- Pull cursors contain transaction ids, which mean nothing in another cluster. The epoch is part
-- of every cursor; restoring a dump changes it (sync_begin_new_epoch) and clients resync fully.
CREATE TABLE sync_epoch (
  only_row boolean PRIMARY KEY DEFAULT true CHECK (only_row),
  epoch uuid NOT NULL DEFAULT gen_random_uuid()
);
INSERT INTO sync_epoch DEFAULT VALUES;

CREATE FUNCTION sync_begin_new_epoch() RETURNS void LANGUAGE sql AS $$
  UPDATE sync_changes SET txid = '3'::xid8;
  UPDATE sync_epoch SET epoch = gen_random_uuid();
$$;
