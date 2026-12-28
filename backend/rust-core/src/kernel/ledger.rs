//! Double-entry postings.
use anyhow::anyhow;
use chrono::NaiveDate;
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::{
    auth::Session,
    db::Tx,
    error::{ApiError, ApiResult},
};

macro_rules! accounts {
    ($($v:ident = $code:literal, $name:literal, $kind:literal;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Account { $($v),* }
        impl Account {
            pub const ALL: &'static [Account] = &[$(Account::$v),*];
            pub fn code(self) -> &'static str { match self { $(Account::$v => $code),* } }
            pub fn name(self) -> &'static str { match self { $(Account::$v => $name),* } }
            pub fn kind(self) -> &'static str { match self { $(Account::$v => $kind),* } }
        }
    };
}
accounts! {
    Cash = "1000", "Cash in hand", "asset";
    Bank = "1010", "Bank", "asset";
    Receivable = "1100", "Accounts receivable", "asset";
    Inventory = "1200", "Inventory", "asset";
    InputCgst = "1300", "Input CGST", "asset";
    InputSgst = "1301", "Input SGST", "asset";
    InputIgst = "1302", "Input IGST", "asset";
    Payable = "2000", "Accounts payable", "liability";
    OutputCgst = "2100", "Output CGST", "liability";
    OutputSgst = "2101", "Output SGST", "liability";
    OutputIgst = "2102", "Output IGST", "liability";
    OpeningEquity = "3000", "Opening balance equity", "equity";
    Sales = "4000", "Sales", "income";
    SalesReturns = "4100", "Sales returns", "income";
    RoundOff = "4900", "Round off", "income";
    CostOfGoods = "5000", "Cost of goods sold", "expense";
    StockAdjustment = "5100", "Inventory gain/loss", "expense";
}

pub struct Posting {
    account: Account,
    party: Option<Uuid>,
    /// Positive = debit, negative = credit.
    amount: Decimal,
}

pub fn debit(account: Account, amount: Decimal) -> Posting {
    Posting { account, party: None, amount }
}
pub fn credit(account: Account, amount: Decimal) -> Posting {
    Posting { account, party: None, amount: -amount }
}
impl Posting {
    /// Required on Receivable and Payable lines.
    pub fn party(mut self, id: Uuid) -> Self {
        self.party = Some(id);
        self
    }
}

pub struct Entry<'a> {
    pub date: NaiveDate,
    /// Source document; unique, so a document can never be posted twice.
    pub ref_type: &'a str,
    pub ref_id: Uuid,
    pub narration: String,
    pub lines: Vec<Posting>,
}

fn books(org: Uuid) -> String {
    format!("{org}:books")
}

/// Nothing can be posted on or before `until` once this commits; waits for postings in progress. Returns the date
/// it replaces.
pub async fn close_books(tx: &mut Tx, org: Uuid, until: Option<NaiveDate>) -> ApiResult<Option<NaiveDate>> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(books(org))
        .execute(&mut **tx)
        .await?;
    let before =
        sqlx::query_scalar("SELECT books_closed_until FROM organizations WHERE id = app_current_org()")
            .fetch_one(&mut **tx)
            .await?;
    sqlx::query("UPDATE organizations SET books_closed_until = $1 WHERE id = app_current_org()")
        .bind(until)
        .execute(&mut **tx)
        .await?;
    Ok(before)
}

async fn require_open(tx: &mut Tx, org: Uuid, date: NaiveDate) -> ApiResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock_shared(hashtextextended($1, 0))")
        .bind(books(org))
        .execute(&mut **tx)
        .await?;
    let closed: Option<NaiveDate> =
        sqlx::query_scalar("SELECT books_closed_until FROM organizations WHERE id = app_current_org()")
            .fetch_one(&mut **tx)
            .await?;
    match closed.filter(|c| date <= *c) {
        Some(c) => Err(ApiError::conflict(
            "PERIOD_CLOSED",
            format!("the books are closed up to {c}; {date} cannot be changed"),
        )),
        None => Ok(()),
    }
}

/// Zero lines are dropped. An unbalanced entry is a bug and fails the transaction.
pub async fn post(tx: &mut Tx, s: &Session, e: Entry<'_>) -> ApiResult<()> {
    let sum: Decimal = e.lines.iter().map(|l| l.amount).sum();
    if !sum.is_zero() {
        return Err(anyhow!("unbalanced journal entry for {} {}: {sum}", e.ref_type, e.ref_id).into());
    }
    // Also when there is nothing to post: a free bill is still a document of its day.
    require_open(tx, s.org_id, e.date).await?;
    let id = Uuid::now_v7();
    let lines: Vec<_> = e.lines.iter().filter(|l| !l.amount.is_zero()).collect();
    if lines.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO journal_entries (id, organization_id, entry_date, ref_type, ref_id, narration, created_by) VALUES ($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(id)
    .bind(s.org_id)
    .bind(e.date)
    .bind(e.ref_type)
    .bind(e.ref_id)
    .bind(&e.narration)
    .bind(s.user_id)
    .execute(&mut **tx)
    .await?;
    for l in lines {
        if matches!(l.account, Account::Receivable | Account::Payable) && l.party.is_none() {
            return Err(anyhow!("{:?} posting without a party", l.account).into());
        }
        let n = sqlx::query(
            "INSERT INTO journal_lines (id, organization_id, entry_id, account_id, party_id, debit, credit)
             SELECT $1, $2, $3, id, $4, $5, $6 FROM accounts WHERE organization_id = $2 AND code = $7",
        )
        .bind(Uuid::now_v7())
        .bind(s.org_id)
        .bind(id)
        .bind(l.party)
        .bind(l.amount.max(Decimal::ZERO))
        .bind((-l.amount).max(Decimal::ZERO))
        .bind(l.account.code())
        .execute(&mut **tx)
        .await?;
        if n.rows_affected() != 1 {
            return Err(anyhow!("account {} is missing", l.account.code()).into());
        }
    }
    Ok(())
}

/// Debit minus credit of one party on one account.
pub async fn party_balance(tx: &mut Tx, party: Uuid, account: Account) -> ApiResult<Decimal> {
    Ok(sqlx::query_scalar(
        "SELECT coalesce(sum(l.debit - l.credit), 0) FROM journal_lines l
         JOIN accounts a ON a.organization_id = l.organization_id AND a.id = l.account_id
         WHERE l.organization_id = app_current_org() AND l.party_id = $1 AND a.code = $2",
    )
    .bind(party)
    .bind(account.code())
    .fetch_one(&mut **tx)
    .await?)
}
