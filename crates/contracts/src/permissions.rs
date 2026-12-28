//! Permission strings and the default roles created for every organization.

pub const ALL: &[&str] = &[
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
];

/// (role name, permissions). The owner role holds the wildcard `*`.
pub const DEFAULT_ROLES: &[(&str, &[&str])] = &[
    ("Owner", &["*"]),
    (
        "Sales Manager",
        &[
            "products.read",
            "pricing.read",
            "customers.read",
            "customers.write",
            "inventory.read",
            "orders.read",
            "orders.read_all",
            "orders.create",
            "orders.approve",
            "orders.override_price",
            "invoices.read",
            "payments.read",
            "visits.read_all",
            "visits.create",
            "reports.read",
            "marketing.read",
            "marketing.manage",
        ],
    ),
    (
        "Medical Representative",
        &[
            "products.read",
            "pricing.read",
            "customers.read",
            "customers.write",
            "inventory.read",
            "orders.read",
            "orders.create",
            "payments.create",
            "visits.create",
        ],
    ),
    (
        "Warehouse",
        &[
            "products.read",
            "suppliers.read",
            "customers.read",
            "inventory.read",
            "inventory.write",
            "purchases.read",
            "purchases.write",
            "orders.read",
            "orders.read_all",
            "orders.fulfil",
        ],
    ),
    (
        "Accountant",
        &[
            "products.read",
            "customers.read",
            "customers.write",
            "suppliers.read",
            "suppliers.write",
            "purchases.read",
            "orders.read",
            "orders.read_all",
            "invoices.read",
            "invoices.create",
            "returns.create",
            "payments.read",
            "payments.create",
            "accounting.read",
            "accounting.close",
            "reports.read",
        ],
    ),
    ("Cashier", &["products.read", "pricing.read", "customers.read", "inventory.read", "pos.sell"]),
];

pub fn grants(held: &[String], needed: &str) -> bool {
    held.iter().any(|p| p == "*" || p == needed)
}

#[cfg(test)]
mod tests {
    #[test]
    fn default_roles_only_use_known_permissions() {
        for (role, perms) in super::DEFAULT_ROLES {
            for p in *perms {
                assert!(*p == "*" || super::ALL.contains(p), "{role}: {p}");
            }
        }
    }
}
