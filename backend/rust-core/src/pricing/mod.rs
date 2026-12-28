use std::collections::HashSet;

use axum::{extract::State, http::StatusCode};
use businessos_contracts::catalog::{PriceList, PriceListInput, PriceListItem, PriceListItemsInput};
use serde_json::json;
use sqlx::Row;

use crate::{
    organizations::support::{duplicate, from_row, must_exist, parse_enum},
    prelude::*,
};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_price_lists, create_price_list))
        .routes(routes!(update_price_list))
        .routes(routes!(list_price_list_items, replace_price_list_items))
}

const DUPLICATE: &[(&str, &str)] = &[
    ("name", "a price list with this name already exists"),
    ("channel", "another active price list is already the default for this channel"),
];
const PRICE_LIST: &str = "SELECT 1 FROM price_lists WHERE id = $1 FOR UPDATE";
const MAX_ITEMS: usize = 10_000;

async fn load(tx: &mut Tx, id: Option<Uuid>) -> ApiResult<Vec<PriceList>> {
    Ok(sqlx::query(
        "SELECT l.id, l.name, l.channel, l.prices_include_tax, l.is_active,
           (SELECT count(*) FROM price_list_items i WHERE i.organization_id = l.organization_id AND i.price_list_id = l.id) AS item_count
         FROM price_lists l WHERE $1::uuid IS NULL OR l.id = $1 ORDER BY lower(l.name), l.id",
    )
    .bind(id)
    .try_map(|r| {
        let channel = r.try_get::<Option<String>, _>("channel")?.map(|c| parse_enum(&c)).transpose()?;
        from_row!(r => PriceList { id, name, prices_include_tax, is_active, item_count } with { channel: channel })
    })
    .fetch_all(&mut **tx)
    .await?)
}

async fn load_one(tx: &mut Tx, id: Uuid) -> ApiResult<PriceList> {
    load(tx, Some(id)).await?.pop().ok_or(ApiError::NotFound("price list"))
}

#[utoipa::path(get, path = "/price-lists", tag = "pricing",
    responses((status = 200, body = Vec<PriceList>), (status = "4XX", body = ErrorBody)))]
async fn list_price_lists(State(state): State<AppState>, s: Session) -> ApiResult<Json<Vec<PriceList>>> {
    s.require("pricing.read")?;
    Ok(Json(load(&mut s.tx(&state).await?, None).await?))
}

fn details(p: &PriceList) -> serde_json::Value {
    json!({"name": p.name, "channel": p.channel, "is_active": p.is_active, "prices_include_tax": p.prices_include_tax})
}

#[utoipa::path(post, path = "/price-lists", tag = "pricing", request_body = PriceListInput,
    responses((status = 201, body = PriceList), (status = "4XX", body = ErrorBody)))]
async fn create_price_list(
    State(state): State<AppState>,
    s: Session,
    Json(b): Json<PriceListInput>,
) -> ApiResult<(StatusCode, Json<PriceList>)> {
    s.require("pricing.write")?;
    Validator::new().text("name", &b.name, 100).finish()?;
    let id = Uuid::now_v7();
    let mut tx = s.tx(&state).await?;
    sqlx::query(
        "INSERT INTO price_lists (id, organization_id, name, channel, prices_include_tax, is_active)
         VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(id)
    .bind(s.org_id)
    .bind(b.name.trim())
    .bind(b.channel.map(|c| c.as_str()))
    .bind(b.prices_include_tax)
    .bind(b.is_active)
    .execute(&mut *tx)
    .await
    .map_err(duplicate(DUPLICATE))?;
    let out = load_one(&mut tx, id).await?;
    audit::record(&mut tx, &s, "price_list.created", "price_list", id, details(&out)).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(out)))
}

#[utoipa::path(put, path = "/price-lists/{id}", tag = "pricing", params(("id" = Uuid, Path)),
    request_body = PriceListInput,
    responses((status = 200, body = PriceList), (status = "4XX", body = ErrorBody)))]
async fn update_price_list(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
    Json(b): Json<PriceListInput>,
) -> ApiResult<Json<PriceList>> {
    s.require("pricing.write")?;
    Validator::new().text("name", &b.name, 100).finish()?;
    let mut tx = s.tx(&state).await?;
    must_exist(&mut tx, PRICE_LIST, Some(id), "price list").await?;
    sqlx::query(
        "UPDATE price_lists SET name=$2, channel=$3, prices_include_tax=$4, is_active=$5 WHERE id=$1",
    )
    .bind(id)
    .bind(b.name.trim())
    .bind(b.channel.map(|c| c.as_str()))
    .bind(b.prices_include_tax)
    .bind(b.is_active)
    .execute(&mut *tx)
    .await
    .map_err(duplicate(DUPLICATE))?;
    let out = load_one(&mut tx, id).await?;
    audit::record(&mut tx, &s, "price_list.updated", "price_list", id, details(&out)).await?;
    tx.commit().await?;
    Ok(Json(out))
}

