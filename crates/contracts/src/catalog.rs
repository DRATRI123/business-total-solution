use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use uuid::Uuid;

dto! {
    pub struct Category { pub id: Uuid, pub name: String, pub parent_id: Option<Uuid> }
    pub struct CategoryInput { pub name: String, pub parent_id: Option<Uuid> }

    pub struct Product {
        pub id: Uuid,
        pub category_id: Option<Uuid>,
        pub category_name: Option<String>,
        pub name: String,
        pub brand: Option<String>,
        pub description: Option<String>,
        pub hsn_code: Option<String>,
        pub gst_rate: Decimal,
        pub unit: String,
        pub track_batches: bool,
        pub is_active: bool,
        pub version: i32,
        pub updated_at: DateTime<Utc>,
        pub variants: Vec<Variant>,
    }
    pub struct Variant {
        pub id: Uuid,
        pub sku: String,
        pub barcode: Option<String>,
        /// Pack or size, e.g. "60 capsules". Empty for single-variant products.
        pub name: String,
        /// Maximum retail price, always GST-inclusive.
        pub mrp: Option<Decimal>,
        pub sale_price: Decimal,
        pub sale_price_includes_tax: bool,
        /// GST-exclusive. Zeroed for users without `purchases.read`.
        pub purchase_price: Decimal,
        pub reorder_level: Decimal,
        pub is_active: bool,
        /// Sum over warehouses.
        pub on_hand: Decimal,
        pub available: Decimal,
    }
    /// Used for both create (POST) and update (PUT). On update, variants with an `id` are
    /// updated, those without are added, and omitted ones are left untouched.
    pub struct ProductInput {
        pub category_id: Option<Uuid>,
        pub name: String,
        pub brand: Option<String>,
        pub description: Option<String>,
        pub hsn_code: Option<String>,
        pub gst_rate: Decimal,
        pub unit: String,
        /// Cannot change once the product has stock movements.
        pub track_batches: bool,
        pub is_active: bool,
        /// Required on update; a stale value fails with VERSION_CONFLICT.
        pub version: Option<i32>,
        pub variants: Vec<VariantInput>,
    }
    pub struct VariantInput {
        pub id: Option<Uuid>,
        pub sku: String,
        pub barcode: Option<String>,
        pub name: String,
        pub mrp: Option<Decimal>,
        pub sale_price: Decimal,
        pub sale_price_includes_tax: bool,
        pub purchase_price: Decimal,
        pub reorder_level: Decimal,
        pub is_active: bool,
    }
    /// Flat, sellable view of a variant used by order entry, POS and offline sync.
    pub struct CatalogItem {
        pub variant_id: Uuid,
        pub product_id: Uuid,
        pub sku: String,
        pub barcode: Option<String>,
        /// Product name plus variant name.
        pub name: String,
        pub brand: Option<String>,
        pub category_id: Option<Uuid>,
        pub hsn_code: Option<String>,
        pub gst_rate: Decimal,
        pub unit: String,
        pub track_batches: bool,
        pub mrp: Option<Decimal>,
        pub sale_price: Decimal,
        pub sale_price_includes_tax: bool,
        pub is_active: bool,
    }
    pub struct PriceList {
        pub id: Uuid,
        pub name: String,
        /// When set this is the default list for that sales channel.
        pub channel: Option<crate::Channel>,
        pub prices_include_tax: bool,
        pub is_active: bool,
        pub item_count: i64,
    }
    pub struct PriceListInput {
        pub name: String,
        pub channel: Option<crate::Channel>,
        pub prices_include_tax: bool,
        pub is_active: bool,
    }
    pub struct PriceListItem {
        pub id: Uuid,
        pub price_list_id: Uuid,
        pub variant_id: Uuid,
        pub sku: String,
        pub name: String,
        pub min_qty: Decimal,
        pub price: Decimal,
    }
    pub struct PriceListItemInput { pub variant_id: Uuid, pub min_qty: Decimal, pub price: Decimal }
    /// Replaces all items of a price list.
    pub struct PriceListItemsInput { pub items: Vec<PriceListItemInput> }
}
