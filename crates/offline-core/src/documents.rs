//! Records created on this device. Each is saved together with its outbox entry in one transaction.

use std::collections::BTreeMap;

use businessos_contracts::{
    Channel,
    auth::Me,
    finance::{PaymentDirection, PaymentInput},
    inventory::Warehouse,
    parties::{Customer, CustomerInput, CustomerType, PartyStatus},
    permissions::grants,
    sales::{OfflineBill, OrderInput, OrderItemInput, PosSaleInput, PosTender, Quote, QuoteLine, Totals},
    sync::{Device, MutationKind, NewCustomer, VisitInput},
};
use businessos_domain::{
    credit::CreditPosition,
    gst::{LineAmounts, LineInput, Supply, compute_line, document_totals, registration, sale_rate},
    identity::{is_email, is_gstin, is_phone, is_state_code},
    pricing::{PriceBreak, resolve_price},
};
use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params, types::FromSql};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    device,
    error::{Error, Result},
    master::{self, decimal, uuid},
    store::{Store, hex, local_date, profile},
};

const WALK_IN: &str = "WALKIN";

/// The input of a record, as sent to the server.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", content = "payload")]
pub enum Draft {
    #[serde(rename = "order.create")]
    Order(OrderInput),
    #[serde(rename = "pos_sale.create")]
    PosSale(PosSaleInput),
    #[serde(rename = "payment.create")]
    Payment(PaymentInput),
    #[serde(rename = "visit.create")]
    Visit(VisitInput),
    #[serde(rename = "customer.create")]
    Customer(NewCustomer),
}

impl Draft {
    pub fn kind(&self) -> MutationKind {
        match self {
            Self::Order(_) => MutationKind::OrderCreate,
            Self::PosSale(_) => MutationKind::PosSaleCreate,
            Self::Payment(_) => MutationKind::PaymentCreate,
            Self::Visit(_) => MutationKind::VisitCreate,
            Self::Customer(_) => MutationKind::CustomerCreate,
        }
    }
    fn id(&self) -> Option<Uuid> {
        match self {
            Self::Order(d) => d.id,
            Self::PosSale(d) => Some(d.id),
            Self::Payment(d) => d.id,
            Self::Visit(d) => d.id,
            Self::Customer(d) => Some(d.id),
        }
    }
    fn set_id(&mut self, id: Uuid) {
        match self {
            Self::Order(d) => d.id = Some(id),
            Self::PosSale(d) => d.id = id,
            Self::Payment(d) => d.id = Some(id),
            Self::Visit(d) => d.id = Some(id),
            Self::Customer(d) => d.id = id,
        }
    }
    fn payload(&self) -> Result<serde_json::Value> {
        Ok(match self {
            Self::Order(d) => serde_json::to_value(d)?,
            Self::PosSale(d) => serde_json::to_value(d)?,
            Self::Payment(d) => serde_json::to_value(d)?,
            Self::Visit(d) => serde_json::to_value(d)?,
            Self::Customer(d) => serde_json::to_value(d)?,
        })
    }
    fn from_payload(kind: MutationKind, payload: &str) -> Result<Self> {
        Ok(match kind {
            MutationKind::OrderCreate => Self::Order(serde_json::from_str(payload)?),
            MutationKind::PosSaleCreate => Self::PosSale(serde_json::from_str(payload)?),
            MutationKind::PaymentCreate => Self::Payment(serde_json::from_str(payload)?),
            MutationKind::VisitCreate => Self::Visit(serde_json::from_str(payload)?),
            MutationKind::CustomerCreate => Self::Customer(serde_json::from_str(payload)?),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentStatus {
    /// Waiting for the server.
    Pending,
    Applied,
    /// Refused by the server; retry (after editing) or discard.
    Rejected,
    Discarded,
}

impl DocumentStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Applied => "applied",
            Self::Rejected => "rejected",
            Self::Discarded => "discarded",
        }
    }
    fn parse(s: &str) -> Result<Self> {
        [Self::Pending, Self::Applied, Self::Rejected, Self::Discarded]
            .into_iter()
            .find(|v| v.as_str() == s)
            .ok_or_else(|| Error::damaged("status"))
    }
}

/// One line with what a printed bill needs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PricedLine {
    #[serde(flatten)]
    pub line: QuoteLine,
    pub sku: String,
    pub hsn_code: Option<String>,
    pub unit: String,
    pub mrp: Option<Decimal>,
}

