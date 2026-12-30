use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
};
use businessos_contracts::sync::{Device, DeviceInput, DeviceUpdate};
use businessos_domain::numbering::fiscal_year;
use serde_json::json;

use crate::{kernel::today, prelude::*};

#[derive(sqlx::FromRow)]
struct Row {
    id: Uuid,
    code: String,
    name: String,
    warehouse_id: Option<Uuid>,
    is_active: bool,
    last_invoice_serial: i64,
}

async fn load(tx: &mut Tx, id: Option<Uuid>) -> ApiResult<Vec<Device>> {
    let fiscal_year = fiscal_year(today(tx).await?);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT d.id, d.code, d.name, d.warehouse_id, d.is_active, coalesce(q.last_no, 0) AS last_invoice_serial
         FROM devices d LEFT JOIN document_sequences q ON q.organization_id = d.organization_id AND q.series = d.code AND q.fiscal_year = $1
         WHERE $2::uuid IS NULL OR d.id = $2 ORDER BY d.created_at, d.code",
    )
    .bind(&fiscal_year)
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| Device {
            id: r.id,
            code: r.code,
            name: r.name,
            warehouse_id: r.warehouse_id,
            is_active: r.is_active,
            fiscal_year: fiscal_year.clone(),
            last_invoice_serial: r.last_invoice_serial,
        })
        .collect())
}

async fn require_active_warehouse(tx: &mut Tx, id: Uuid) -> ApiResult<()> {
    let active: Option<bool> = sqlx::query_scalar("SELECT is_active FROM warehouses WHERE id = $1")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?;
    if active != Some(true) {
        return Err(ApiError::field("warehouse_id", "is not an active warehouse"));
    }
    Ok(())
}

/// P01 to P99, then Q01 and so on, wrapping after Z99 to A01.
fn code(n: i64) -> Option<String> {
    (0..26 * 99).contains(&n).then(|| {
        let letter = (b'A' + ((15 + n / 99) % 26) as u8) as char;
        format!("{letter}{:02}", n % 99 + 1)
    })
}

#[utoipa::path(get, path = "/sync/devices", tag = "sync",
    responses((status = 200, body = Vec<Device>), (status = "4XX", body = ErrorBody)))]
pub(super) async fn list_devices(State(state): State<AppState>, s: Session) -> ApiResult<Json<Vec<Device>>> {
    s.require("pos.sell")?;
    let mut tx = s.tx(&state).await?;
    Ok(Json(load(&mut tx, None).await?))
}

/// Registers an offline till and assigns its invoice series. Send an `Idempotency-Key` to retry safely.
#[utoipa::path(post, path = "/sync/devices", tag = "sync", request_body = DeviceInput,
    responses((status = 201, body = Device), (status = "4XX", body = ErrorBody)))]
pub(super) async fn register_device(
    State(state): State<AppState>,
    s: Session,
    headers: HeaderMap,
    Json(b): Json<DeviceInput>,
) -> ApiResult<(StatusCode, Json<Device>)> {
    s.require("pos.sell")?;
    Validator::new().text("name", &b.name, 100).finish()?;
    let key = match headers.contains_key("idempotency-key") {
        true => Some(idempotency::key(&headers, None)?),
        false => None,
    };
    let mut tx = s.tx(&state).await?;
    if let Some(key) = &key
        && let Some(done) = idempotency::replay(&mut tx, &s, "devices.create", key, &b).await?
    {
        return Ok((StatusCode::CREATED, Json(done)));
    }
    if let Some(w) = b.warehouse_id {
        require_active_warehouse(&mut tx, w).await?;
    }
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("{}:device-code", s.org_id))
        .execute(&mut *tx)
        .await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM devices").fetch_one(&mut *tx).await?;
    let code = code(count).ok_or_else(|| ApiError::conflict("INVALID_STATE", "no device codes are left"))?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO devices (id, organization_id, code, name, warehouse_id, registered_by) VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(id)
    .bind(s.org_id)
    .bind(&code)
    .bind(b.name.trim())
    .bind(b.warehouse_id)
    .bind(s.user_id)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        &s,
        "device.registered",
        "device",
        id,
        json!({"code": code, "name": b.name.trim()}),
    )
    .await?;
    let out = load(&mut tx, Some(id)).await?.pop().ok_or(ApiError::NotFound("device"))?;
    if let Some(key) = &key {
        idempotency::store(&mut tx, &s, "devices.create", key, &b, &out).await?;
    }
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(out)))
}

/// Renames, moves or deactivates a till. Bills of a deactivated till are refused until it is active again.
#[utoipa::path(put, path = "/sync/devices/{id}", tag = "sync", params(("id" = Uuid, Path)), request_body = DeviceUpdate,
    responses((status = 200, body = Device), (status = "4XX", body = ErrorBody)))]
pub(super) async fn update_device(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
    Json(b): Json<DeviceUpdate>,
) -> ApiResult<Json<Device>> {
    s.require("sync.manage")?;
    Validator::new().text("name", &b.name, 100).finish()?;
    let mut tx = s.tx(&state).await?;
    let current: Option<Uuid> =
        sqlx::query_scalar("SELECT warehouse_id FROM devices WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(ApiError::NotFound("device"))?;
    if let Some(w) = b.warehouse_id.filter(|w| current != Some(*w)) {
        require_active_warehouse(&mut tx, w).await?;
    }
    sqlx::query("UPDATE devices SET name = $2, warehouse_id = $3, is_active = $4 WHERE id = $1")
        .bind(id)
        .bind(b.name.trim())
        .bind(b.warehouse_id)
        .bind(b.is_active)
        .execute(&mut *tx)
        .await?;
    let details = json!({"name": b.name.trim(), "warehouse_id": b.warehouse_id, "is_active": b.is_active});
    audit::record(&mut tx, &s, "device.updated", "device", id, details).await?;
    let out = load(&mut tx, Some(id)).await?.pop().ok_or(ApiError::NotFound("device"))?;
    tx.commit().await?;
    Ok(Json(out))
}

#[cfg(test)]
mod tests {
    #[test]
    fn codes_are_unique_and_fit_the_series_format() {
        let all: Vec<String> = (0..26 * 99).map(|n| super::code(n).unwrap()).collect();
        assert_eq!((all[0].as_str(), all[98].as_str(), all[99].as_str()), ("P01", "P99", "Q01"));
        assert_eq!(all.iter().collect::<std::collections::HashSet<_>>().len(), all.len());
        assert_eq!(super::code(26 * 99), None);
    }
}
