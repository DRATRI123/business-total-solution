# Database design

PostgreSQL 16. Migrations: `database/migrations` (owner: Agent 02 / orchestrator). Applied with `businessos-server migrate`.

- Keys are UUIDs. Money `numeric(18,2)`, unit prices and costs `numeric(18,4)`, quantities `numeric(18,3)`. Timestamps `timestamptz`.
- Every table has `organization_id`, forced row level security and composite foreign keys.
- **Append-only by trigger**: stock_movements, journal_entries, journal_lines, payments, payment_allocations, invoice_items,
  credit_notes(+items), goods_receipts(+items), audit_log. `invoices` allow only `amount_settled` to change.
- `stock_balances` is a projection of `stock_movements` and active `stock_reservations`.
  Its `value` is what the balance stands for in the Inventory account.
- A deferred trigger rejects unbalanced journal entries at commit.
- `sync_changes` is filled by triggers on master data.

```mermaid
erDiagram
  organizations ||--o{ users : has
  roles ||--o{ users : grants
  products ||--|{ product_variants : has
  product_variants ||--o{ batches : has
  price_lists ||--o{ price_list_items : has
  parties }o--o| price_lists : uses
  purchase_orders ||--|{ purchase_order_items : has
  goods_receipts ||--|{ goods_receipt_items : has
  purchase_orders ||--o{ goods_receipts : receives
  parties ||--o{ sales_orders : places
  sales_orders ||--|{ sales_order_items : has
  sales_orders ||--o{ stock_reservations : holds
  sales_orders ||--o| invoices : billed_as
  sales_orders ||--o| shipments : ships
  invoices ||--|{ invoice_items : has
  invoices ||--o{ credit_notes : returned_by
  payments ||--o{ payment_allocations : settles
  invoices ||--o{ payment_allocations : settled_by
  journal_entries ||--|{ journal_lines : has
  stock_balances ||--o{ stock_movements : explained_by
  stock_shortfalls |o--o| invoice_items : "cost of goods sold before they arrived"
  segments ||--o{ campaigns : targets
  campaigns ||--o{ campaign_messages : sends
```

Not modelled yet: sales schemes, debit notes, ecommerce carts, marketplace and courier connections, e-invoice IRNs. Each arrives with its stage.