/// Prices and tax as computed on this device when the record was made.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Priced {
    pub lines: Vec<PricedLine>,
    pub totals: Totals,
    pub place_of_supply: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalDocument {
    pub id: Uuid,
    pub mutation_id: Uuid,
    pub status: DocumentStatus,
    #[serde(flatten)]
    pub draft: Draft,
    pub customer_id: Option<Uuid>,
    pub customer_name: Option<String>,
    /// The printed number of a POS bill; for other records the number the server assigned.
    pub document_no: Option<String>,
    /// Bill or order total, or the amount of a payment.
    pub grand_total: Option<Decimal>,
    /// Total the server computed, once applied. It is the valid one.
    pub server_total: Option<Decimal>,
    /// `server_total` is not what was computed (and told to the customer) here.
    pub total_differs: bool,
    pub priced: Option<Priced>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub warnings: Vec<String>,
    pub discard_reason: Option<String>,
    pub created_at: DateTime<Utc>,
    pub settled_at: Option<DateTime<Utc>>,
    /// Records this one depends on that were rejected or discarded. While the customer is rejected,
    /// a pending record is held back.
    pub affected_by: Vec<Uuid>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DocumentFilter {
    pub kind: Option<MutationKind>,
    pub status: Option<DocumentStatus>,
    pub customer_id: Option<Uuid>,
    /// Only records whose server total differs from the local one.
    pub total_differs: bool,
    /// Default 100.
    pub limit: Option<u32>,
    pub offset: u32,
}

/// Everything derived from a draft before it is written.
struct Prepared {
    draft: Draft,
    customer: Option<(Uuid, String)>,
    related_id: Option<Uuid>,
    document_no: Option<String>,
    grand_total: Option<Decimal>,
    priced: Option<Priced>,
    credit_effect: Option<Decimal>,
    stock: BTreeMap<(Uuid, Uuid), Decimal>,
    warnings: Vec<String>,
}

impl Prepared {
    fn new(draft: Draft) -> Self {
        Self {
            draft,
            customer: None,
            related_id: None,
            document_no: None,
            grand_total: None,
            priced: None,
            credit_effect: None,
            stock: BTreeMap::new(),
            warnings: vec![],
        }
    }
}

struct Ctx<'a> {
    c: &'a Connection,
    me: Me,
    now: DateTime<Utc>,
}

