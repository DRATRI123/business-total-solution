//! Turns order lines into priced and taxed lines. The only place where sales prices are decided.
use std::collections::HashMap;

use businessos_contracts::{
    Channel, PriceSource,
    parties::PartyStatus,
    sales::{OrderInput, OrderItemInput, Quote, QuoteLine},
};
use businessos_domain::{
    credit::CreditPosition,
    gst::{self, DocumentTotals, LineAmounts, LineInput, Supply, sale_rate},
    pricing::{PriceBreak, resolve_price},
};

use super::support::{MAX_LINES, text_enum, totals};
use crate::{
    kernel::{ledger::Account, today},
    prelude::*,
};

#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct Customer {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub gstin: Option<String>,
    pub drug_license_no: Option<String>,
    pub state_code: String,
    pub billing_address: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub credit_limit: Option<Decimal>,
    pub credit_days: i32,
    pub price_list_id: Option<Uuid>,
    status: String,
}

macro_rules! customer_sql {
    ($tail:literal) => {
        concat!(
            "SELECT id, code, name, gstin, drug_license_no, state_code, billing_address, phone, email,
                    credit_limit, credit_days, price_list_id, status
             FROM parties WHERE kind = 'customer' AND id = $1",
            $tail
        )
    };
}

impl Customer {
    pub async fn load(tx: &mut Tx, id: Uuid) -> ApiResult<Self> {
        sqlx::query_as(customer_sql!(""))
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(ApiError::NotFound("customer"))
    }

    /// Serializes everything that changes a customer's receivable or credit commitment.
    /// NO KEY UPDATE leaves foreign key checks of unrelated inserts unblocked.
    pub async fn lock(tx: &mut Tx, id: Uuid) -> ApiResult<Self> {
        sqlx::query_as(customer_sql!(" FOR NO KEY UPDATE"))
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(ApiError::NotFound("customer"))
    }

    pub fn status(&self) -> ApiResult<PartyStatus> {
        text_enum(&self.status)
    }

    pub fn is_walk_in(&self) -> bool {
        self.code == "WALKIN"
    }

    pub fn require_approved(&self) -> ApiResult<()> {
        match self.status()? {
            PartyStatus::Approved => Ok(()),
            PartyStatus::Pending => Err(ApiError::conflict(
                "CUSTOMER_NOT_APPROVED",
                format!("{} is awaiting approval", self.name),
            )),
            PartyStatus::Blocked => {
                Err(ApiError::conflict("CUSTOMER_NOT_APPROVED", format!("{} is blocked", self.name)))
            }
        }
    }

    pub async fn credit(&self, tx: &mut Tx) -> ApiResult<CreditPosition> {
        let outstanding = ledger::party_balance(tx, self.id, Account::Receivable).await?;
        let committed = sqlx::query_scalar(
            "SELECT coalesce(sum(grand_total), 0) FROM sales_orders WHERE customer_id = $1 AND status = 'approved'",
        )
        .bind(self.id)
        .fetch_one(&mut **tx)
        .await?;
        Ok(CreditPosition { limit: self.credit_limit, outstanding, committed })
    }

