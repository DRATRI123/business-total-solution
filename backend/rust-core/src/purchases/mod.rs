mod orders;
mod receipts;

use crate::prelude::*;

pub fn router() -> OpenApiRouter<AppState> {
    orders::router().merge(receipts::router())
}

/// State code of a supplier we can currently trade with.
async fn active_supplier(tx: &mut Tx, id: Uuid) -> ApiResult<String> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT state_code, status FROM parties WHERE id = $1 AND kind = 'supplier' FOR SHARE",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    match row {
        None => Err(ApiError::NotFound("supplier")),
        Some((state, status)) if status == "approved" => Ok(state),
        Some((_, status)) => Err(ApiError::conflict("INVALID_STATE", format!("the supplier is {status}"))),
    }
}