impl Ctx<'_> {
    fn may(&self, permission: &str) -> bool {
        grants(&self.me.permissions, permission)
    }
    fn need(&self, permission: &str) -> Result<()> {
        if self.may(permission) { Ok(()) } else { Err(Error::PermissionDenied(permission.into())) }
    }

    /// `strict` refuses price changes the server would refuse. Returned items carry the final price.
    fn price(
        &self,
        channel: Channel,
        customer: Option<&Customer>,
        warehouse: &Warehouse,
        items: &[OrderItemInput],
        strict: bool,
    ) -> Result<(Priced, Vec<OrderItemInput>)> {
        if items.is_empty() {
            return Err(Error::invalid("items", "must have at least one line"));
        }
        // POS goods are handed over at the warehouse.
        let place_of_supply = match customer {
            Some(cu) if channel != Channel::Pos => cu.state_code.clone(),
            _ => warehouse.state_code.clone(),
        };
        let supply = Supply::from_states(&warehouse.state_code, &place_of_supply);
        let org = &self.me.organization;
        let seller_gstin = registration(
            (warehouse.gstin.as_deref(), &warehouse.state_code),
            (org.gstin.as_deref(), &org.state_code),
        );
        let customer_list = customer.and_then(|cu| cu.price_list_id);
        let channel_list: Option<Uuid> = self
            .c
            .prepare_cached("SELECT id FROM price_lists WHERE channel = ?1 AND active ORDER BY id LIMIT 1")?
            .query_row([channel.as_str()], |r| r.get::<_, String>(0))
            .optional()?
            .map(|s| uuid(&s))
            .transpose()?;
        let mut lines = Vec::with_capacity(items.len());
        let mut amounts: Vec<LineAmounts> = Vec::with_capacity(items.len());
        let mut final_items = Vec::with_capacity(items.len());
        for (i, item) in items.iter().enumerate() {
            let at = |f: &str| format!("items[{i}].{f}");
            let product = master::catalog_item(self.c, item.variant_id)?;
            if !product.is_active {
                return Err(Error::invalid(at("variant_id"), format!("{} is no longer sold", product.name)));
            }
            if item.quantity.abs() >= Decimal::from(1_000_000_000_000i64) {
                return Err(Error::invalid(at("quantity"), "is too large"));
            }
            if item.discount_percent.normalize().scale() > 3 {
                return Err(Error::invalid(at("discount_percent"), "must have at most 3 decimals"));
            }
            let breaks = price_breaks(self.c, item.variant_id)?;
            let resolved = resolve_price(
                item.quantity,
                (product.sale_price, product.sale_price_includes_tax),
                customer_list,
                channel_list,
                &breaks,
            );
            let unit_price = item.unit_price.unwrap_or(resolved.price);
            let includes_tax = match item.unit_price {
                Some(_) => item.price_includes_tax.unwrap_or(resolved.includes_tax),
                None => resolved.includes_tax,
            };
            let changed = (unit_price, includes_tax) != (resolved.price, resolved.includes_tax);
            let discounted = !item.discount_percent.is_zero() && channel != Channel::Pos;
            if strict && (changed || discounted) {
                self.need("orders.override_price")?;
            }
            // A printed bill keeps the rate it was printed with.
            let gst_rate = match item.gst_rate {
                Some(printed) if channel == Channel::Pos && !strict => printed,
                _ => sale_rate(seller_gstin, product.gst_rate),
            };
            let a = compute_line(
                &LineInput {
                    quantity: item.quantity,
                    unit_price,
                    price_includes_tax: includes_tax,
                    discount_percent: item.discount_percent,
                    gst_rate,
                },
                supply,
            )?;
            // An order is priced by the server, so it only carries a price that was really changed.
            // A POS bill is already printed and carries what was charged.
            let carry = changed || channel == Channel::Pos;
            final_items.push(OrderItemInput {
                variant_id: item.variant_id,
                quantity: item.quantity,
                unit_price: carry.then_some(unit_price),
                price_includes_tax: carry.then_some(includes_tax),
                discount_percent: item.discount_percent,
                gst_rate: (channel == Channel::Pos).then_some(gst_rate),
            });
            lines.push(PricedLine {
                line: QuoteLine {
                    variant_id: item.variant_id,
                    name: product.name,
                    quantity: item.quantity,
                    unit_price,
                    price_includes_tax: includes_tax,
                    price_source: resolved.source,
                    discount_percent: item.discount_percent,
                    gst_rate,
                    discount: a.discount,
                    taxable: a.taxable,
                    cgst: a.cgst,
                    sgst: a.sgst,
                    igst: a.igst,
                    line_total: a.total,
                    available: master::available(self.c, warehouse.id, item.variant_id)?,
                },
                sku: product.sku,
                hsn_code: product.hsn_code,
                unit: product.unit,
                mrp: product.mrp,
            });
            amounts.push(a);
        }
        let t = document_totals(&amounts);
        let totals = Totals {
            subtotal: t.subtotal,
            discount_total: t.discount_total,
            taxable_total: t.taxable_total,
            cgst_total: t.cgst_total,
            sgst_total: t.sgst_total,
            igst_total: t.igst_total,
            round_off: t.round_off,
            grand_total: t.grand_total,
        };
        Ok((Priced { lines, totals, place_of_supply }, final_items))
    }

    fn credit(&self, customer: &Customer, except: Option<Uuid>) -> Result<CreditPosition> {
        Ok(CreditPosition {
            limit: customer.credit_limit,
            outstanding: master::outstanding(self.c, customer, except)?,
            committed: master::pending_orders(self.c, customer.id)?,
        })
    }

    fn order(&self, mut o: OrderInput) -> Result<Prepared> {
        self.need("orders.create")?;
        if o.channel == Channel::Pos {
            return Err(Error::invalid("channel", "a counter sale is not an order"));
        }
        let (customer, _) = master::customer(self.c, o.customer_id)?;
        if customer.status == PartyStatus::Blocked {
            return Err(Error::CustomerNotApproved);
        }
        let warehouse = master::warehouse(self.c, o.warehouse_id)?;
        let (priced, items) = self.price(o.channel, Some(&customer), &warehouse, &o.items, true)?;
        o.items = items;
        o.warehouse_id = Some(warehouse.id);
        o.ordered_at.get_or_insert(self.now);
        Ok(Prepared {
            customer: Some((customer.id, customer.name)),
            grand_total: Some(priced.totals.grand_total),
            priced: Some(priced),
            ..Prepared::new(Draft::Order(o))
        })
    }

    /// `printed` is the bill as it left the printer, when a rejected sale is corrected.
    fn pos_sale(&self, mut s: PosSaleInput, printed: Option<OfflineBill>) -> Result<Prepared> {
        self.need("pos.sell")?;
        let device: Option<Device> = device::current(self.c)?;
        let device = match (&printed, device) {
            (Some(_), d) => d,
            (None, None) => return Err(Error::DeviceNotAssigned),
            (None, Some(d)) if !d.is_active => return Err(Error::DeviceInactive),
            (None, d) => d,
        };
        let warehouse =
            master::warehouse(self.c, s.warehouse_id.or(device.as_ref().and_then(|d| d.warehouse_id)))?;
        let customer = match s.customer_id {
            Some(id) => Some(master::customer(self.c, id)?.0),
            None => walk_in(self.c)?,
        };
        if customer.as_ref().is_some_and(|cu| cu.status != PartyStatus::Approved) {
            return Err(Error::CustomerNotApproved);
        }
        let (priced, items) =
            self.price(Channel::Pos, customer.as_ref(), &warehouse, &s.items, printed.is_none())?;
        let total = priced.totals.grand_total;
        let named = customer.as_ref().filter(|cu| s.customer_id.is_some() && cu.code != WALK_IN);
        let due = check_tenders(&s.tenders, total)?;
        if due > Decimal::ZERO {
            let Some(cu) = named else {
                return Err(Error::CreditExceeded { due, available: Decimal::ZERO });
            };
            let credit = self.credit(cu, Some(s.id))?;
            if !credit.allows(due) {
                return Err(Error::CreditExceeded { due, available: credit.available().unwrap_or_default() });
            }
        }

        let mut stock: BTreeMap<(Uuid, Uuid), Decimal> = BTreeMap::new();
        for item in &items {
            *stock.entry((warehouse.id, item.variant_id)).or_default() += item.quantity;
        }
        let mut warnings = vec![];
        for ((wh, variant), quantity) in &stock {
            let left = master::available(self.c, *wh, *variant)?;
            if printed.is_none() && left < *quantity {
                let name = priced.lines.iter().find(|l| l.line.variant_id == *variant);
                warnings.push(format!(
                    "{}: only {} in stock",
                    name.map_or("", |l| l.line.name.as_str()),
                    left.normalize()
                ));
            }
        }

        let bill = match printed {
            Some(bill) if bill.grand_total != total => {
                return Err(Error::invalid(
                    "grand_total",
                    format!("is {total} but the printed bill says {}", bill.grand_total),
                ));
            }
            Some(bill) => bill,
            None => {
                let device = device.ok_or(Error::DeviceNotAssigned)?;
                let previous: Option<String> = self.c.query_row(
                    "SELECT max(created_at) FROM documents WHERE kind = 'pos_sale.create'",
                    [],
                    |r| r.get(0),
                )?;
                if previous.is_some_and(|p| p > timestamp(self.now)) {
                    warnings.push("the clock of this device is behind the previous bill".into());
                }
                OfflineBill {
                    invoice_no: device::next_bill_no(self.c, &device, local_date(&self.me, self.now)?)?,
                    device_id: device.id,
                    billed_at: self.now,
                    grand_total: total,
                }
            }
        };
        s.items = items;
        s.warehouse_id = Some(warehouse.id);
        let document_no = Some(bill.invoice_no.clone());
        s.offline = Some(bill);
        Ok(Prepared {
            customer: s.customer_id.and(customer).map(|cu| (cu.id, cu.name)),
            document_no,
            grand_total: Some(total),
            priced: Some(priced),
            credit_effect: (due > Decimal::ZERO).then_some(due),
            stock,
            warnings,
            ..Prepared::new(Draft::PosSale(s))
        })
    }

    fn payment(&self, mut p: PaymentInput) -> Result<Prepared> {
        self.need("payments.create")?;
        if p.direction != PaymentDirection::In {
            return Err(Error::invalid("direction", "only customer receipts can be recorded offline"));
        }
        check_amount("amount", p.amount)?;
        if let Some(allocations) = &p.allocations {
            let mut left = p.amount;
            for a in allocations {
                check_amount("allocations", a.amount)?;
                left -= a.amount;
            }
            if left < Decimal::ZERO {
                return Err(Error::invalid("allocations", "exceed the amount"));
            }
        }
        let (customer, _) = master::customer(self.c, p.party_id)?;
        p.paid_at.get_or_insert(self.now);
        Ok(Prepared {
            customer: Some((customer.id, customer.name)),
            grand_total: Some(p.amount),
            credit_effect: Some(-p.amount),
            ..Prepared::new(Draft::Payment(p))
        })
    }

    fn visit(&self, v: VisitInput) -> Result<Prepared> {
        self.need("visits.create")?;
        if v.purpose.trim().is_empty() {
            return Err(Error::invalid("purpose", "is required"));
        }
        let within = |v: Option<Decimal>, max: i64| v.is_none_or(|v| v.abs() <= Decimal::from(max));
        if v.latitude.is_some() != v.longitude.is_some()
            || !within(v.latitude, 90)
            || !within(v.longitude, 180)
        {
            return Err(Error::invalid("latitude", "and longitude are not a position"));
        }
        let (customer, _) = master::customer(self.c, v.customer_id)?;
        Ok(Prepared {
            customer: Some((customer.id, customer.name)),
            related_id: v.order_id,
            ..Prepared::new(Draft::Visit(v))
        })
    }

    fn customer(&self, mut n: NewCustomer) -> Result<Prepared> {
        self.need("customers.write")?;
        let clean = |v: Option<String>| v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        let cu = &mut n.customer;
        cu.gstin = clean(cu.gstin.take()).map(|g| g.to_uppercase());
        cu.email = clean(cu.email.take());
        cu.phone = clean(cu.phone.take());
        let cu = &n.customer;
        if cu.name.trim().is_empty() {
            return Err(Error::invalid("name", "is required"));
        }
        if !is_state_code(&cu.state_code) {
            return Err(Error::invalid("state_code", "must be a two-digit GST state code"));
        }
        if let Some(g) = &cu.gstin {
            if !is_gstin(g) {
                return Err(Error::invalid("gstin", "is not a valid GSTIN"));
            }
            if !g.starts_with(&cu.state_code) {
                return Err(Error::invalid("gstin", "does not match the state code"));
            }
        }
        if cu.email.as_deref().is_some_and(|v| !is_email(v)) {
            return Err(Error::invalid("email", "is not a valid email address"));
        }
        if cu.phone.as_deref().is_some_and(|v| !is_phone(v)) {
            return Err(Error::invalid("phone", "is not a valid phone number"));
        }
        let terms = cu.credit_limit.is_some()
            || cu.credit_days != 0
            || cu.price_list_id.is_some()
            || cu.status.is_some();
        if terms {
            self.need("orders.override_credit")?;
        }
        if cu.credit_limit.is_some_and(|l| l < Decimal::ZERO || l.normalize().scale() > 2) {
            return Err(Error::invalid(
                "credit_limit",
                "must be a non-negative amount with at most 2 decimals",
            ));
        }
        Ok(Prepared::new(Draft::Customer(n)))
    }

    fn prepare(&self, draft: Draft) -> Result<Prepared> {
        match draft {
            Draft::Order(d) => self.order(d),
            Draft::PosSale(d) => self.pos_sale(d, None),
            Draft::Payment(d) => self.payment(d),
            Draft::Visit(d) => self.visit(d),
            Draft::Customer(d) => self.customer(d),
        }
    }

    /// The customer as the server will probably create it, usable in documents at once.
    fn save_new_customer(&self, id: Uuid, cu: &CustomerInput) -> Result<()> {
        let trusted = self.may("orders.override_credit");
        let default = match cu.customer_type {
            CustomerType::Distributor | CustomerType::Dealer => PartyStatus::Pending,
            _ => PartyStatus::Approved,
        };
        let cu = cu.clone();
        let customer = Customer {
            id,
            code: cu.code.unwrap_or_default(),
            name: cu.name,
            customer_type: cu.customer_type,
            contact_person: cu.contact_person,
            phone: cu.phone,
            email: cu.email,
            gstin: cu.gstin,
            drug_license_no: cu.drug_license_no,
            state_code: cu.state_code,
            billing_address: cu.billing_address,
            shipping_address: cu.shipping_address,
            credit_limit: if trusted { cu.credit_limit } else { Some(Decimal::ZERO) },
            credit_days: cu.credit_days,
            price_list_id: cu.price_list_id,
            territory_id: cu.territory_id,
            status: cu.status.unwrap_or(default),
            email_opt_in: cu.email_opt_in,
            sms_opt_in: cu.sms_opt_in,
            whatsapp_opt_in: cu.whatsapp_opt_in,
            version: 0,
            outstanding: Decimal::ZERO,
            created_at: self.now,
        };
        master::save_customer(self.c, &customer, true, 0)
    }
}

