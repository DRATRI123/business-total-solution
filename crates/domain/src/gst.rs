use rust_decimal::{Decimal, RoundingStrategy, dec};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error, PartialEq)]
pub enum TaxError {
    #[error("quantity must be positive with at most 3 decimals")]
    Quantity,
    #[error("unit price must be non-negative with at most 4 decimals")]
    UnitPrice,
    #[error("discount percent must be between 0 and 100")]
    Discount,
    #[error("GST rate must be between 0 and 100")]
    Rate,
    #[error("amount is too large")]
    Overflow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Supply {
    /// Seller and place of supply in the same state: CGST + SGST.
    IntraState,
    /// Different states: IGST.
    InterState,
}

impl Supply {
    pub fn from_states(seller: &str, place_of_supply: &str) -> Self {
        if seller == place_of_supply { Self::IntraState } else { Self::InterState }
    }
}

/// The registration a warehouse trades under: its own, or the organization's when in the same state.
pub fn registration<'a>(
    warehouse: (Option<&'a str>, &str),
    organization: (Option<&'a str>, &str),
) -> Option<&'a str> {
    warehouse.0.or(if warehouse.1 == organization.1 { organization.0 } else { None })
}

/// Only a registered seller may charge GST.
pub fn sale_rate(seller_gstin: Option<&str>, product_rate: Decimal) -> Decimal {
    if seller_gstin.is_some() { product_rate } else { Decimal::ZERO }
}

#[derive(Debug, Clone, Copy)]
pub struct LineInput {
    pub quantity: Decimal,
    pub unit_price: Decimal,
    pub price_includes_tax: bool,
    pub discount_percent: Decimal,
    pub gst_rate: Decimal,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct LineAmounts {
    /// quantity x unit price, before discount (tax-inclusive when the price is).
    pub gross: Decimal,
    pub discount: Decimal,
    pub taxable: Decimal,
    pub cgst: Decimal,
    pub sgst: Decimal,
    pub igst: Decimal,
    /// taxable + taxes
    pub total: Decimal,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct DocumentTotals {
    pub subtotal: Decimal,
    pub discount_total: Decimal,
    pub taxable_total: Decimal,
    pub cgst_total: Decimal,
    pub sgst_total: Decimal,
    pub igst_total: Decimal,
    /// Adjustment to the nearest rupee.
    pub round_off: Decimal,
    pub grand_total: Decimal,
}

/// Paise rounding, half away from zero.
pub fn round2(v: Decimal) -> Decimal {
    v.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
}

const MAX_AMOUNT: Decimal = dec!(9_999_999_999_999.99);

/// Tax for one line. Invariants, for every valid input:
/// `total == taxable + cgst + sgst + igst`, `cgst == sgst`, and a tax-inclusive line's
/// total is exactly what the customer was quoted (any odd paisa moves into `taxable`).
pub fn compute_line(input: &LineInput, supply: Supply) -> Result<LineAmounts, TaxError> {
    let LineInput { quantity, unit_price, price_includes_tax, discount_percent, gst_rate } = *input;
    if quantity <= Decimal::ZERO || quantity.normalize().scale() > 3 {
        return Err(TaxError::Quantity);
    }
    if unit_price < Decimal::ZERO || unit_price.normalize().scale() > 4 {
        return Err(TaxError::UnitPrice);
    }
    if !(Decimal::ZERO..=dec!(100)).contains(&discount_percent) {
        return Err(TaxError::Discount);
    }
    if !(Decimal::ZERO..=dec!(100)).contains(&gst_rate) {
        return Err(TaxError::Rate);
    }
    let gross = quantity.checked_mul(unit_price).filter(|g| *g <= MAX_AMOUNT).ok_or(TaxError::Overflow)?;
    let gross = round2(gross);
    let discount = round2(gross * discount_percent / dec!(100));
    let net = gross - discount;
    let mut a = LineAmounts { gross, discount, ..Default::default() };
    if price_includes_tax {
        let tax = net - round2(net * dec!(100) / (dec!(100) + gst_rate));
        match supply {
            Supply::IntraState => {
                a.cgst = round2(tax / dec!(2));
                a.sgst = a.cgst;
            }
            Supply::InterState => a.igst = tax,
        }
        a.taxable = net - a.cgst - a.sgst - a.igst;
    } else {
        a.taxable = net;
        match supply {
            Supply::IntraState => {
                a.cgst = round2(net * gst_rate / dec!(200));
                a.sgst = a.cgst;
            }
            Supply::InterState => a.igst = round2(net * gst_rate / dec!(100)),
        }
    }
    a.total = a.taxable + a.cgst + a.sgst + a.igst;
    Ok(a)
}

pub fn document_totals(lines: &[LineAmounts]) -> DocumentTotals {
    let mut t = DocumentTotals::default();
    let mut exact = Decimal::ZERO;
    for l in lines {
        t.subtotal += l.gross;
        t.discount_total += l.discount;
        t.taxable_total += l.taxable;
        t.cgst_total += l.cgst;
        t.sgst_total += l.sgst;
        t.igst_total += l.igst;
        exact += l.total;
    }
    t.grand_total = exact.round_dp_with_strategy(0, RoundingStrategy::MidpointAwayFromZero);
    t.grand_total.rescale(2);
    t.round_off = t.grand_total - exact;
    t
}

/// Share of an original line when `part` of `whole` units are split off (a return, or one batch
/// of several). `already` is the quantity split off before. Works on cumulative amounts, so the
/// parts of a line always add up to exactly the original line however it is divided.
pub fn split_line(line: &LineAmounts, whole: Decimal, already: Decimal, part: Decimal) -> LineAmounts {
    let share = |v: Decimal| round2(v * (already + part) / whole) - round2(v * already / whole);
    let mut a = LineAmounts {
        gross: share(line.gross),
        discount: share(line.discount),
        taxable: share(line.taxable),
        cgst: share(line.cgst),
        sgst: share(line.sgst),
        igst: share(line.igst),
        total: Decimal::ZERO,
    };
    a.total = a.taxable + a.cgst + a.sgst + a.igst;
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(q: Decimal, p: Decimal, inc: bool, d: Decimal, r: Decimal) -> LineInput {
        LineInput { quantity: q, unit_price: p, price_includes_tax: inc, discount_percent: d, gst_rate: r }
    }

    #[test]
    fn exclusive_price() {
        let a =
            compute_line(&line(dec!(10), dec!(100), false, dec!(10), dec!(12)), Supply::IntraState).unwrap();
        assert_eq!(
            (a.gross, a.discount, a.taxable, a.cgst, a.sgst, a.igst, a.total),
            (dec!(1000), dec!(100), dec!(900), dec!(54), dec!(54), dec!(0), dec!(1008))
        );
        let b =
            compute_line(&line(dec!(10), dec!(100), false, dec!(10), dec!(12)), Supply::InterState).unwrap();
        assert_eq!((b.igst, b.cgst, b.total), (dec!(108), dec!(0), dec!(1008)));
    }

    #[test]
    fn inclusive_price_backs_out_tax() {
        let a = compute_line(&line(dec!(1), dec!(118), true, dec!(0), dec!(18)), Supply::IntraState).unwrap();
        assert_eq!((a.taxable, a.cgst, a.sgst, a.total), (dec!(100), dec!(9), dec!(9), dec!(118)));
    }

    #[test]
    fn invariants_hold_across_many_inputs() {
        for paise in 1..3000 {
            let p = Decimal::new(paise * 7, 2);
            for rate in [dec!(0), dec!(0.25), dec!(3), dec!(5), dec!(12), dec!(18), dec!(28), dec!(40)] {
                for supply in [Supply::IntraState, Supply::InterState] {
                    for inc in [true, false] {
                        let a = compute_line(&line(dec!(3), p, inc, dec!(7.5), rate), supply).unwrap();
                        assert_eq!(a.total, a.taxable + a.cgst + a.sgst + a.igst);
                        assert_eq!(a.cgst, a.sgst);
                        assert!(a.taxable >= dec!(0) && a.cgst >= dec!(0) && a.igst >= dec!(0));
                        if inc {
                            assert_eq!(a.total, a.gross - a.discount);
                        }
                        let parts = [dec!(1), dec!(0.5), dec!(1.5)];
                        let mut done = dec!(0);
                        let mut sum = dec!(0);
                        for q in parts {
                            sum += split_line(&a, dec!(3), done, q).total;
                            done += q;
                        }
                        assert_eq!(sum, a.total);
                    }
                }
            }
        }
    }

    #[test]
    fn totals_round_to_rupee() {
        let l = LineAmounts {
            gross: dec!(10.50),
            taxable: dec!(10.50),
            total: dec!(10.50),
            ..Default::default()
        };
        let t = document_totals(&[l]);
        assert_eq!((t.grand_total, t.round_off), (dec!(11.00), dec!(0.50)));
    }

    #[test]
    fn rejects_bad_input() {
        let bad = |l| compute_line(&l, Supply::IntraState).unwrap_err();
        assert_eq!(bad(line(dec!(0), dec!(1), false, dec!(0), dec!(5))), TaxError::Quantity);
        assert_eq!(bad(line(dec!(1.2345), dec!(1), false, dec!(0), dec!(5))), TaxError::Quantity);
        assert_eq!(bad(line(dec!(1), dec!(-1), false, dec!(0), dec!(5))), TaxError::UnitPrice);
        assert_eq!(bad(line(dec!(1), dec!(1), false, dec!(101), dec!(5))), TaxError::Discount);
        assert_eq!(bad(line(Decimal::MAX, dec!(1000), false, dec!(0), dec!(5))), TaxError::Overflow);
    }
}
