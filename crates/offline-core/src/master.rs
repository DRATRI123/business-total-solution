//! Master data received from the server: read-only for the user, searchable offline.

use std::str::FromStr;

use businessos_contracts::{
    catalog::{CatalogItem, PriceList, PriceListItem},
    inventory::Warehouse,
    parties::Customer,
    sync::{Change, PullResponse, StockLevel, SyncEntity},
};
use rusqlite::{Connection, OptionalExtension, Row, params};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;

use crate::{
    error::{Error, Result, TransportError},
    store::Store,
};

/// A customer as known on this device.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalCustomer {
    #[serde(flatten)]
    pub customer: Customer,
    /// Created here and not received back from the server yet; `code` is empty.
    pub is_local: bool,
    /// The server's balance plus bills on credit minus receipts from here that it does not contain yet.
    /// Where that cannot be known, the higher figure. An estimate.
    pub estimated_outstanding: Decimal,
    /// Total of orders taken here that the server has not received yet.
    pub pending_orders: Decimal,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogHit {
    #[serde(flatten)]
    pub item: CatalogItem,
    /// Estimated stock in the requested warehouse.
    pub available: Decimal,
}

pub(crate) fn decimal(s: &str) -> Result<Decimal> {
    Decimal::from_str(s).map_err(|_| Error::damaged("number"))
}
pub(crate) fn uuid(s: &str) -> Result<Uuid> {
    Uuid::from_str(s).map_err(|_| Error::damaged("id"))
}

/// Decimal arithmetic panics on overflow, so absurd numbers are refused on arrival.
fn check_size(what: &str, v: Decimal) -> Result<()> {
    if v.abs() < Decimal::from(10_000_000_000_000_000i64) {
        return Ok(());
    }
    Err(TransportError::protocol(format!("{what} is out of range")).into())
}

