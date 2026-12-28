use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use uuid::Uuid;

text_enum! {
    pub enum PaymentMethod { Cash = "cash", Upi = "upi", Card = "card", BankTransfer = "bank_transfer", Cheque = "cheque" }
    pub enum PaymentDirection { In = "in", Out = "out" }
}

dto! {
    pub struct AllocationInput { pub invoice_id: Uuid, pub amount: Decimal }
    pub struct PaymentInput {
        pub id: Option<Uuid>,
        /// in = customer receipt, out = supplier payment.
        pub direction: PaymentDirection,
        pub party_id: Uuid,
        pub method: PaymentMethod,
        pub amount: Decimal,
        pub reference: Option<String>,
        pub notes: Option<String>,
        pub paid_at: Option<DateTime<Utc>>,
        /// Receipts only. null = settle oldest invoices first; [] = keep on account.
        pub allocations: Option<Vec<AllocationInput>>,
    }
    pub struct Payment {
        pub id: Uuid,
        pub payment_no: String,
        pub direction: PaymentDirection,
        pub party_id: Uuid,
        pub party_name: String,
        pub method: PaymentMethod,
        pub amount: Decimal,
        pub allocated: Decimal,
        pub reference: Option<String>,
        pub notes: Option<String>,
        pub paid_at: DateTime<Utc>,
        pub created_by_name: String,
    }
    pub struct TrialBalanceRow {
        pub account_id: Uuid,
        pub code: String,
        pub name: String,
        pub kind: String,
        pub debit: Decimal,
        pub credit: Decimal,
    }
    pub struct TrialBalance {
        pub as_of: NaiveDate,
        pub rows: Vec<TrialBalanceRow>,
        pub total_debit: Decimal,
        pub total_credit: Decimal,
    }
}