fn price_breaks(c: &Connection, variant: Uuid) -> Result<Vec<PriceBreak>> {
    let mut st = c.prepare_cached(
        "SELECT i.price_list_id, i.min_qty, i.price, l.data ->> 'prices_include_tax'
         FROM price_list_items i JOIN price_lists l ON l.id = i.price_list_id AND l.active WHERE i.variant_id = ?1",
    )?;
    let rows = st.query_map([variant.to_string()], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get(3)?))
    })?;
    rows.map(|r| {
        let (list, min_qty, price, includes_tax) = r?;
        Ok(PriceBreak {
            price_list_id: uuid(&list)?,
            min_qty: decimal(&min_qty)?,
            price: decimal(&price)?,
            includes_tax,
        })
    })
    .collect()
}

fn walk_in(c: &Connection) -> Result<Option<Customer>> {
    let data: Option<String> = c
        .prepare_cached(
            "SELECT c.data FROM customers_fts f JOIN customers c ON c.rid = f.rowid
             WHERE customers_fts MATCH 'terms:WALKIN' AND c.data ->> 'code' = ?1 AND NOT c.is_local LIMIT 1",
        )?
        .query_row([WALK_IN], |r| r.get(0))
        .optional()?;
    Ok(data.map(|d| serde_json::from_str(&d)).transpose()?)
}

