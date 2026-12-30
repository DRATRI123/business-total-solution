use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
};
use businessos_contracts::inventory::{AdjustmentLine, AdjustmentRequest, MovementKind};
use businessos_domain::gst::round2;
use serde_json::json;

use super::lines::{
    COST, MAX_LINES, check_batches, has_loose_stock, load_variants, open_warehouse, resolve_batch,
    valid_cost, valid_quantity, validate_batch,
};
use crate::{
    kernel::{
        ledger::{Account, credit, debit},
        today,
    },
    prelude::*,
};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(create_stock_adjustment))
}

fn validate(b: &AdjustmentRequest) -> ApiResult<()> {
    let mut v = Validator::new();
    v.text("reason", &b.reason, 200).check(
        (1..=MAX_LINES).contains(&b.lines.len()),
        "lines",
        "must have between 1 and 500 entries",
    );
    for (i, l) in b.lines.iter().enumerate() {
        let f = format!("lines[{i}]");
        v.check(
            valid_quantity(l.quantity.abs()),
            format!("{f}.quantity"),
            "must be non-zero with at most 3 decimals",
        )
        .check(
            !b.opening || l.quantity > Decimal::ZERO,
            format!("{f}.quantity"),
            "must be positive for opening stock",
        )
        .check(l.unit_cost.is_none_or(valid_cost), format!("{f}.unit_cost"), COST)
        .check(
            l.batch_id.is_none() || l.batch.is_none(),
            format!("{f}.batch"),
            "give either batch_id or batch",
        );
        if let Some(batch) = &l.batch {
            validate_batch(&mut v, &format!("{f}.batch"), batch);
        }
    }
    v.finish()
}

/// Goods sold before they arrived are owed without a batch, and come back without one. Such a product takes these lines
/// without a batch: covering what is owed, and removing what came back.
async fn may_lack_batch(tx: &mut Tx, b: &AdjustmentRequest, l: &AdjustmentLine) -> ApiResult<bool> {
    if l.quantity < Decimal::ZERO {
        return has_loose_stock(tx, b.warehouse_id, l.variant_id).await;
    }
    let on_hand: Option<Decimal> = sqlx::query_scalar(
        "SELECT on_hand FROM stock_balances WHERE warehouse_id = $1 AND variant_id = $2 AND batch_id IS NULL",
    )
    .bind(b.warehouse_id)
    .bind(l.variant_id)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(on_hand.is_some_and(|h| h + l.quantity <= Decimal::ZERO))
}

/// Stock count corrections, write-offs and opening stock. Needs an `Idempotency-Key`.
#[utoipa::path(post, path = "/stock/adjustments", tag = "inventory", request_body = AdjustmentRequest,
    params(("Idempotency-Key" = String, Header)),
    responses((status = 201, body = Created), (status = "4XX", body = ErrorBody)))]
async fn create_stock_adjustment(
    State(state): State<AppState>,
    s: Session,
    headers: HeaderMap,
    Json(b): Json<AdjustmentRequest>,
) -> ApiResult<(StatusCode, Json<Created>)> {
    const SCOPE: &str = "stock.adjust";
    s.require("inventory.write")?;
    validate(&b)?;
    let key = idempotency::key(&headers, None)?;
    let mut tx = s.tx(&state).await?;
    if let Some(done) = idempotency::replay(&mut tx, &s, SCOPE, &key, &b).await? {
        return Ok((StatusCode::CREATED, Json(done)));
    }
    open_warehouse(&mut tx, b.warehouse_id).await?;
    let variants = load_variants(&mut tx, b.lines.iter().map(|l| l.variant_id)).await?;
    let known: Vec<_> = b.lines.iter().filter_map(|l| Some((l.variant_id, l.batch_id?))).collect();
    check_batches(&mut tx, &known).await?;

    // Batches are locked in this order by every document.
    let mut order: Vec<usize> = (0..b.lines.len()).collect();
    order.sort_by_key(|&i| (b.lines[i].variant_id, b.lines[i].batch.as_ref().map(|x| x.batch_no.trim())));
    let mut lines = Vec::with_capacity(b.lines.len());
    for i in order {
        let l = &b.lines[i];
        let batch_id = match &l.batch {
            Some(x) => Some(resolve_batch(&mut tx, &s, l.variant_id, x, &format!("lines[{i}].batch")).await?),
            None => l.batch_id,
        };
        lines.push((l.variant_id, batch_id, l.quantity, l.unit_cost));
    }
    let ids: Vec<Uuid> = variants.keys().copied().collect();
    stock::lock(&mut tx, &[b.warehouse_id], &ids).await?;
    for (i, l) in b.lines.iter().enumerate() {
        if l.batch_id.is_none() && l.batch.is_none() && may_lack_batch(&mut tx, &b, l).await? {
            continue;
        }
        variants[&l.variant_id]
            .check_batch(l.batch_id.is_some() || l.batch.is_some(), format!("lines[{i}].batch"))?;
    }
    lines.sort_by_key(|l| (l.0, l.1));

    let id = Uuid::now_v7();
    let reason = b.reason.trim();
    let (kind, ref_type) = match b.opening {
        true => (MovementKind::Opening, "opening_stock"),
        false => (MovementKind::Adjustment, "stock_adjustment"),
    };
    let src = stock::Source { kind, ref_type, ref_id: id, reason: Some(reason) };
    let (mut gain, mut loss, mut shortfall) = (Decimal::ZERO, Decimal::ZERO, Decimal::ZERO);
    for (variant_id, batch_id, quantity, unit_cost) in lines {
        let k = stock::StockKey { warehouse_id: b.warehouse_id, variant_id, batch_id };
        if quantity > Decimal::ZERO {
            let cost = unit_cost.unwrap_or(variants[&variant_id].purchase_price);
            let amount = round2(quantity * cost);
            shortfall += stock::receive(&mut tx, &s, k, quantity, amount, src).await?;
            gain += amount;
        } else {
            let out = stock::issue(&mut tx, &s, k, -quantity, src).await?;
            loss += out.cost;
        }
    }
    let date = today(&mut tx).await?;
    let no = numbering::next(&mut tx, s.org_id, "STA", date).await?;
    let lines = match b.opening {
        true => vec![debit(Account::Inventory, gain), credit(Account::OpeningEquity, gain)],
        false => vec![
            debit(Account::Inventory, gain),
            credit(Account::StockAdjustment, gain),
            debit(Account::StockAdjustment, loss),
            credit(Account::Inventory, loss),
        ],
    };
    let title = if b.opening { "Opening stock" } else { "Stock adjustment" };
    let entry =
        ledger::Entry { date, ref_type, ref_id: id, narration: format!("{title} {no}: {reason}"), lines };
    ledger::post(&mut tx, &s, entry).await?;
    stock::post_shortfall_cost(&mut tx, &s, date, (id, &no), shortfall).await?;
    let details = json!({"number": no, "opening": b.opening, "reason": reason, "warehouse_id": b.warehouse_id,
        "lines": b.lines.len()});
    audit::record(&mut tx, &s, "stock.adjusted", "stock_adjustment", id, details).await?;
    let out = Created { id };
    idempotency::store(&mut tx, &s, SCOPE, &key, &b, &out).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(out)))
}
