-- Offline credit checks need current balances, so a ledger posting re-sends the customer.
CREATE FUNCTION log_balance_sync_change() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
  INSERT INTO sync_changes (organization_id, entity, entity_id)
  SELECT organization_id, 'customer', id FROM parties
   WHERE organization_id = NEW.organization_id AND id = NEW.party_id AND kind = 'customer';
  RETURN NULL;
END $$;
CREATE TRIGGER sync_feed AFTER INSERT ON journal_lines
  FOR EACH ROW WHEN (NEW.party_id IS NOT NULL) EXECUTE FUNCTION log_balance_sync_change();