/// Every word must start a word of the text: `par 500` finds "Paracetamol 500 mg".
fn fts_query(q: &str) -> Option<String> {
    let words: Vec<_> = q
        .split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .map(|w| format!("\"{}\"*", w.replace('"', "\"\"").replace('\0', "")))
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

fn sum(c: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<Decimal> {
    let mut st = c.prepare_cached(sql)?;
    let mut rows = st.query(args)?;
    let mut total = Decimal::ZERO;
    while let Some(r) = rows.next()? {
        total = total.checked_add(decimal(&r.get::<_, String>(0)?)?).ok_or(Error::damaged("total"))?;
    }
    Ok(total)
}

pub(crate) fn available(c: &Connection, warehouse: Uuid, variant: Uuid) -> Result<Decimal> {
    let args = || [warehouse.to_string(), variant.to_string()];
    let level =
        sum(c, "SELECT available FROM stock_levels WHERE warehouse_id = ?1 AND variant_id = ?2", args())?;
    Ok(level
        - sum(c, "SELECT quantity FROM stock_effects WHERE warehouse_id = ?1 AND variant_id = ?2", args())?)
}

/// `except` leaves out one document, for re-checking it.
pub(crate) fn outstanding(c: &Connection, customer: &Customer, except: Option<Uuid>) -> Result<Decimal> {
    // A receipt only counts while it is certain that the server will take it and has not yet done so.
    let local = sum(
        c,
        "SELECT credit_effect FROM documents WHERE customer_id = ?1 AND credit_effect IS NOT NULL AND id IS NOT ?2
           AND (kind <> 'payment.create' OR status = 'applied' OR (status = 'pending' AND NOT balance_seen))",
        params![customer.id.to_string(), except.map(|e| e.to_string())],
    )?;
    Ok(customer.outstanding + local)
}

pub(crate) fn pending_orders(c: &Connection, customer: Uuid) -> Result<Decimal> {
    sum(
        c,
        "SELECT grand_total FROM documents WHERE customer_id = ?1 AND kind = 'order.create' AND status = 'pending'",
        [customer.to_string()],
    )
}

pub(crate) fn catalog_item(c: &Connection, id: Uuid) -> Result<CatalogItem> {
    let data: Option<String> = c
        .prepare_cached("SELECT data FROM catalog WHERE id = ?1")?
        .query_row([id.to_string()], |r| r.get(0))
        .optional()?;
    Ok(serde_json::from_str(&data.ok_or_else(|| Error::not_found("product", id))?)?)
}

pub(crate) fn customer(c: &Connection, id: Uuid) -> Result<(Customer, bool)> {
    let row: Option<(String, bool)> = c
        .prepare_cached("SELECT data, is_local FROM customers WHERE id = ?1")?
        .query_row([id.to_string()], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let (data, local) = row.ok_or_else(|| Error::not_found("customer", id))?;
    Ok((serde_json::from_str(&data)?, local))
}

pub(crate) fn warehouse(c: &Connection, id: Option<Uuid>) -> Result<Warehouse> {
    let data: Option<String> = match id {
        Some(id) => c
            .query_row("SELECT data FROM warehouses WHERE id = ?1 AND active", [id.to_string()], |r| r.get(0))
            .optional()?,
        None => c
            .query_row("SELECT data FROM warehouses WHERE is_default AND active", [], |r| r.get(0))
            .optional()?,
    };
    Ok(serde_json::from_str(&data.ok_or_else(|| Error::not_found("warehouse", id))?)?)
}

pub(crate) fn save_customer(c: &Connection, cu: &Customer, is_local: bool, generation: i64) -> Result<()> {
    let digits: String = cu.phone.iter().flat_map(|p| p.chars()).filter(char::is_ascii_digit).collect();
    let part = |v: &Option<String>| v.clone().unwrap_or_default();
    // The last ten digits as well, so a number is found with or without its country code.
    let terms = format!(
        "{} {} {} {digits} {}",
        cu.code,
        part(&cu.contact_person),
        part(&cu.phone),
        &digits[digits.len().saturating_sub(10)..]
    );
    c.prepare_cached(
        "INSERT INTO customers (id, name, terms, is_local, gen, data) VALUES (?1,?2,?3,?4,?5,?6)
         ON CONFLICT (id) DO UPDATE SET name = excluded.name, terms = excluded.terms, is_local = excluded.is_local,
           gen = excluded.gen, data = excluded.data",
    )?
    .execute(params![cu.id.to_string(), cu.name, terms, is_local, generation, serde_json::to_string(cu)?])?;
    Ok(())
}

fn json_rows<T: DeserializeOwned>(c: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<Vec<T>> {
    let mut st = c.prepare_cached(sql)?;
    let rows = st.query_map(args, |r: &Row| r.get::<_, String>(0))?;
    rows.map(|r| Ok(serde_json::from_str(&r?)?)).collect()
}

impl Store {
    /// Active products whose name or SKU contains words starting with every word of `q`; exact SKU
    /// first, then by name. An empty `q` lists by name.
    pub fn search_catalog(&self, q: &str, warehouse_id: Option<Uuid>, limit: u32) -> Result<Vec<CatalogHit>> {
        self.read(|c| {
            let items: Vec<CatalogItem> = match fts_query(q) {
                Some(f) => json_rows(
                    c,
                    "SELECT c.data FROM catalog_fts f JOIN catalog c ON c.rid = f.rowid
                     WHERE catalog_fts MATCH ?1 AND c.active
                     ORDER BY c.sku <> ?2 COLLATE NOCASE, c.name COLLATE NOCASE LIMIT ?3",
                    params![f, q.trim(), limit],
                )?,
                None if q.trim().is_empty() => json_rows(
                    c,
                    "SELECT data FROM catalog WHERE active ORDER BY name COLLATE NOCASE LIMIT ?1",
                    [limit],
                )?,
                None => vec![],
            };
            with_stock(c, items, warehouse_id)
        })
    }

    /// Exact match on the scanned code; more than one hit only if products share a barcode.
    pub fn find_barcode(&self, barcode: &str, warehouse_id: Option<Uuid>) -> Result<Vec<CatalogHit>> {
        self.read(|c| {
            let items = json_rows(
                c,
                "SELECT data FROM catalog WHERE barcode = ?1 AND active ORDER BY name LIMIT 20",
                [barcode.trim()],
            )?;
            with_stock(c, items, warehouse_id)
        })
    }

    pub fn catalog_item(&self, variant_id: Uuid) -> Result<CatalogItem> {
        self.read(|c| catalog_item(c, variant_id))
    }

    /// By name, code, contact person or phone.
    pub fn search_customers(&self, q: &str, limit: u32) -> Result<Vec<LocalCustomer>> {
        self.read(|c| {
            let ids: Vec<String> = match fts_query(q) {
                Some(f) => c
                    .prepare_cached(
                        "SELECT c.id FROM customers_fts f JOIN customers c ON c.rid = f.rowid
                         WHERE customers_fts MATCH ?1 ORDER BY c.name COLLATE NOCASE LIMIT ?2",
                    )?
                    .query_map(params![f, limit], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?,
                None if q.trim().is_empty() => c
                    .prepare_cached("SELECT id FROM customers ORDER BY name COLLATE NOCASE LIMIT ?1")?
                    .query_map([limit], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?,
                None => vec![],
            };
            ids.iter().map(|id| local_customer(c, uuid(id)?)).collect()
        })
    }

    pub fn customer(&self, id: Uuid) -> Result<LocalCustomer> {
        self.read(|c| local_customer(c, id))
    }

    /// Active warehouses, the default one first.
    pub fn warehouses(&self) -> Result<Vec<Warehouse>> {
        self.read(|c| {
            json_rows(c, "SELECT data FROM warehouses WHERE active ORDER BY NOT is_default, id", [])
        })
    }

    /// Active price lists.
    pub fn price_lists(&self) -> Result<Vec<PriceList>> {
        self.read(|c| json_rows(c, "SELECT data FROM price_lists WHERE active ORDER BY id", []))
    }

    /// Last server stock minus local sales it has not counted yet. An estimate; may be negative.
    pub fn available_stock(&self, warehouse_id: Uuid, variant_id: Uuid) -> Result<Decimal> {
        self.read(|c| available(c, warehouse_id, variant_id))
    }

    pub(crate) fn cursor(&self) -> Result<Option<String>> {
        self.read(|c| Ok(c.query_row("SELECT cursor FROM sync_state", [], |r| r.get(0))?))
    }

    /// Makes the next sync fetch all master data again. What is here stays usable meanwhile; records
    /// the server no longer has go away when the full pull completes. Local documents are not touched.
    pub fn request_full_resync(&self) -> Result<()> {
        self.write(|tx| {
            tx.execute(
                "UPDATE sync_state SET cursor = NULL, generation = generation + 1, resyncing = 1",
                [],
            )?;
            Ok(())
        })
    }

    /// Applies one pulled page together with its cursor, or nothing of it.
    pub(crate) fn apply_page(&self, page: &PullResponse) -> Result<()> {
        self.write(|tx| {
            let (generation, resyncing): (i64, bool) =
                tx.query_row("SELECT generation, resyncing FROM sync_state", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
            for change in &page.changes {
                apply_change(tx, change, generation)?;
            }
            tx.execute("UPDATE sync_state SET cursor = ?1", [&page.cursor])?;
            if !page.has_more {
                // These may have been accepted before the balance was pulled, in which case it is not sent
                // again. After a complete pull it is current either way.
                tx.execute(
                    "UPDATE documents SET credit_effect = NULL
                     WHERE status = 'applied' AND balance_seen AND credit_effect IS NOT NULL",
                    [],
                )?;
            }
            if resyncing && !page.has_more {
                for table in ["catalog", "price_lists", "price_list_items", "warehouses"] {
                    tx.execute(&format!("DELETE FROM {table} WHERE gen < ?1"), [generation])?;
                }
                // A customer created here stays until the server has accepted it.
                tx.execute(
                    "DELETE FROM customers WHERE gen < ?1 AND NOT (is_local AND EXISTS
                       (SELECT 1 FROM documents d WHERE d.id = customers.id AND d.status IN ('pending','rejected')))",
                    [generation],
                )?;
                tx.execute("UPDATE sync_state SET resyncing = 0", [])?;
            }
            Ok(())
        })
    }

    /// Replaces the stock levels of `scope` (all warehouses when None). Local sales the server has
    /// already accepted are part of these levels, so their local effect ends here.
    pub(crate) fn apply_stock(&self, scope: Option<Uuid>, levels: &[StockLevel]) -> Result<()> {
        let scope = scope.map(|s| s.to_string());
        self.write(|tx| {
            tx.execute("DELETE FROM stock_levels WHERE ?1 IS NULL OR warehouse_id = ?1", [&scope])?;
            let mut insert = tx.prepare_cached("INSERT OR REPLACE INTO stock_levels VALUES (?1,?2,?3)")?;
            for l in levels {
                check_size("stock level", l.available)?;
                let wh = l.warehouse_id.to_string();
                if scope.as_ref().is_none_or(|s| *s == wh) {
                    insert.execute(params![wh, l.variant_id.to_string(), l.available.to_string()])?;
                }
            }
            tx.execute(
                "DELETE FROM stock_effects WHERE (?1 IS NULL OR warehouse_id = ?1)
                   AND document_id IN (SELECT id FROM documents WHERE status = 'applied')",
                [&scope],
            )?;
            Ok(())
        })
    }
}

fn with_stock(c: &Connection, items: Vec<CatalogItem>, wh: Option<Uuid>) -> Result<Vec<CatalogHit>> {
    let wh = match wh {
        Some(id) => Some(id),
        None => warehouse(c, None).ok().map(|w| w.id),
    };
    items
        .into_iter()
        .map(|item| {
            let available = wh.map_or(Ok(Decimal::ZERO), |w| available(c, w, item.variant_id))?;
            Ok(CatalogHit { item, available })
        })
        .collect()
}

fn local_customer(c: &Connection, id: Uuid) -> Result<LocalCustomer> {
    let (customer, is_local) = customer(c, id)?;
    let estimated_outstanding = outstanding(c, &customer, None)?;
    let pending_orders = pending_orders(c, id)?;
    Ok(LocalCustomer { customer, is_local, estimated_outstanding, pending_orders })
}

fn apply_change(c: &Connection, change: &Change, generation: i64) -> Result<()> {
    let id = change.id.to_string();
    if change.deleted {
        match change.entity {
            SyncEntity::CatalogItem => c.execute("DELETE FROM catalog WHERE id = ?1", [&id])?,
            SyncEntity::Customer => {
                c.execute("DELETE FROM customers WHERE id = ?1 AND NOT is_local", [&id])?
            }
            SyncEntity::PriceList => {
                c.execute("DELETE FROM price_list_items WHERE price_list_id = ?1", [&id])?;
                c.execute("DELETE FROM price_lists WHERE id = ?1", [&id])?
            }
            SyncEntity::PriceListItem => c.execute("DELETE FROM price_list_items WHERE id = ?1", [&id])?,
            SyncEntity::Warehouse => c.execute("DELETE FROM warehouses WHERE id = ?1", [&id])?,
        };
        return Ok(());
    }
    fn parse<T: DeserializeOwned>(change: &Change, id: impl Fn(&T) -> Uuid) -> Result<T> {
        let fail =
            |m: String| TransportError::protocol(format!("{} {}: {m}", change.entity.as_str(), change.id));
        let data = change.data.as_ref().ok_or_else(|| fail("no data".into()))?;
        let v = T::deserialize(data).map_err(|e| fail(e.to_string()))?;
        if id(&v) != change.id {
            return Err(fail("id mismatch".into()).into());
        }
        Ok(v)
    }
    match change.entity {
        SyncEntity::CatalogItem => {
            let i: CatalogItem = parse(change, |v: &CatalogItem| v.variant_id)?;
            let barcode = i.barcode.as_deref().map(str::trim).filter(|b| !b.is_empty());
            c.prepare_cached(
                "INSERT INTO catalog (id, name, sku, barcode, active, gen, data) VALUES (?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT (id) DO UPDATE SET name = excluded.name, sku = excluded.sku, barcode = excluded.barcode,
                   active = excluded.active, gen = excluded.gen, data = excluded.data",
            )?
            .execute(params![id, i.name, i.sku, barcode, i.is_active, generation, serde_json::to_string(&i)?])?;
        }
        SyncEntity::Customer => {
            let cu: Customer = parse(change, |v: &Customer| v.id)?;
            check_size("customer balance", cu.outstanding)?;
            check_size("credit limit", cu.credit_limit.unwrap_or_default())?;
            save_customer(c, &cu, false, generation)?;
            // The pulled balance already contains what the server has accepted from here.
            c.prepare_cached(
                "UPDATE documents SET credit_effect = iif(status = 'applied', NULL, credit_effect), balance_seen = 1
                 WHERE customer_id = ?1 AND credit_effect IS NOT NULL AND status IN ('pending','applied')",
            )?
            .execute([&id])?;
        }
        SyncEntity::PriceList => {
            let l: PriceList = parse(change, |v: &PriceList| v.id)?;
            c.prepare_cached("INSERT OR REPLACE INTO price_lists VALUES (?1,?2,?3,?4,?5)")?.execute(
                params![
                    id,
                    l.channel.map(|c| c.as_str()),
                    l.is_active,
                    generation,
                    serde_json::to_string(&l)?
                ],
            )?;
        }
        SyncEntity::PriceListItem => {
            let i: PriceListItem = parse(change, |v: &PriceListItem| v.id)?;
            c.prepare_cached("INSERT OR REPLACE INTO price_list_items VALUES (?1,?2,?3,?4,?5,?6)")?.execute(
                params![
                    id,
                    i.price_list_id.to_string(),
                    i.variant_id.to_string(),
                    i.min_qty.to_string(),
                    i.price.to_string(),
                    generation
                ],
            )?;
        }
        SyncEntity::Warehouse => {
            let w: Warehouse = parse(change, |v: &Warehouse| v.id)?;
            c.prepare_cached("INSERT OR REPLACE INTO warehouses VALUES (?1,?2,?3,?4,?5)")?
                .execute(params![id, w.is_default, w.is_active, generation, serde_json::to_string(&w)?])?;
        }
    }
    Ok(())
}