    pub async fn require_credit(&self, tx: &mut Tx, amount: Decimal) -> ApiResult<()> {
        let position = self.credit(tx).await?;
        if position.allows(amount) {
            return Ok(());
        }
        let available = position.available().unwrap_or_default();
        Err(ApiError::conflict(
            "CREDIT_LIMIT_EXCEEDED",
            format!("{}: needs {amount} of credit, {available} is available", self.name),
        ))
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct Warehouse {
    pub id: Uuid,
    pub name: String,
    pub state_code: String,
    pub is_active: bool,
    /// Registration to invoice under: its own, or the organization's when in the same state.
    pub gstin: Option<String>,
    pub address: Option<String>,
    registered: bool,
}

impl Warehouse {
    /// Sells under a GSTIN, and so charges GST.
    pub fn charges_gst(&self) -> bool {
        self.gstin.is_some()
    }

    pub fn require_registered(&self) -> ApiResult<()> {
        if self.registered {
            return Ok(());
        }
        Err(ApiError::conflict(
            "INVALID_STATE",
            format!(
                "{} is in another state and needs its own GSTIN before anything is sold from it",
                self.name
            ),
        ))
    }
}

/// The given warehouse, or the organization's default.
pub(crate) async fn load_warehouse(tx: &mut Tx, id: Option<Uuid>) -> ApiResult<Warehouse> {
    sqlx::query_as(
        "SELECT w.id, w.name, w.state_code, w.is_active, w.gstin IS NOT NULL OR w.state_code = o.state_code AS registered,
                coalesce(w.gstin, CASE WHEN w.state_code = o.state_code THEN o.gstin END) AS gstin,
                coalesce(w.address, CASE WHEN w.state_code = o.state_code THEN o.address END) AS address
         FROM warehouses w JOIN organizations o ON o.id = w.organization_id
         WHERE CASE WHEN $1::uuid IS NULL THEN w.is_default ELSE w.id = $1 END",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| ApiError::field("warehouse_id", "does not exist"))
}

/// Discounts are part of `pos.sell`, but one this large on a bill nobody could check is worth a look.
const NOTABLE_DISCOUNT: Decimal = rust_decimal::dec!(25);

/// How far the caller is trusted with prices.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trust {
    /// Prices and discounts need `orders.override_price`.
    Order,
    /// Discounts are part of `pos.sell`, prices are not.
    Counter,
    /// The bill is already printed: its prices stand and differences become warnings.
    OfflineBill,
}

pub(crate) struct PricedLine {
    pub variant_id: Uuid,
    pub description: String,
    pub hsn_code: Option<String>,
    pub price_source: PriceSource,
    pub input: LineInput,
    pub amounts: LineAmounts,
}

pub(crate) struct Priced {
    pub lines: Vec<PricedLine>,
    pub totals: DocumentTotals,
    pub place_of_supply: String,
    pub warnings: Vec<String>,
}

#[derive(sqlx::FromRow)]
struct VariantRow {
    id: Uuid,
    name: String,
    hsn_code: Option<String>,
    gst_rate: Decimal,
    sale_price: Decimal,
    sale_price_includes_tax: bool,
    is_active: bool,
}

pub(crate) async fn price_lines(
    tx: &mut Tx,
    s: &Session,
    channel: Channel,
    customer: &Customer,
    warehouse: &Warehouse,
    items: &[OrderItemInput],
    trust: Trust,
) -> ApiResult<Priced> {
    if items.is_empty() || items.len() > MAX_LINES {
        return Err(ApiError::field("items", format!("must have 1 to {MAX_LINES} lines")));
    }
    let mut warnings = Vec::new();
    if !warehouse.is_active {
        if trust != Trust::OfflineBill {
            return Err(ApiError::field("warehouse_id", "is not active"));
        }
        warnings.push(format!("warehouse {} is no longer active", warehouse.name));
    }
    if trust != Trust::OfflineBill {
        warehouse.require_registered()?;
    } else if !warehouse.registered {
        warnings.push(format!(
            "{} is in another state and has no GSTIN; the bill is booked without one",
            warehouse.name
        ));
    }

    let ids: Vec<Uuid> = items.iter().map(|i| i.variant_id).collect();
    let variants: HashMap<Uuid, VariantRow> = sqlx::query_as::<_, VariantRow>(
        "SELECT v.id, trim(p.name || ' ' || v.name) AS name, p.hsn_code, p.gst_rate, v.sale_price,
                v.sale_price_includes_tax, v.is_active AND p.is_active AS is_active
         FROM product_variants v JOIN products p ON p.organization_id = v.organization_id AND p.id = v.product_id
         WHERE v.id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .map(|mut v| {
        v.gst_rate = sale_rate(warehouse.gstin.as_deref(), v.gst_rate);
        (v.id, v)
    })
    .collect();
    let mut breaks: HashMap<Uuid, Vec<PriceBreak>> = HashMap::new();
    let mut channel_list = None;
    let rows: Vec<(Uuid, Uuid, Decimal, Decimal, bool, bool)> = sqlx::query_as(
        "SELECT i.variant_id, l.id, i.min_qty, i.price, l.prices_include_tax, coalesce(l.channel = $3, false)
         FROM price_lists l JOIN price_list_items i ON i.organization_id = l.organization_id AND i.price_list_id = l.id
         WHERE l.is_active AND (l.id = $2 OR l.channel = $3) AND i.variant_id = ANY($1)",
    )
    .bind(&ids)
    .bind(customer.price_list_id)
    .bind(channel.as_str())
    .fetch_all(&mut **tx)
    .await?;
    for (variant, price_list_id, min_qty, price, includes_tax, for_channel) in rows {
        if for_channel {
            channel_list = Some(price_list_id);
        }
        breaks.entry(variant).or_default().push(PriceBreak { price_list_id, min_qty, price, includes_tax });
    }

    let place_of_supply = match channel {
        Channel::Pos => warehouse.state_code.clone(),
        _ => customer.state_code.clone(),
    };
    let supply = Supply::from_states(&warehouse.state_code, &place_of_supply);
    let mut lines = Vec::with_capacity(items.len());
    for (n, item) in items.iter().enumerate() {
        let at = |field: &str| format!("items[{n}].{field}");
        let v = variants
            .get(&item.variant_id)
            .ok_or_else(|| ApiError::field(at("variant_id"), "does not exist"))?;
        if !v.is_active {
            if trust != Trust::OfflineBill {
                return Err(ApiError::field(at("variant_id"), format!("{} is not active", v.name)));
            }
            warnings.push(format!("{} is no longer active", v.name));
        }
        if item.discount_percent.normalize().scale() > 3 {
            return Err(ApiError::field(at("discount_percent"), "has more than 3 decimals"));
        }
        if !item.discount_percent.is_zero() && trust == Trust::Order {
            s.require("orders.override_price")?;
        }
        if item.discount_percent >= NOTABLE_DISCOUNT && trust == Trust::OfflineBill {
            warnings.push(format!("{}: {}% discount", v.name, item.discount_percent.normalize()));
        }
        let list = resolve_price(
            item.quantity,
            (v.sale_price, v.sale_price_includes_tax),
            customer.price_list_id,
            channel_list,
            breaks.get(&v.id).map_or(&[], Vec::as_slice),
        );
        let (unit_price, price_includes_tax) = match item.unit_price {
            None if trust == Trust::OfflineBill => {
                return Err(ApiError::field(at("unit_price"), "is required for an offline bill"));
            }
            None => (list.price, list.includes_tax),
            Some(p) => (p, item.price_includes_tax.unwrap_or(list.includes_tax)),
        };
        if (unit_price, price_includes_tax) != (list.price, list.includes_tax) {
            if trust == Trust::OfflineBill {
                let tax = |included| if included { "incl. tax" } else { "excl. tax" };
                warnings.push(format!(
                    "{}: billed at {} {}, current price is {} {}",
                    v.name,
                    unit_price.normalize(),
                    tax(price_includes_tax),
                    list.price.normalize(),
                    tax(list.includes_tax)
                ));
            } else {
                s.require("orders.override_price")?;
            }
        }
        let gst_rate = match item.gst_rate {
            None => v.gst_rate,
            Some(_) if trust != Trust::OfflineBill => {
                return Err(ApiError::field(at("gst_rate"), "is only accepted for offline bills"));
            }
            Some(rate) if rate.normalize().scale() > 3 => {
                return Err(ApiError::field(at("gst_rate"), "has more than 3 decimals"));
            }
            Some(rate) => {
                if rate != v.gst_rate {
                    warnings.push(format!(
                        "{}: billed with {}% GST, current rate is {}%",
                        v.name,
                        rate.normalize(),
                        v.gst_rate.normalize()
                    ));
                }
                rate
            }
        };
        let input = LineInput {
            quantity: item.quantity,
            unit_price,
            price_includes_tax,
            discount_percent: item.discount_percent,
            gst_rate,
        };
        let amounts = gst::compute_line(&input, supply)
            .map_err(|e| ApiError::field(format!("items[{n}]"), e.to_string()))?;
        lines.push(PricedLine {
            variant_id: v.id,
            description: v.name.clone(),
            hsn_code: v.hsn_code.clone(),
            price_source: list.source,
            input,
            amounts,
        });
    }
    let totals = gst::document_totals(&lines.iter().map(|l| l.amounts).collect::<Vec<_>>());
    Ok(Priced { lines, totals, place_of_supply, warnings })
}

pub(crate) async fn quote(tx: &mut Tx, s: &Session, input: &OrderInput) -> ApiResult<Quote> {
    if !s.can("pos.sell") {
        s.require("orders.create")?;
    }
    let customer = Customer::load(tx, input.customer_id).await?;
    let warehouse = load_warehouse(tx, input.warehouse_id).await?;
    let trust = match input.channel {
        Channel::Pos if s.can("pos.sell") => Trust::Counter,
        _ => Trust::Order,
    };
    let priced = price_lines(tx, s, input.channel, &customer, &warehouse, &input.items, trust).await?;
    let ids: Vec<Uuid> = priced.lines.iter().map(|l| l.variant_id).collect();
    let date = today(tx).await?;
    let available: HashMap<Uuid, Decimal> = sqlx::query_as::<_, (Uuid, Decimal)>(
        "SELECT s.variant_id, sum(s.on_hand - s.reserved) FROM stock_balances s
         LEFT JOIN batches b ON b.organization_id = s.organization_id AND b.id = s.batch_id
         WHERE s.warehouse_id = $1 AND s.variant_id = ANY($2) AND (b.expiry_date IS NULL OR b.expiry_date >= $3)
         GROUP BY s.variant_id",
    )
    .bind(warehouse.id)
    .bind(&ids)
    .bind(date)
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .collect();
    let credit_available = customer.credit(tx).await?.available();
    Ok(Quote {
        lines: priced
            .lines
            .into_iter()
            .map(|l| QuoteLine {
                available: available.get(&l.variant_id).copied().unwrap_or_default(),
                variant_id: l.variant_id,
                name: l.description,
                quantity: l.input.quantity,
                unit_price: l.input.unit_price,
                price_includes_tax: l.input.price_includes_tax,
                price_source: l.price_source,
                discount_percent: l.input.discount_percent,
                gst_rate: l.input.gst_rate,
                discount: l.amounts.discount,
                taxable: l.amounts.taxable,
                cgst: l.amounts.cgst,
                sgst: l.amounts.sgst,
                igst: l.amounts.igst,
                line_total: l.amounts.total,
            })
            .collect(),
        totals: totals(&priced.totals),
        place_of_supply: priced.place_of_supply,
        credit_available,
    })
}