async fn load_items(tx: &mut Tx, list: Uuid) -> ApiResult<Vec<PriceListItem>> {
    Ok(sqlx::query(
        "SELECT i.id, i.price_list_id, i.variant_id, v.sku, trim(p.name || ' ' || v.name) AS name, i.min_qty, i.price
         FROM price_list_items i
         JOIN product_variants v ON v.organization_id = i.organization_id AND v.id = i.variant_id
         JOIN products p ON p.organization_id = v.organization_id AND p.id = v.product_id
         WHERE i.price_list_id = $1 ORDER BY lower(p.name), lower(v.name), v.id, i.min_qty",
    )
    .bind(list)
    .try_map(|r| from_row!(r => PriceListItem { id, price_list_id, variant_id, sku, name, min_qty, price }))
    .fetch_all(&mut **tx)
    .await?)
}

/// By product name, then quantity break.
#[utoipa::path(get, path = "/price-lists/{id}/items", tag = "pricing", params(("id" = Uuid, Path)),
    responses((status = 200, body = Vec<PriceListItem>), (status = "4XX", body = ErrorBody)))]
async fn list_price_list_items(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<PriceListItem>>> {
    s.require("pricing.read")?;
    let mut tx = s.tx(&state).await?;
    must_exist(&mut tx, "SELECT 1 FROM price_lists WHERE id = $1", Some(id), "price list").await?;
    Ok(Json(load_items(&mut tx, id).await?))
}

/// Replaces every item. Unchanged items keep their id, so offline devices only sync the difference.
#[utoipa::path(put, path = "/price-lists/{id}/items", tag = "pricing", params(("id" = Uuid, Path)),
    request_body = PriceListItemsInput,
    responses((status = 200, body = Vec<PriceListItem>), (status = "4XX", body = ErrorBody)))]
async fn replace_price_list_items(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
    Json(b): Json<PriceListItemsInput>,
) -> ApiResult<Json<Vec<PriceListItem>>> {
    s.require("pricing.write")?;
    let mut v = Validator::new();
    v.check(b.items.len() <= MAX_ITEMS, "items", "are too many");
    let limit = Decimal::from(10_000_000_000i64);
    let mut seen = HashSet::new();
    for (i, x) in b.items.iter().enumerate() {
        v.check(
            x.min_qty > Decimal::ZERO && x.min_qty.normalize().scale() <= 3 && x.min_qty < limit,
            format!("items[{i}].min_qty"),
            "must be a positive quantity with at most 3 decimals",
        )
        .check(
            x.price >= Decimal::ZERO && x.price.normalize().scale() <= 4 && x.price < limit,
            format!("items[{i}].price"),
            "must be a non-negative price with at most 4 decimals",
        )
        .check(
            seen.insert((x.variant_id, x.min_qty)),
            format!("items[{i}]"),
            "repeats a product and quantity",
        );
    }
    v.finish()?;
    let variants: Vec<Uuid> = b.items.iter().map(|x| x.variant_id).collect();
    let min_qtys: Vec<Decimal> = b.items.iter().map(|x| x.min_qty).collect();
    let prices: Vec<Decimal> = b.items.iter().map(|x| x.price).collect();
    let ids: Vec<Uuid> = b.items.iter().map(|_| Uuid::now_v7()).collect();

    let mut tx = s.tx(&state).await?;
    must_exist(&mut tx, PRICE_LIST, Some(id), "price list").await?;
    let missing: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM unnest($1::uuid[]) x WHERE NOT EXISTS (SELECT 1 FROM product_variants v WHERE v.id = x))",
    )
    .bind(&variants)
    .fetch_one(&mut *tx)
    .await?;
    if missing {
        return Err(ApiError::NotFound("variant"));
    }
    let removed = sqlx::query(
        "DELETE FROM price_list_items i WHERE i.price_list_id = $1 AND NOT EXISTS (
           SELECT 1 FROM unnest($2::uuid[], $3::numeric[]) x(variant_id, min_qty)
           WHERE x.variant_id = i.variant_id AND x.min_qty = i.min_qty)",
    )
    .bind(id)
    .bind(&variants)
    .bind(&min_qtys)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    let written = sqlx::query(
        "INSERT INTO price_list_items AS i (id, organization_id, price_list_id, variant_id, min_qty, price)
         SELECT x.id, $2, $1, x.variant_id, x.min_qty, x.price
         FROM unnest($3::uuid[], $4::uuid[], $5::numeric[], $6::numeric[]) x(id, variant_id, min_qty, price)
         ON CONFLICT (organization_id, price_list_id, variant_id, min_qty) DO UPDATE SET price = EXCLUDED.price
           WHERE i.price <> EXCLUDED.price",
    )
    .bind(id)
    .bind(s.org_id)
    .bind(&ids)
    .bind(&variants)
    .bind(&min_qtys)
    .bind(&prices)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    let out = load_items(&mut tx, id).await?;
    let details = json!({"items": out.len(), "removed": removed, "added_or_repriced": written});
    audit::record(&mut tx, &s, "price_list.items_replaced", "price_list", id, details).await?;
    tx.commit().await?;
    Ok(Json(out))
}