fn check_amount(field: &str, v: Decimal) -> Result<()> {
    if v <= Decimal::ZERO || v.normalize().scale() > 2 || v >= Decimal::from(10_000_000_000_000i64) {
        return Err(Error::invalid(field, "must be a positive amount with at most 2 decimals"));
    }
    Ok(())
}

/// What the tenders leave open. More than the total is invalid: change is not a tender.
fn check_tenders(tenders: &[PosTender], total: Decimal) -> Result<Decimal> {
    let mut due = total;
    for t in tenders {
        check_amount("tenders", t.amount)?;
        due -= t.amount;
    }
    if due < Decimal::ZERO {
        return Err(Error::invalid("tenders", format!("exceed the total of {total}")));
    }
    Ok(due)
}

/// Fixed width, so that text order is time order.
pub(crate) fn timestamp(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
}

fn fingerprint(draft: &Draft) -> Result<String> {
    Ok(hex(&Sha256::digest(serde_json::to_vec(draft)?)))
}

/// Writes the document (new or corrected) and a fresh outbox entry for it.
fn save(tx: &Transaction, ctx: &Ctx, id: Uuid, fingerprint: Option<&str>, p: &Prepared) -> Result<()> {
    let (doc, mutation) = (id.to_string(), Uuid::now_v7().to_string());
    let (kind, payload) = (p.draft.kind().as_str(), p.draft.payload()?.to_string());
    let now = timestamp(ctx.now);
    if let Some(f) = fingerprint {
        tx.execute(
            "INSERT INTO documents (id, kind, mutation_id, status, fingerprint, payload, created_at)
             VALUES (?1,?2,?3,'pending',?4,'',?5)",
            params![doc, kind, mutation, f, now],
        )?;
    }
    tx.execute(
        "UPDATE documents SET mutation_id = ?2, status = 'pending', customer_id = ?3, customer_name = ?4,
           related_id = ?5, document_no = ?6, grand_total = ?7, payload = ?8, priced = ?9, credit_effect = ?10,
           warnings = ?11, error_code = NULL, error_message = NULL, settled_at = NULL, balance_seen = 0
           WHERE id = ?1",
        params![
            doc,
            mutation,
            p.customer.as_ref().map(|c| c.0.to_string()),
            p.customer.as_ref().map(|c| &c.1),
            p.related_id.map(|i| i.to_string()),
            p.document_no,
            p.grand_total.map(|t| t.to_string()),
            payload,
            p.priced.as_ref().map(serde_json::to_string).transpose()?,
            p.credit_effect.map(|t| t.to_string()),
            serde_json::to_string(&p.warnings)?,
        ],
    )?;
    tx.execute("DELETE FROM stock_effects WHERE document_id = ?1", [&doc])?;
    for ((wh, variant), quantity) in &p.stock {
        tx.execute(
            "INSERT INTO stock_effects VALUES (?1,?2,?3,?4)",
            params![doc, wh.to_string(), variant.to_string(), quantity.to_string()],
        )?;
    }
    if let Draft::Customer(n) = &p.draft {
        ctx.save_new_customer(id, &n.customer)?;
    }
    enqueue(tx, &mutation, &doc, kind, &payload, &now)
}

