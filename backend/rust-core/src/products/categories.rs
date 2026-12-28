use axum::{extract::State, http::StatusCode};
use businessos_contracts::catalog::{Category, CategoryInput};
use serde_json::json;

use crate::{
    organizations::support::{duplicate, from_row, must_exist},
    prelude::*,
};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(list_categories, create_category)).routes(routes!(update_category))
}

const DUPLICATE: &[(&str, &str)] = &[("name", "a category with this name already exists here")];
const PARENT: &str = "SELECT 1 FROM categories WHERE id = $1";

#[utoipa::path(get, path = "/categories", tag = "products",
    responses((status = 200, body = Vec<Category>), (status = "4XX", body = ErrorBody)))]
async fn list_categories(State(state): State<AppState>, s: Session) -> ApiResult<Json<Vec<Category>>> {
    s.require("products.read")?;
    let mut tx = s.tx(&state).await?;
    let rows = sqlx::query("SELECT id, name, parent_id FROM categories ORDER BY lower(name), id")
        .try_map(|r| from_row!(r => Category { id, name, parent_id }))
        .fetch_all(&mut *tx)
        .await?;
    Ok(Json(rows))
}

#[utoipa::path(post, path = "/categories", tag = "products", request_body = CategoryInput,
    responses((status = 201, body = Category), (status = "4XX", body = ErrorBody)))]
async fn create_category(
    State(state): State<AppState>,
    s: Session,
    Json(b): Json<CategoryInput>,
) -> ApiResult<(StatusCode, Json<Category>)> {
    s.require("products.write")?;
    Validator::new().text("name", &b.name, 100).finish()?;
    let mut tx = s.tx(&state).await?;
    must_exist(&mut tx, PARENT, b.parent_id, "parent category").await?;
    let c = Category { id: Uuid::now_v7(), name: b.name.trim().into(), parent_id: b.parent_id };
    sqlx::query("INSERT INTO categories (id, organization_id, name, parent_id) VALUES ($1,$2,$3,$4)")
        .bind(c.id)
        .bind(s.org_id)
        .bind(&c.name)
        .bind(c.parent_id)
        .execute(&mut *tx)
        .await
        .map_err(duplicate(DUPLICATE))?;
    audit::record(&mut tx, &s, "category.created", "category", c.id, json!({"name": c.name})).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(c)))
}

#[utoipa::path(put, path = "/categories/{id}", tag = "products", params(("id" = Uuid, Path)),
    request_body = CategoryInput,
    responses((status = 200, body = Category), (status = "4XX", body = ErrorBody)))]
async fn update_category(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
    Json(b): Json<CategoryInput>,
) -> ApiResult<Json<Category>> {
    s.require("products.write")?;
    Validator::new().text("name", &b.name, 100).finish()?;
    let mut tx = s.tx(&state).await?;
    // Two concurrent moves could otherwise form a loop that neither of them sees.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('categories:' || app_current_org(), 0))")
        .execute(&mut *tx)
        .await?;
    must_exist(&mut tx, PARENT, Some(id), "category").await?;
    must_exist(&mut tx, PARENT, b.parent_id, "parent category").await?;
    let loops: bool = sqlx::query_scalar(
        "WITH RECURSIVE up AS (
           SELECT id, parent_id FROM categories WHERE id = $1
           UNION SELECT c.id, c.parent_id FROM categories c JOIN up ON c.id = up.parent_id)
         SELECT EXISTS (SELECT 1 FROM up WHERE id = $2)",
    )
    .bind(b.parent_id)
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if loops {
        return Err(ApiError::field("parent_id", "a category cannot be inside itself"));
    }
    let c = Category { id, name: b.name.trim().into(), parent_id: b.parent_id };
    sqlx::query("UPDATE categories SET name=$2, parent_id=$3 WHERE id=$1")
        .bind(id)
        .bind(&c.name)
        .bind(c.parent_id)
        .execute(&mut *tx)
        .await
        .map_err(duplicate(DUPLICATE))?;
    audit::record(&mut tx, &s, "category.updated", "category", id, json!({"name": c.name})).await?;
    tx.commit().await?;
    Ok(Json(c))
}
