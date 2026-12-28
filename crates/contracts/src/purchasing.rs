use crate::inventory::BatchInput;
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use uuid::Uuid;

text_enum! {
    pub enum PurchaseOrderStatus {
        Ordered = "ordered", PartiallyReceived = "partially_received", Received = "received", Cancelled = "cancelled",
    }
}

dto! {
    pub struct PurchaseOrder {
        pub id: Uuid,
        pub po_no: String,
        pub supplier_id: Uuid,
        pub supplier_name: String,
        pub warehouse_id: Uuid,
        pub warehouse_name: String,
        pub status: PurchaseOrderStatus,
        pub expected_date: Option<NaiveDate>,
        pub notes: Option<String>,
        pub taxable_total: Decimal,
        pub tax_total: Decimal,
        pub grand_total: Decimal,
        pub created_at: DateTime<Utc>,
        /// Empty in list responses.
        pub items: Vec<PurchaseOrderItem>,
    }
    pub struct PurchaseOrderItem {
        pub id: Uuid, pub variant_id: Uuid, pub sku: String, pub name: String, pub track_batches: bool,
        pub quantity: Decimal, pub received_qty: Decimal, pub unit_cost: Decimal, pub gst_rate: Decimal,
    }
    pub struct PurchaseOrderInput {
        pub supplier_id: Uuid,
        pub warehouse_id: Uuid,
        pub expected_date: Option<NaiveDate>,
        pub notes: Option<String>,
        pub items: Vec<PurchaseOrderItemInput>,
    }
    pub struct PurchaseOrderItemInput {
        pub variant_id: Uuid,
        pub quantity: Decimal,
        /// GST-exclusive.
        pub unit_cost: Decimal,
    }
    /// Receives goods and books the supplier's bill in one step.
    pub struct GoodsReceiptInput {
        pub purchase_order_id: Option<Uuid>,
        pub supplier_id: Uuid,
        pub warehouse_id: Uuid,
        pub supplier_invoice_no: String,
        pub supplier_invoice_date: NaiveDate,
        pub items: Vec<GoodsReceiptItemInput>,
    }
    pub struct GoodsReceiptItemInput {
        /// Required when receiving against a purchase order.
        pub purchase_order_item_id: Option<Uuid>,
        pub variant_id: Uuid,
        /// Required for batch-tracked products, forbidden otherwise.
        pub batch: Option<BatchInput>,
        pub quantity: Decimal,
        pub unit_cost: Decimal,
    }
    pub struct GoodsReceipt {
        pub id: Uuid,
        pub receipt_no: String,
        pub purchase_order_id: Option<Uuid>,
        pub supplier_id: Uuid,
        pub supplier_name: String,
        pub warehouse_id: Uuid,
        pub supplier_invoice_no: String,
        pub supplier_invoice_date: NaiveDate,
        pub taxable_total: Decimal,
        pub cgst_total: Decimal,
        pub sgst_total: Decimal,
        pub igst_total: Decimal,
        pub grand_total: Decimal,
        pub created_at: DateTime<Utc>,
    }
}