fn enqueue(tx: &Transaction, mutation: &str, doc: &str, kind: &str, payload: &str, now: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO outbox (mutation_id, document_id, kind, payload, created_at, status) VALUES (?1,?2,?3,?4,?5,'pending')",
        [mutation, doc, kind, payload, now],
    )?;
    Ok(())
}

const COLUMNS: &str = "d.id, d.mutation_id, d.status, d.kind, d.payload, d.customer_id, d.customer_name,
    d.document_no, d.grand_total, d.priced, d.error_code, d.error_message, d.warnings, d.discard_reason,
    d.created_at, d.settled_at, (SELECT group_concat(b.id) FROM documents b
      WHERE b.id IN (d.customer_id, d.related_id) AND b.status IN ('rejected','discarded')), d.server_total, d.total_differs";

fn load(r: &Row) -> Result<LocalDocument> {
    fn get<T: FromSql>(r: &Row, i: usize) -> Result<T> {
        Ok(r.get(i)?)
    }
    let time = |s: &str| {
        DateTime::parse_from_rfc3339(s).map(|t| t.to_utc()).map_err(|_| Error::damaged("timestamp"))
    };
    let kind: MutationKind = get::<String>(r, 3)?.parse().map_err(|_| Error::damaged("kind"))?;
    let opt = |i| get::<Option<String>>(r, i);
    Ok(LocalDocument {
        id: uuid(&get::<String>(r, 0)?)?,
        mutation_id: uuid(&get::<String>(r, 1)?)?,
        status: DocumentStatus::parse(&get::<String>(r, 2)?)?,
        draft: Draft::from_payload(kind, &get::<String>(r, 4)?)?,
        customer_id: opt(5)?.map(|s| uuid(&s)).transpose()?,
        customer_name: opt(6)?,
        document_no: opt(7)?,
        grand_total: opt(8)?.map(|s| decimal(&s)).transpose()?,
        server_total: opt(17)?.map(|s| decimal(&s)).transpose()?,
        total_differs: get(r, 18)?,
        priced: opt(9)?.map(|s| serde_json::from_str(&s)).transpose()?,
        error_code: opt(10)?,
        error_message: opt(11)?,
        warnings: serde_json::from_str(&get::<String>(r, 12)?)?,
        discard_reason: opt(13)?,
        created_at: time(&get::<String>(r, 14)?)?,
        settled_at: opt(15)?.map(|s| time(&s)).transpose()?,
        affected_by: opt(16)?.map_or(Ok(vec![]), |s| s.split(',').map(uuid).collect())?,
    })
}

