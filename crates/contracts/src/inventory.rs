use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use uuid::Uuid;

text_enum! {
    pub enum MovementKind {
        Opening = "opening", Purchase = "purchase", Sale = "sale", SaleReturn = "sale_return",
        PurchaseReturn = "purchase_return", TransferOut = "transfer_out", TransferIn = "transfer_in",
        Adjustment = "adjustment",
    }
}

dto! {
    pub struct Warehouse {
        pub id: Uuid, pub code: String, pub name: String, pub state_code: String,
        /// GST registration for this state; required to sell from a state other than the organization's.
        pub gstin: Option<String>,
        pub address: Option<String>, pub is_default: bool, pub is_active: bool,
    }
    pub struct WarehouseInput {
        pub code: String, pub name: String, pub state_code: String,
        /// GST registration for this state; required to sell from a state other than the organization's.
        pub gstin: Option<String>,
        pub address: Option<String>, pub is_default: bool, pub is_active: bool,
    }
    pub struct StockRow {
        pub warehouse_id: Uuid,
        pub warehouse_name: String,
        pub variant_id: Uuid,
        pub sku: String,
        pub name: String,
        pub batch_id: Option<Uuid>,
        pub batch_no: Option<String>,
        pub expiry_date: Option<NaiveDate>,
        pub on_hand: Decimal,
        pub reserved: Decimal,
        pub available: Decimal,
        pub reorder_level: Decimal,
        /// on_hand x average cost; zero for users without `purchases.read`.
        pub stock_value: Decimal,
    }
    pub struct StockMovement {
        pub id: Uuid,
        pub warehouse_id: Uuid,
        pub warehouse_name: String,
        pub variant_id: Uuid,
        pub sku: String,
        pub name: String,
        pub batch_no: Option<String>,
        pub quantity: Decimal,
        pub kind: MovementKind,
        pub ref_type: String,
        pub ref_id: Uuid,
        pub reason: Option<String>,
        pub created_by_name: Option<String>,
        pub created_at: DateTime<Utc>,
    }
    pub struct BatchInput {
        pub batch_no: String,
        pub mfg_date: Option<NaiveDate>,
        pub expiry_date: Option<NaiveDate>,
        pub mrp: Option<Decimal>,
    }
    pub struct AdjustmentLine {
        pub variant_id: Uuid,
        /// Existing batch, for a batch-tracked product.
        pub batch_id: Option<Uuid>,
        /// New or existing batch by number, for opening stock or a found batch.
        pub batch: Option<BatchInput>,
        /// Signed change.
        pub quantity: Decimal,
        /// Cost for positive quantities; defaults to the variant's purchase price.
        pub unit_cost: Option<Decimal>,
    }
    pub struct AdjustmentRequest {
        pub warehouse_id: Uuid,
        /// true records opening stock (equity) instead of a gain/loss.
        pub opening: bool,
        pub reason: String,
        pub lines: Vec<AdjustmentLine>,
    }
    pub struct TransferLine { pub variant_id: Uuid, pub batch_id: Option<Uuid>, pub quantity: Decimal }
    pub struct TransferRequest {
        pub from_warehouse_id: Uuid,
        pub to_warehouse_id: Uuid,
        pub notes: Option<String>,
        pub lines: Vec<TransferLine>,
    }
}
