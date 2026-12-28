use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use uuid::Uuid;

text_enum! {
    pub enum CustomerType {
        Consumer = "consumer", Retailer = "retailer", Wholesaler = "wholesaler", Distributor = "distributor",
        Dealer = "dealer", Doctor = "doctor", Institution = "institution",
    }
    pub enum PartyStatus { Pending = "pending", Approved = "approved", Blocked = "blocked" }
}

dto! {
    pub struct Customer {
        pub id: Uuid,
        pub code: String,
        pub name: String,
        pub customer_type: CustomerType,
        pub contact_person: Option<String>,
        pub phone: Option<String>,
        pub email: Option<String>,
        pub gstin: Option<String>,
        pub drug_license_no: Option<String>,
        pub state_code: String,
        pub billing_address: Option<String>,
        pub shipping_address: Option<String>,
        /// null = limit not enforced, "0" = no credit.
        pub credit_limit: Option<Decimal>,
        pub credit_days: i32,
        pub price_list_id: Option<Uuid>,
        pub territory_id: Option<Uuid>,
        pub status: PartyStatus,
        pub email_opt_in: bool,
        pub sms_opt_in: bool,
        pub whatsapp_opt_in: bool,
        pub version: i32,
        /// Receivable ledger balance; negative = customer advance.
        pub outstanding: Decimal,
        pub created_at: DateTime<Utc>,
    }
    pub struct CustomerInput {
        /// Generated (C00001...) when omitted.
        pub code: Option<String>,
        pub name: String,
        pub customer_type: CustomerType,
        pub contact_person: Option<String>,
        pub phone: Option<String>,
        pub email: Option<String>,
        pub gstin: Option<String>,
        pub drug_license_no: Option<String>,
        pub state_code: String,
        pub billing_address: Option<String>,
        pub shipping_address: Option<String>,
        /// Changing credit terms, price list or status needs `orders.override_credit`; without it a new
        /// distributor/dealer starts as `pending` and other customers as `approved` with no credit.
        pub credit_limit: Option<Decimal>,
        pub credit_days: i32,
        pub price_list_id: Option<Uuid>,
        pub territory_id: Option<Uuid>,
        pub status: Option<PartyStatus>,
        pub email_opt_in: bool,
        pub sms_opt_in: bool,
        pub whatsapp_opt_in: bool,
        pub version: Option<i32>,
    }
    pub struct Supplier {
        pub id: Uuid,
        pub code: String,
        pub name: String,
        pub contact_person: Option<String>,
        pub phone: Option<String>,
        pub email: Option<String>,
        pub gstin: Option<String>,
        pub state_code: String,
        pub billing_address: Option<String>,
        pub credit_days: i32,
        pub status: PartyStatus,
        pub version: i32,
        /// Payable ledger balance (what we owe).
        pub outstanding: Decimal,
        pub created_at: DateTime<Utc>,
    }
    pub struct SupplierInput {
        pub code: Option<String>,
        pub name: String,
        pub contact_person: Option<String>,
        pub phone: Option<String>,
        pub email: Option<String>,
        pub gstin: Option<String>,
        pub state_code: String,
        pub billing_address: Option<String>,
        pub credit_days: i32,
        pub status: Option<PartyStatus>,
        pub version: Option<i32>,
    }
    pub struct LedgerLine {
        pub entry_id: Uuid,
        pub date: NaiveDate,
        pub ref_type: String,
        pub ref_id: Uuid,
        pub narration: String,
        pub debit: Decimal,
        pub credit: Decimal,
        /// Running balance: receivable for customers, payable for suppliers.
        pub balance: Decimal,
    }
    pub struct PartyLedger {
        pub party_id: Uuid,
        pub party_name: String,
        pub opening_balance: Decimal,
        pub closing_balance: Decimal,
        pub lines: Vec<LedgerLine>,
    }
}
