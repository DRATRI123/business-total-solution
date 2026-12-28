use rust_decimal::Decimal;

/// Credit position of a customer. `limit: None` means the limit is not enforced;
/// `Some(0)` means the customer has no credit.
#[derive(Debug, Clone, Copy)]
pub struct CreditPosition {
    pub limit: Option<Decimal>,
    /// Receivable balance in the ledger (negative when the customer is in advance).
    pub outstanding: Decimal,
    /// Approved orders not yet invoiced.
    pub committed: Decimal,
}

impl CreditPosition {
    pub fn available(&self) -> Option<Decimal> {
        self.limit.map(|l| l - self.outstanding - self.committed)
    }

    pub fn allows(&self, amount: Decimal) -> bool {
        self.available().is_none_or(|a| amount <= a)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal::dec;

    #[test]
    fn limit_counts_uninvoiced_orders() {
        let p = CreditPosition { limit: Some(dec!(1000)), outstanding: dec!(600), committed: dec!(300) };
        assert!(p.allows(dec!(100)));
        assert!(!p.allows(dec!(100.01)));
    }

    #[test]
    fn zero_limit_allows_only_advance_and_none_is_unlimited() {
        let zero = CreditPosition { limit: Some(dec!(0)), outstanding: dec!(-500), committed: dec!(0) };
        assert!(zero.allows(dec!(500)));
        assert!(!zero.allows(dec!(501)));
        let none = CreditPosition { limit: None, outstanding: dec!(9999999), committed: dec!(0) };
        assert!(none.allows(dec!(1)));
    }
}
