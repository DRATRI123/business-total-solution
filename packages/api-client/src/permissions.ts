/** Mirrors crates/contracts/src/permissions.rs; client.test.ts fails when they differ. */
export const PERMISSIONS = [
  "org.manage",
  "users.read",
  "users.manage",
  "audit.read",
  "products.read",
  "products.write",
  "pricing.read",
  "pricing.write",
  "customers.read",
  "customers.write",
  "suppliers.read",
  "suppliers.write",
  "inventory.read",
  "inventory.write",
  "purchases.read",
  "purchases.write",
  "orders.read",
  "orders.read_all",
  "orders.create",
  "orders.approve",
  "orders.override_credit",
  "orders.override_price",
  "orders.fulfil",
  "invoices.read",
  "invoices.create",
  "returns.create",
  "payments.read",
  "payments.create",
  "accounting.read",
  "accounting.close",
  "pos.sell",
  "visits.read_all",
  "visits.create",
  "reports.read",
  "marketing.read",
  "marketing.manage",
  "sync.manage",
] as const;

export type Permission = (typeof PERMISSIONS)[number];

export function grants(held: readonly string[], needed: Permission) {
  return held.includes("*") || held.includes(needed);
}
