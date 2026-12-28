use crate::{Channel, PriceSource, finance::PaymentMethod};
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use uuid::Uuid;

text_enum! {
    pub enum OrderStatus {
        PendingApproval = "pending_approval", Approved = "approved", Invoiced = "invoiced",
        Dispatched = "dispatched", Delivered = "delivered", Cancelled = "cancelled",
    }
    /// Derived from settlement: unpaid / partial / paid, and overdue when past due and not paid.
    pub enum InvoicePaymentStatus { Unpaid = "unpaid", Partial = "partial", Paid = "paid", Overdue = "overdue" }
}

dto! {
    pub struct OrderItemInput {
        pub variant_id: Uuid,
        pub quantity: Decimal,
        /// Omit to use the resolved price. A different price needs `orders.override_price`.
        pub unit_price: Option<Decimal>,
        /// Tax treatment of `unit_price`; only read when `unit_price` is given.
        pub price_includes_tax: Option<bool>,
        /// Any discount above zero needs `orders.override_price` (POS: `pos.sell`).
        #[serde(default)]
        pub discount_percent: Decimal,
        /// Rate printed on an offline bill; only read together with `offline`.
        #[serde(default)]
        pub gst_rate: Option<Decimal>,
    }
    pub struct OrderInput {
        /// Client-generated so retries and offline records stay identical.
        pub id: Option<Uuid>,
        pub channel: Channel,
        pub customer_id: Uuid,
        /// Defaults to the organization's default warehouse.
        pub warehouse_id: Option<Uuid>,
        pub notes: Option<String>,
        /// Marketplace / ecommerce order number; unique per channel.
        pub external_ref: Option<String>,
        pub ordered_at: Option<DateTime<Utc>>,
        pub items: Vec<OrderItemInput>,
    }
    /// Shared money block of quotes, orders and invoices.
    pub struct Totals {
        pub subtotal: Decimal,
        pub discount_total: Decimal,
        pub taxable_total: Decimal,
        pub cgst_total: Decimal,
        pub sgst_total: Decimal,
        pub igst_total: Decimal,
        pub round_off: Decimal,
        pub grand_total: Decimal,
    }
    pub struct QuoteLine {
        pub variant_id: Uuid,
        pub name: String,
        pub quantity: Decimal,
        pub unit_price: Decimal,
        pub price_includes_tax: bool,
        pub price_source: PriceSource,
        pub discount_percent: Decimal,
        pub gst_rate: Decimal,
        pub discount: Decimal,
        pub taxable: Decimal,
        pub cgst: Decimal,
        pub sgst: Decimal,
        pub igst: Decimal,
        pub line_total: Decimal,
        pub available: Decimal,
    }
    /// Prices an OrderInput without saving it.
    pub struct Quote {
        pub lines: Vec<QuoteLine>,
        pub totals: Totals,
        pub place_of_supply: String,
        /// null when the customer's limit is not enforced.
        pub credit_available: Option<Decimal>,
    }
    pub struct OrderSummary {
        pub id: Uuid,
        pub order_no: String,
        pub channel: Channel,
        pub customer_id: Uuid,
        pub customer_name: String,
        pub status: OrderStatus,
        pub grand_total: Decimal,
        pub created_by_name: String,
        pub ordered_at: DateTime<Utc>,
    }
    pub struct OrderItem {
        pub id: Uuid,
        pub line_no: i32,
        pub variant_id: Uuid,
        pub sku: String,
        pub description: String,
        pub hsn_code: Option<String>,
        pub quantity: Decimal,
        pub unit_price: Decimal,
        pub price_includes_tax: bool,
        pub discount_percent: Decimal,
        pub gst_rate: Decimal,
        pub discount: Decimal,
        pub taxable: Decimal,
        pub cgst: Decimal,
        pub sgst: Decimal,
        pub igst: Decimal,
        pub line_total: Decimal,
    }
    pub struct Order {
        pub id: Uuid,
        pub order_no: String,
        pub channel: Channel,
        pub customer_id: Uuid,
        pub customer_name: String,
        pub warehouse_id: Uuid,
        pub warehouse_name: String,
        pub status: OrderStatus,
        pub place_of_supply: String,
        pub totals: Totals,
        pub notes: Option<String>,
        pub external_ref: Option<String>,
        pub cancel_reason: Option<String>,
        pub ordered_at: DateTime<Utc>,
        pub created_by_name: String,
        pub approved_at: Option<DateTime<Utc>>,
        pub invoice_id: Option<Uuid>,
        pub invoice_no: Option<String>,
        pub shipment: Option<Shipment>,
        pub items: Vec<OrderItem>,
    }
    pub struct Shipment {
        pub carrier: String,
        pub tracking_no: Option<String>,
        pub dispatched_at: DateTime<Utc>,
        pub delivered_at: Option<DateTime<Utc>>,
    }
    pub struct ApproveOrderRequest {
        /// Needs `orders.override_credit`.
        #[serde(default)]
        pub override_credit: bool,
    }
    pub struct CancelOrderRequest { pub reason: String }
    pub struct DispatchRequest { pub carrier: String, pub tracking_no: Option<String> }

    pub struct InvoiceSummary {
        pub id: Uuid,
        pub invoice_no: String,
        pub order_id: Uuid,
        pub customer_id: Uuid,
        pub customer_name: String,
        pub invoice_date: NaiveDate,
        pub due_date: NaiveDate,
        pub grand_total: Decimal,
        pub amount_settled: Decimal,
        pub amount_due: Decimal,
        pub payment_status: InvoicePaymentStatus,
    }
    /// Name/address/GSTIN as they were when the invoice was issued.
    pub struct InvoiceParty {
        pub name: String,
        pub gstin: Option<String>,
        pub state_code: String,
        pub address: Option<String>,
        pub phone: Option<String>,
        pub email: Option<String>,
        pub drug_license_no: Option<String>,
    }
    pub struct InvoiceItem {
        pub id: Uuid,
        pub line_no: i32,
        pub variant_id: Uuid,
        pub description: String,
        pub hsn_code: Option<String>,
        pub batch_no: Option<String>,
        pub expiry_date: Option<NaiveDate>,
        pub quantity: Decimal,
        pub returned_qty: Decimal,
        pub unit_price: Decimal,
        pub price_includes_tax: bool,
        pub discount_percent: Decimal,
        pub gst_rate: Decimal,
        pub discount: Decimal,
        pub taxable: Decimal,
        pub cgst: Decimal,
        pub sgst: Decimal,
        pub igst: Decimal,
        pub line_total: Decimal,
    }
    pub struct Invoice {
        pub id: Uuid,
        pub invoice_no: String,
        pub order_id: Uuid,
        pub customer_id: Uuid,
        pub invoice_date: NaiveDate,
        pub due_date: NaiveDate,
        pub place_of_supply: String,
        pub seller: InvoiceParty,
        pub buyer: InvoiceParty,
        pub totals: Totals,
        pub amount_settled: Decimal,
        pub amount_due: Decimal,
        pub payment_status: InvoicePaymentStatus,
        pub created_at: DateTime<Utc>,
        pub items: Vec<InvoiceItem>,
        pub credit_notes: Vec<CreditNote>,
    }
    pub struct ReturnItemInput {
        pub invoice_item_id: Uuid,
        pub quantity: Decimal,
        /// false for damaged or expired goods that must not go back into stock.
        pub restock: bool,
    }
    pub struct ReturnRequest { pub reason: String, pub items: Vec<ReturnItemInput> }
    pub struct CreditNote {
        pub id: Uuid,
        pub credit_note_no: String,
        pub invoice_id: Uuid,
        pub invoice_no: String,
        pub customer_id: Uuid,
        pub customer_name: String,
        pub reason: String,
        pub taxable_total: Decimal,
        pub cgst_total: Decimal,
        pub sgst_total: Decimal,
        pub igst_total: Decimal,
        pub round_off: Decimal,
        pub grand_total: Decimal,
        /// Taken off the invoice; the rest became customer advance.
        pub settled_on_invoice: Decimal,
        pub created_at: DateTime<Utc>,
    }

    pub struct PosTender { pub method: PaymentMethod, pub amount: Decimal, pub reference: Option<String> }
    /// Counter sale: order, invoice, stock issue and payment in one transaction.
    pub struct PosSaleInput {
        pub id: Uuid,
        /// Defaults to the walk-in customer.
        pub customer_id: Option<Uuid>,
        pub warehouse_id: Option<Uuid>,
        pub items: Vec<OrderItemInput>,
        /// Must add up to the grand total unless the customer has credit (change is not a tender).
        pub tenders: Vec<PosTender>,
        /// Only for a bill already printed by an offline till.
        pub offline: Option<OfflineBill>,
    }
    pub struct OfflineBill {
        pub device_id: Uuid,
        /// From the device's own series, e.g. P01/26-27/000042.
        pub invoice_no: String,
        pub billed_at: DateTime<Utc>,
        /// What the customer was charged; the server recomputes and rejects a mismatch.
        pub grand_total: Decimal,
    }
    pub struct PosSaleResult { pub order_id: Uuid, pub invoice: Invoice, pub warnings: Vec<String> }
}
