use chrono::NaiveDate;
use rust_decimal::Decimal;
use uuid::Uuid;

dto! {
    pub struct DashboardSummary {
        pub from: NaiveDate,
        pub to: NaiveDate,
        /// Invoiced net of credit notes, GST-exclusive.
        pub net_sales: Decimal,
        pub previous_net_sales: Decimal,
        pub invoice_count: i64,
        pub orders_pending_approval: i64,
        pub receivables: Decimal,
        pub overdue_receivables: Decimal,
        pub payables: Decimal,
        pub collections: Decimal,
        pub low_stock_count: i64,
        /// Batches with stock that expire within 90 days.
        pub expiring_batch_count: i64,
        pub sales_by_day: Vec<SalesPoint>,
        pub sales_by_channel: Vec<SalesByChannel>,
        pub top_products: Vec<SalesByProduct>,
    }
    pub struct SalesPoint { pub date: NaiveDate, pub net_sales: Decimal, pub invoice_count: i64 }
    pub struct SalesByChannel { pub channel: crate::Channel, pub net_sales: Decimal, pub invoice_count: i64 }
    pub struct SalesByProduct {
        pub variant_id: Uuid, pub sku: String, pub name: String,
        pub quantity: Decimal, pub net_sales: Decimal,
        /// Zero for users without `purchases.read`.
        pub gross_profit: Decimal,
    }
    pub struct GstSummaryRow {
        pub hsn_code: Option<String>,
        pub gst_rate: Decimal,
        pub quantity: Decimal,
        pub taxable: Decimal,
        pub cgst: Decimal,
        pub sgst: Decimal,
        pub igst: Decimal,
    }
    pub struct GstSummary {
        pub from: NaiveDate,
        pub to: NaiveDate,
        /// Output tax by HSN and rate, net of credit notes.
        pub outward: Vec<GstSummaryRow>,
        pub output_tax: Decimal,
        pub input_tax: Decimal,
        pub net_payable: Decimal,
    }
    pub struct ReceivableAgingRow {
        pub customer_id: Uuid, pub customer_name: String,
        pub current: Decimal, pub days_1_30: Decimal, pub days_31_60: Decimal,
        pub days_61_90: Decimal, pub days_over_90: Decimal, pub total: Decimal,
    }
}
