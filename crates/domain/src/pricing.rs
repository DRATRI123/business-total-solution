use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// One quantity break of one price list for the variant being priced.
#[derive(Debug, Clone, PartialEq)]
pub struct PriceBreak {
    pub price_list_id: Uuid,
    pub min_qty: Decimal,
    pub price: Decimal,
    pub includes_tax: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PriceSource {
    CustomerList,
    ChannelList,
    Base,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedPrice {
    pub price: Decimal,
    pub includes_tax: bool,
    pub source: PriceSource,
}

/// Precedence: the customer's price list, then the channel's default list, then the
/// variant's base price. Within a list the largest break with `min_qty <= quantity` wins.
/// A list that has no matching break falls through to the next source.
pub fn resolve_price(
    quantity: Decimal,
    base: (Decimal, bool),
    customer_list: Option<Uuid>,
    channel_list: Option<Uuid>,
    breaks: &[PriceBreak],
) -> ResolvedPrice {
    let best = |list: Option<Uuid>| {
        list.and_then(|id| {
            breaks
                .iter()
                .filter(|b| b.price_list_id == id && b.min_qty <= quantity)
                .max_by_key(|b| b.min_qty)
        })
    };
    for (list, source) in
        [(customer_list, PriceSource::CustomerList), (channel_list, PriceSource::ChannelList)]
    {
        if let Some(b) = best(list) {
            return ResolvedPrice { price: b.price, includes_tax: b.includes_tax, source };
        }
    }
    ResolvedPrice { price: base.0, includes_tax: base.1, source: PriceSource::Base }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal::dec;

    #[test]
    fn precedence_and_quantity_breaks() {
        let (cust, chan) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let b = |l, q, p| PriceBreak { price_list_id: l, min_qty: q, price: p, includes_tax: false };
        let breaks = [b(cust, dec!(10), dec!(80)), b(cust, dec!(50), dec!(70)), b(chan, dec!(1), dec!(90))];
        let price = |q| {
            let r = resolve_price(q, (dec!(100), true), Some(cust), Some(chan), &breaks);
            (r.price, r.source)
        };
        assert_eq!(price(dec!(5)), (dec!(90), PriceSource::ChannelList));
        assert_eq!(price(dec!(10)), (dec!(80), PriceSource::CustomerList));
        assert_eq!(price(dec!(49.999)), (dec!(80), PriceSource::CustomerList));
        assert_eq!(price(dec!(500)), (dec!(70), PriceSource::CustomerList));
        let base = resolve_price(dec!(5), (dec!(100), true), None, None, &breaks);
        assert_eq!((base.price, base.includes_tax, base.source), (dec!(100), true, PriceSource::Base));
    }
}
