mod orders;
mod receipts;

use crate::prelude::*;

pub fn router() -> OpenApiRouter<AppState> {
    orders::router().merge(receipts::router())
}

/// The supplier facts that decide the tax on a purchase.
struct SupplierTax {
    state_code: String,
    has_gstin: bool,
}

impl SupplierTax {
    /// A supplier without a GSTIN may not charge GST, so there is no input credit to claim.
    fn rate(&self, product_rate: Decimal) -> Decimal {
        if self.has_gstin { product_rate } else { Decimal::ZERO }
    }
}

/// Tax facts of a supplier we can currently trade with.
async fn active_supplier(tx: &mut Tx, id: Uuid) -> ApiResult<SupplierTax> {
    let row: Option<(String, bool, String)> = sqlx::query_as(
        "SELECT state_code, gstin IS NOT NULL, status FROM parties WHERE id = $1 AND kind = 'supplier' FOR SHARE",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    match row {
        None => Err(ApiError::NotFound("supplier")),
        Some((state_code, has_gstin, status)) if status == "approved" => {
            Ok(SupplierTax { state_code, has_gstin })
        }
        Some((_, _, status)) => Err(ApiError::conflict("INVALID_STATE", format!("the supplier is {status}"))),
    }
}