fn document(c: &Connection, id: &str) -> Result<LocalDocument> {
    let mut st = c.prepare_cached(&format!("SELECT {COLUMNS} FROM documents d WHERE d.id = ?1"))?;
    let mut rows = st.query([id])?;
    match rows.next()? {
        Some(r) => load(r),
        None => Err(Error::not_found("record", Uuid::parse_str(id).ok())),
    }
}

impl Store {
    fn create(&self, mut draft: Draft) -> Result<LocalDocument> {
        let fingerprint = fingerprint(&draft)?;
        let id = draft.id().unwrap_or_else(Uuid::now_v7);
        draft.set_id(id);
        let doc = self.write(|tx| {
            let existing: Option<String> = tx
                .query_row("SELECT fingerprint FROM documents WHERE id = ?1", [id.to_string()], |r| r.get(0))
                .optional()?;
            match existing {
                Some(f) if f == fingerprint => return document(tx, &id.to_string()),
                Some(_) => return Err(Error::DuplicateId),
                None => {}
            }
            let ctx = Ctx { c: tx, me: profile(tx)?, now: self.now() };
            if matches!(draft, Draft::Customer(_)) && master::customer(tx, id).is_ok() {
                return Err(Error::DuplicateId);
            }
            let prepared = ctx.prepare(draft)?;
            save(tx, &ctx, id, Some(&fingerprint), &prepared)?;
            document(tx, &id.to_string())
        })?;
        self.notify_queued();
        Ok(doc)
    }

    /// Prices an order without saving it. `credit_available` and stock are estimates.
    pub fn quote(&self, order: &OrderInput) -> Result<Quote> {
        self.read(|c| {
            let ctx = Ctx { c, me: profile(c)?, now: self.now() };
            let (customer, _) = master::customer(c, order.customer_id)?;
            let warehouse = master::warehouse(c, order.warehouse_id)?;
            let (p, _) = ctx.price(order.channel, Some(&customer), &warehouse, &order.items, false)?;
            Ok(Quote {
                lines: p.lines.into_iter().map(|l| l.line).collect(),
                totals: p.totals,
                place_of_supply: p.place_of_supply,
                credit_available: ctx.credit(&customer, None)?.available(),
            })
        })
    }

    /// Prices a counter sale. Without a customer it is a walk-in sale; without a warehouse, the till's.
    pub fn quote_pos(
        &self,
        customer_id: Option<Uuid>,
        warehouse_id: Option<Uuid>,
        items: &[OrderItemInput],
    ) -> Result<Priced> {
        self.read(|c| {
            let ctx = Ctx { c, me: profile(c)?, now: self.now() };
            let customer = match customer_id {
                Some(id) => Some(master::customer(c, id)?.0),
                None => walk_in(c)?,
            };
            let till = device::current(c)?.and_then(|d| d.warehouse_id);
            let warehouse = master::warehouse(c, warehouse_id.or(till))?;
            Ok(ctx.price(Channel::Pos, customer.as_ref(), &warehouse, items, false)?.0)
        })
    }

    /// Repeating any `create_*` call with the same id and input returns the first result.
    pub fn create_order(&self, order: OrderInput) -> Result<LocalDocument> {
        self.create(Draft::Order(order))
    }

    /// Records a finished counter sale and assigns the bill number to print. `sale.offline` must be None.
    pub fn create_pos_sale(&self, sale: PosSaleInput) -> Result<LocalDocument> {
        if sale.offline.is_some() {
            return Err(Error::invalid("offline", "is filled in by the till"));
        }
        self.create(Draft::PosSale(sale))
    }

    pub fn create_payment(&self, payment: PaymentInput) -> Result<LocalDocument> {
        self.create(Draft::Payment(payment))
    }

    pub fn create_visit(&self, visit: VisitInput) -> Result<LocalDocument> {
        self.create(Draft::Visit(visit))
    }

    /// The customer can be used in other records at once.
    pub fn create_customer(&self, customer: NewCustomer) -> Result<LocalDocument> {
        self.create(Draft::Customer(customer))
    }

    pub fn document(&self, id: Uuid) -> Result<LocalDocument> {
        self.read(|c| document(c, &id.to_string()))
    }

