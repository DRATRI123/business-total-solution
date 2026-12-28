use axum::{extract::State, http::StatusCode};
use businessos_contracts::inventory::{Warehouse, WarehouseInput};
use serde_json::json;

use crate::{
    kernel::validate::clean,
    organizations::support::{duplicate, from_row},
    prelude::*,
};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(list_warehouses, create_warehouse)).routes(routes!(update_warehouse))
}

const DUPLICATE: &[(&str, &str)] = &[("code", "a warehouse with this code already exists")];

/// All warehouses, the default one first.
#[utoipa::path(get, path = "/warehouses", tag = "warehouses",
    responses((status = 200, body = Vec<Warehouse>), (status = "4XX", body = ErrorBody)))]
async fn list_warehouses(State(state): State<AppState>, s: Session) -> ApiResult<Json<Vec<Warehouse>>> {
    s.require("inventory.read")?;
    let mut tx = s.tx(&state).await?;
    let rows = sqlx::query(
        "SELECT id, code, name, state_code, gstin, address, is_default, is_active FROM warehouses
         ORDER BY is_default DESC, lower(name), id",
    )
    .try_map(
        |r| from_row!(r => Warehouse { id, code, name, state_code, gstin, address, is_default, is_active }),
    )
    .fetch_all(&mut *tx)
    .await?;
    Ok(Json(rows))
}

fn validate(mut b: WarehouseInput) -> ApiResult<WarehouseInput> {
    b.code = b.code.trim().to_owned();
    b.name = b.name.trim().to_owned();
    b.gstin = clean(b.gstin).map(|g| g.to_uppercase());
    b.address = clean(b.address);
    Validator::new()
        .text("code", &b.code, 20)
        .text("name", &b.name, 100)
        .state_code("state_code", &b.state_code)
        .gstin("gstin", b.gstin.as_deref(), &b.state_code)
        .check(b.address.as_ref().is_none_or(|a| a.chars().count() <= 1000), "address", "is too long")
        .check(b.is_active || !b.is_default, "is_active", "the default warehouse must be active")
        .finish()?;
    Ok(b)
}

/// Serializes changes to which warehouse is the default.
async fn take_default(tx: &mut Tx, id: Uuid) -> ApiResult<()> {
    sqlx::query("SELECT id FROM organizations WHERE id = app_current_org() FOR NO KEY UPDATE")
        .execute(&mut **tx)
        .await?;
    sqlx::query("UPDATE warehouses SET is_default = false WHERE is_default AND id <> $1")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

fn output(id: Uuid, b: WarehouseInput) -> Warehouse {
    Warehouse {
        id,
        code: b.code,
        name: b.name,
        state_code: b.state_code,
        gstin: b.gstin,
        address: b.address,
        is_default: b.is_default,
        is_active: b.is_active,
    }
}

/// Making a warehouse the default takes that role from the current one.
#[utoipa::path(post, path = "/warehouses", tag = "warehouses", request_body = WarehouseInput,
    responses((status = 201, body = Warehouse), (status = "4XX", body = ErrorBody)))]
async fn create_warehouse(
    State(state): State<AppState>,
    s: Session,
    Json(b): Json<WarehouseInput>,
) -> ApiResult<(StatusCode, Json<Warehouse>)> {
    s.require("inventory.write")?;
    let b = validate(b)?;
    let id = Uuid::now_v7();
    let mut tx = s.tx(&state).await?;
    if b.is_default {
        take_default(&mut tx, id).await?;
    }
    sqlx::query(
        "INSERT INTO warehouses (id, organization_id, code, name, state_code, gstin, address, is_default, is_active)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
    )
    .bind(id)
    .bind(s.org_id)
    .bind(&b.code)
    .bind(&b.name)
    .bind(&b.state_code)
    .bind(&b.gstin)
    .bind(&b.address)
    .bind(b.is_default)
    .bind(b.is_active)
    .execute(&mut *tx)
    .await
    .map_err(duplicate(DUPLICATE))?;
    audit::record(&mut tx, &s, "warehouse.created", "warehouse", id, json!({"code": b.code, "name": b.name}))
        .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(output(id, b))))
}

#[utoipa::path(put, path = "/warehouses/{id}", tag = "warehouses", params(("id" = Uuid, Path)),
    request_body = WarehouseInput,
    responses((status = 200, body = Warehouse), (status = "4XX", body = ErrorBody)))]
async fn update_warehouse(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
    Json(b): Json<WarehouseInput>,
) -> ApiResult<Json<Warehouse>> {
    s.require("inventory.write")?;
    let b = validate(b)?;
    let mut tx = s.tx(&state).await?;
    if b.is_default {
        take_default(&mut tx, id).await?;
    }
    let (was_default, old_state): (bool, String) =
        sqlx::query_as("SELECT is_default, state_code FROM warehouses WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(ApiError::NotFound("warehouse"))?;
    if old_state != b.state_code {
        // The state decides CGST/SGST or IGST on everything already recorded here.
        let in_use: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM stock_movements WHERE warehouse_id = $1)
                 OR EXISTS (SELECT 1 FROM sales_orders WHERE warehouse_id = $1)
                 OR EXISTS (SELECT 1 FROM purchase_orders WHERE warehouse_id = $1)",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if in_use {
            return Err(ApiError::conflict(
                "INVALID_STATE",
                "this warehouse already has stock or orders; create a new warehouse for the other state",
            ));
        }
    }
    if was_default && !b.is_default {
        return Err(ApiError::conflict("INVALID_STATE", "make another warehouse the default instead"));
    }
    if !b.is_active {
        let holds_stock: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM stock_balances WHERE warehouse_id = $1 AND (on_hand <> 0 OR reserved <> 0))",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if holds_stock {
            return Err(ApiError::conflict(
                "INVALID_STATE",
                "move or write off its stock before deactivating it",
            ));
        }
    }
    sqlx::query(
        "UPDATE warehouses SET code=$2, name=$3, state_code=$4, gstin=$5, address=$6, is_default=$7, is_active=$8 WHERE id=$1",
    )
    .bind(id)
    .bind(&b.code)
    .bind(&b.name)
    .bind(&b.state_code)
    .bind(&b.gstin)
    .bind(&b.address)
    .bind(b.is_default)
    .bind(b.is_active)
    .execute(&mut *tx)
    .await
    .map_err(duplicate(DUPLICATE))?;
    let details =
        json!({"code": b.code, "gstin": b.gstin, "is_default": b.is_default, "is_active": b.is_active});
    audit::record(&mut tx, &s, "warehouse.updated", "warehouse", id, details).await?;
    tx.commit().await?;
    Ok(Json(output(id, b)))
}
