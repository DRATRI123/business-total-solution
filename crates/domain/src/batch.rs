use chrono::NaiveDate;
use rust_decimal::Decimal;
use uuid::Uuid;

/// Stock available in one (warehouse, variant, batch) balance row.
#[derive(Debug, Clone, PartialEq)]
pub struct BatchStock {
    pub batch_id: Option<Uuid>,
    pub expiry_date: Option<NaiveDate>,
    pub available: Decimal,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Allocation {
    pub batch_id: Option<Uuid>,
    pub quantity: Decimal,
}

/// First-expiry-first-out. Expired batches are never sold (a batch is sellable up to and
/// including its expiry date). Undated stock is used last. Returns the shortfall on failure.
pub fn allocate_fefo(
    mut stock: Vec<BatchStock>,
    quantity: Decimal,
    today: NaiveDate,
) -> Result<Vec<Allocation>, Decimal> {
    stock.retain(|s| s.available > Decimal::ZERO && s.expiry_date.is_none_or(|e| e >= today));
    stock.sort_by_key(|s| (s.expiry_date.is_none(), s.expiry_date, s.batch_id));
    let mut left = quantity;
    let mut out = Vec::new();
    for s in stock {
        if left <= Decimal::ZERO {
            break;
        }
        let take = left.min(s.available);
        left -= take;
        out.push(Allocation { batch_id: s.batch_id, quantity: take });
    }
    if left > Decimal::ZERO { Err(left) } else { Ok(out) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal::dec;

    fn s(id: u128, exp: Option<&str>, q: Decimal) -> BatchStock {
        BatchStock {
            batch_id: Some(Uuid::from_u128(id)),
            expiry_date: exp.map(|e| e.parse().unwrap()),
            available: q,
        }
    }

    #[test]
    fn earliest_expiry_first_and_expired_excluded() {
        let today = "2026-06-15".parse().unwrap();
        let stock = vec![
            s(1, None, dec!(100)),
            s(2, Some("2027-01-01"), dec!(5)),
            s(3, Some("2026-06-15"), dec!(3)),
            s(4, Some("2026-06-14"), dec!(50)),
        ];
        let got = allocate_fefo(stock.clone(), dec!(10), today).unwrap();
        let ids: Vec<_> = got.iter().map(|a| (a.batch_id.unwrap().as_u128(), a.quantity)).collect();
        assert_eq!(ids, vec![(3, dec!(3)), (2, dec!(5)), (1, dec!(2))]);
        assert_eq!(allocate_fefo(stock, dec!(109), today), Err(dec!(1)));
    }
}
