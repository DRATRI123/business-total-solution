use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
};
use businessos_contracts::inventory::{MovementKind, TransferRequest};
use serde_json::json;

use super::lines::{
    MAX_LINES, QUANTITY, check_batches, has_loose_stock, load_variants, open_warehouse, valid_quantity,
};
use crate::{
    kernel::{today, validate::clean},
    prelude::*,
};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(create_stock_transfer))
}

/// Moves goods, with their cost, between two warehouses of the same state. Needs an `Idempotency-Key`.
#[utoipa::path(post, path = "/stock/transfers", tag = "inventory", request_body = TransferRequest,
    params(("Idempotency-Key" = String, Header)),
    responses((status = 201, body = Created), (status = "4XX", body = ErrorBody)))]
async fn create_stock_transfer(
    State(state): State<AppState>,
    s: Session,
    headers: HeaderMap,
    Json(b): Json<TransferRequest>,
) -> ApiResult<(StatusCode, Json<Created>)> {
    const SCOPE: &str = "stock.transfer";
    s.require("inventory.write")?;
    let notes = clean(b.notes.clone());
    let mut v = Validator::new();
    v.check(
        b.from_warehouse_id != b.to_warehouse_id,
        "to_warehouse_id",
        "must differ from the source warehouse",
    )
    .check((1..=MAX_LINES).contains(&b.lines.len()), "lines", "must have between 1 and 500 entries")
    .check(notes.as_ref().is_none_or(|n| n.chars().count() <= 1000), "notes", "is too long");
    for (i, l) in b.lines.iter().enumerate() {
        v.check(valid_quantity(l.quantity), format!("lines[{i}].quantity"), QUANTITY);
    }
    v.finish()?;
    let key = idempotency::key(&headers, None)?;
    let mut tx = s.tx(&state).await?;
    if let Some(done) = idempotency::replay(&mut tx, &s, SCOPE, &key, &b).await? {
        return Ok((StatusCode::CREATED, Json(done)));
    }
    let from = open_warehouse(&mut tx, b.from_warehouse_id).await?;
    let to = open_warehouse(&mut tx, b.to_warehouse_id).await?;
    if from.state_code != to.state_code {
        return Err(ApiError::conflict(
            "INVALID_STATE",
            "the warehouses are in different states; that transfer needs a tax invoice, which is not supported yet",
        ));
    }
    let variants = load_variants(&mut tx, b.lines.iter().map(|l| l.variant_id)).await?;
    let batches: Vec<_> = b.lines.iter().filter_map(|l| Some((l.variant_id, l.batch_id?))).collect();
    check_batches(&mut tx, &batches).await?;
    let ids: Vec<Uuid> = variants.keys().copied().collect();
    stock::lock(&mut tx, &[b.from_warehouse_id, b.to_warehouse_id], &ids).await?;
    for (i, l) in b.lines.iter().enumerate() {
        if l.batch_id.is_none() && has_loose_stock(&mut tx, b.from_warehouse_id, l.variant_id).await? {
            continue;
        }
        variants[&l.variant_id].check_batch(l.batch_id.is_some(), format!("lines[{i}].batch_id"))?;
    }

    let id = Uuid::now_v7();
    let src = |kind| stock::Source { kind, ref_type: "stock_transfer", ref_id: id, reason: notes.as_deref() };
    let mut lines: Vec<_> = b.lines.iter().collect();
    lines.sort_by_key(|l| (l.variant_id, l.batch_id));
    let mut shortfall = Decimal::ZERO;
    for l in lines {
        let key =
            |warehouse_id| stock::StockKey { warehouse_id, variant_id: l.variant_id, batch_id: l.batch_id };
        let out =
            stock::issue(&mut tx, &s, key(b.from_warehouse_id), l.quantity, src(MovementKind::TransferOut))
                .await?;
        let to = key(b.to_warehouse_id);
        shortfall +=
            stock::receive(&mut tx, &s, to, l.quantity, out.cost, src(MovementKind::TransferIn)).await?;
    }
    let date = today(&mut tx).await?;
    let no = numbering::next(&mut tx, s.org_id, "TRF", date).await?;
    sqlx::query(
        "INSERT INTO stock_transfers (id, organization_id, transfer_no, from_warehouse_id, to_warehouse_id, notes, created_by)
         VALUES ($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(id)
    .bind(s.org_id)
    .bind(&no)
    .bind(b.from_warehouse_id)
    .bind(b.to_warehouse_id)
    .bind(&notes)
    .bind(s.user_id)
    .execute(&mut *tx)
    .await?;
    stock::post_shortfall_cost(&mut tx, &s, date, (id, &no), shortfall).await?;
    let details =
        json!({"number": no, "from": b.from_warehouse_id, "to": b.to_warehouse_id, "lines": b.lines.len()});
    audit::record(&mut tx, &s, "stock.transferred", "stock_transfer", id, details).await?;
    let out = Created { id };
    idempotency::store(&mut tx, &s, SCOPE, &key, &b, &out).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(out)))
}