    /// Newest first.
    pub fn documents(&self, filter: &DocumentFilter) -> Result<Vec<LocalDocument>> {
        self.read(|c| {
            let mut st = c.prepare_cached(&format!(
                "SELECT {COLUMNS} FROM documents d WHERE (?1 IS NULL OR d.kind = ?1) AND (?2 IS NULL OR d.status = ?2)
                   AND (?3 IS NULL OR d.customer_id = ?3) AND (NOT ?6 OR d.total_differs) ORDER BY d.created_at DESC, d.id DESC LIMIT ?4 OFFSET ?5"
            ))?;
            let mut rows = st.query(params![
                filter.kind.map(|k| k.as_str()),
                filter.status.map(|s| s.as_str()),
                filter.customer_id.map(|i| i.to_string()),
                filter.limit.unwrap_or(100),
                filter.offset,
                filter.total_differs
            ])?;
            let mut out = vec![];
            while let Some(r) = rows.next()? {
                out.push(load(r)?);
            }
            Ok(out)
        })
    }

    /// Sends a rejected record again as a new mutation, optionally corrected. The record keeps its id,
    /// and a POS bill its number, date and total, because it is already in the customer's hands.
    pub fn retry(&self, id: Uuid, edited: Option<Draft>) -> Result<LocalDocument> {
        let doc_id = id.to_string();
        let doc = self.write(|tx| {
            let old = document(tx, &doc_id)?;
            if old.status != DocumentStatus::Rejected {
                return Err(Error::InvalidState("only rejected records can be sent again".into()));
            }
            tx.execute(
                "UPDATE outbox SET status = 'superseded' WHERE mutation_id = ?1",
                [old.mutation_id.to_string()],
            )?;
            let ctx = Ctx { c: tx, me: profile(tx)?, now: self.now() };
            match edited {
                None => {
                    let mutation = Uuid::now_v7().to_string();
                    let payload = old.draft.payload()?.to_string();
                    let now = timestamp(ctx.now);
                    enqueue(tx, &mutation, &doc_id, old.draft.kind().as_str(), &payload, &now)?;
                    tx.execute(
                        "UPDATE documents SET mutation_id = ?2, status = 'pending', error_code = NULL,
                           error_message = NULL, settled_at = NULL, balance_seen = 0 WHERE id = ?1",
                        [&doc_id, &mutation],
                    )?;
                }
                Some(mut draft) => {
                    if draft.kind() != old.draft.kind() {
                        return Err(Error::invalid("kind", "cannot change"));
                    }
                    draft.set_id(id);
                    let prepared = match (draft, old.draft) {
                        (Draft::PosSale(new), Draft::PosSale(old)) => ctx.pos_sale(new, old.offline)?,
                        (draft, _) => ctx.prepare(draft)?,
                    };
                    save(tx, &ctx, id, None, &prepared)?;
                }
            }
            document(tx, &doc_id)
        })?;
        self.notify_queued();
        Ok(doc)
    }

    /// Gives up on a rejected record. It stays in the history with the reason; the number of a
    /// discarded POS bill is never used again. A discarded new customer is removed.
    pub fn discard(&self, id: Uuid, reason: &str) -> Result<LocalDocument> {
        if reason.trim().is_empty() {
            return Err(Error::invalid("reason", "is required"));
        }
        let doc_id = id.to_string();
        self.write(|tx| {
            if document(tx, &doc_id)?.status != DocumentStatus::Rejected {
                return Err(Error::InvalidState(
                    "only rejected records can be discarded; a pending one may already have reached the server".into(),
                ));
            }
            tx.execute(
                "UPDATE documents SET status = 'discarded', discard_reason = ?2, credit_effect = NULL WHERE id = ?1",
                [&doc_id, reason.trim()],
            )?;
            tx.execute(
                "UPDATE outbox SET status = 'discarded' WHERE document_id = ?1 AND status = 'rejected'",
                [&doc_id],
            )?;
            tx.execute("DELETE FROM stock_effects WHERE document_id = ?1", [&doc_id])?;
            tx.execute("DELETE FROM customers WHERE id = ?1 AND is_local", [&doc_id])?;
            document(tx, &doc_id)
        })
    }

    /// Deletes accepted and discarded records older than `before`, once the server's stock and balances
    /// include them. Returns how many.
    pub fn prune_history(&self, before: DateTime<Utc>) -> Result<usize> {
        self.write(|tx| {
            Ok(tx.execute(
                "DELETE FROM documents WHERE status IN ('applied','discarded') AND settled_at < ?1 AND credit_effect IS NULL
                   AND NOT EXISTS (SELECT 1 FROM stock_effects e WHERE e.document_id = documents.id)
                   AND NOT EXISTS (SELECT 1 FROM documents o WHERE o.status IN ('pending','rejected')
                     AND documents.id IN (o.customer_id, o.related_id))",
                [timestamp(before)],
            )?)
        })
    }
}
