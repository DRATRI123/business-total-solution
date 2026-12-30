use axum::{extract::State, http::StatusCode};
use businessos_contracts::sync::{RejectedMutation, ResolveRejectedRequest};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use crate::{prelude::*, sales::support::text_enum};

#[derive(sqlx::FromRow)]
struct Row {
    mutation_id: Uuid,
    user_name: String,
    kind: String,
    payload: Value,
    error_code: Option<String>,
    error_message: Option<String>,
    processed_at: DateTime<Utc>,
}

/// Refused offline work nobody has dealt with yet, newest first.
#[utoipa::path(get, path = "/sync/rejected", tag = "sync", params(ListQuery),
    responses((status = 200, body = Page<RejectedMutation>), (status = "4XX", body = ErrorBody)))]
pub(super) async fn list_rejected_mutations(
    State(state): State<AppState>,
    s: Session,
    Query(l): Query<ListQuery>,
) -> ApiResult<Json<Page<RejectedMutation>>> {
    s.require("sync.manage")?;
    let mut tx = s.tx(&state).await?;
    let pattern = l.pattern();
    let total = sqlx::query_scalar(
        "SELECT count(*) FROM sync_mutations m JOIN users u ON u.organization_id = m.organization_id AND u.id = m.user_id
         WHERE m.status = 'rejected' AND m.resolved_at IS NULL AND (u.full_name ILIKE $1 OR m.error_message ILIKE $1 OR m.kind ILIKE $1)",
    )
    .bind(&pattern)
    .fetch_one(&mut *tx)
    .await?;
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT m.mutation_id, u.full_name AS user_name, m.kind, m.payload, m.error_code, m.error_message, m.processed_at
         FROM sync_mutations m JOIN users u ON u.organization_id = m.organization_id AND u.id = m.user_id
         WHERE m.status = 'rejected' AND m.resolved_at IS NULL AND (u.full_name ILIKE $1 OR m.error_message ILIKE $1 OR m.kind ILIKE $1)
         ORDER BY m.processed_at DESC, m.mutation_id DESC LIMIT $2 OFFSET $3",
    )
    .bind(&pattern)
    .bind(l.per_page())
    .bind(l.offset())
    .fetch_all(&mut *tx)
    .await?;
    let items = rows
        .into_iter()
        .map(|r| {
            Ok(RejectedMutation {
                mutation_id: r.mutation_id,
                user_name: r.user_name,
                kind: text_enum(&r.kind)?,
                payload: r.payload,
                error_code: r.error_code,
                error_message: r.error_message,
                processed_at: r.processed_at,
            })
        })
        .collect::<ApiResult<_>>()?;
    Ok(Json(Page { items, total, page: l.page(), per_page: l.per_page() }))
}

/// Records how a refused mutation was dealt with and takes it off the list. It is not applied.
#[utoipa::path(post, path = "/sync/rejected/{mutation_id}/resolve", tag = "sync", params(("mutation_id" = Uuid, Path)),
    request_body = ResolveRejectedRequest, responses((status = 204), (status = "4XX", body = ErrorBody)))]
pub(super) async fn resolve_rejected_mutation(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
    Json(b): Json<ResolveRejectedRequest>,
) -> ApiResult<StatusCode> {
    s.require("sync.manage")?;
    Validator::new().text("note", &b.note, 1000).finish()?;
    let mut tx = s.tx(&state).await?;
    let done = sqlx::query(
        "UPDATE sync_mutations SET resolved_at = now(), resolution_note = $2
         WHERE mutation_id = $1 AND status = 'rejected' AND resolved_at IS NULL",
    )
    .bind(id)
    .bind(b.note.trim())
    .execute(&mut *tx)
    .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::NotFound("unresolved mutation"));
    }
    audit::record(&mut tx, &s, "sync.rejected_resolved", "sync_mutation", id, json!({"note": b.note.trim()}))
        .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
