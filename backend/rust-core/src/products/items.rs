use std::collections::HashMap;

use axum::{extract::State, http::StatusCode};
use businessos_contracts::catalog::{Product, ProductInput, Variant, VariantInput};
use serde::Deserialize;
use serde_json::json;
use sqlx::Row;
use utoipa::IntoParams;

use crate::{
    kernel::validate::clean,
    organizations::support::{check_version, duplicate, from_row, must_exist, paged},
    prelude::*,
};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_products, create_product))
        .routes(routes!(get_product, update_product))
}

const MAX_VARIANTS: usize = 200;
const DUPLICATE: &[(&str, &str)] =
    &[("sku", "this SKU is already in use"), ("barcode", "this barcode is already in use")];

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct ProductFilter {
    category_id: Option<Uuid>,
    active: Option<bool>,
}

fn product_row(r: sqlx::postgres::PgRow) -> sqlx::Result<Product> {
    from_row!(r => Product {
        id, category_id, category_name, name, brand, description, hsn_code, gst_rate, unit, track_batches, is_active,
        version, updated_at
    } with { variants: vec![] })
}

/// Attaches variants with their stock to a page of products in one query.
async fn attach_variants(tx: &mut Tx, s: &Session, products: &mut [Product]) -> ApiResult<()> {
    let ids: Vec<Uuid> = products.iter().map(|p| p.id).collect();
    let rows = sqlx::query(
        "SELECT v.product_id, v.id, v.sku, v.barcode, v.name, v.mrp, v.sale_price, v.sale_price_includes_tax,
                CASE WHEN $2 THEN v.purchase_price ELSE 0 END AS purchase_price, v.reorder_level, v.is_active,
                coalesce(b.on_hand, 0) AS on_hand, coalesce(b.available, 0) AS available
         FROM product_variants v
         LEFT JOIN LATERAL (SELECT sum(on_hand) AS on_hand, sum(on_hand - reserved) AS available
                            FROM stock_balances WHERE organization_id = v.organization_id AND variant_id = v.id) b ON true
         WHERE v.product_id = ANY($1) ORDER BY v.created_at, v.id",
    )
    .bind(&ids)
    .bind(s.can("purchases.read"))
    .try_map(|r| {
        let product: Uuid = r.try_get("product_id")?;
        let v = from_row!(r => Variant {
            id, sku, barcode, name, mrp, sale_price, sale_price_includes_tax, purchase_price, reorder_level, is_active,
            on_hand, available
        })?;
        Ok((product, v))
    })
    .fetch_all(&mut **tx)
    .await?;
    let mut by_product: HashMap<Uuid, Vec<Variant>> = HashMap::new();
    for (product, v) in rows {
        by_product.entry(product).or_default().push(v);
    }
    for p in products {
        p.variants = by_product.remove(&p.id).unwrap_or_default();
    }
    Ok(())
}

async fn load(tx: &mut Tx, s: &Session, id: Uuid) -> ApiResult<Product> {
    let product = sqlx::query(
        "SELECT p.*, c.name AS category_name FROM products p
         LEFT JOIN categories c ON c.organization_id = p.organization_id AND c.id = p.category_id WHERE p.id = $1",
    )
    .bind(id)
    .try_map(product_row)
    .fetch_optional(&mut **tx)
    .await?;
    let mut one = [product.ok_or(ApiError::NotFound("product"))?];
    attach_variants(tx, s, &mut one).await?;
    let [p] = one;
    Ok(p)
}

/// `q` matches name, brand, SKU or barcode.
#[utoipa::path(get, path = "/products", tag = "products", params(ListQuery, ProductFilter),
    responses((status = 200, body = Page<Product>), (status = "4XX", body = ErrorBody)))]
async fn list_products(
    State(state): State<AppState>,
    s: Session,
    Query(l): Query<ListQuery>,
    Query(f): Query<ProductFilter>,
) -> ApiResult<Json<Page<Product>>> {
    s.require("products.read")?;
    let mut tx = s.tx(&state).await?;
    let pattern = l.pattern();
    let mut page = paged!(
        tx,
        l,
        "SELECT p.*, c.name AS category_name",
        "FROM products p LEFT JOIN categories c ON c.organization_id = p.organization_id AND c.id = p.category_id
         WHERE ($1::uuid IS NULL OR p.category_id = $1) AND ($2::boolean IS NULL OR p.is_active = $2)
           AND (p.name ILIKE $3 OR p.brand ILIKE $3 OR EXISTS (
             SELECT 1 FROM product_variants v WHERE v.organization_id = p.organization_id AND v.product_id = p.id
               AND (v.sku ILIKE $3 OR v.barcode ILIKE $3)))",
        "ORDER BY p.created_at DESC, p.id DESC LIMIT $4 OFFSET $5",
        [f.category_id, f.active, &pattern],
        product_row
    );
    attach_variants(&mut tx, &s, &mut page.items).await?;
    Ok(Json(page))
}

#[utoipa::path(get, path = "/products/{id}", tag = "products", params(("id" = Uuid, Path)),
    responses((status = 200, body = Product), (status = "4XX", body = ErrorBody)))]
async fn get_product(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Product>> {
    s.require("products.read")?;
    let mut tx = s.tx(&state).await?;
    Ok(Json(load(&mut tx, &s, id).await?))
}

fn decimals(v: Decimal, scale: u32) -> bool {
    v >= Decimal::ZERO && v.normalize().scale() <= scale && v < Decimal::from(10_000_000_000i64)
}

fn validate(mut b: ProductInput) -> ApiResult<ProductInput> {
    const PRICE: &str = "must be a non-negative price with at most 4 decimals";
    b.name = b.name.trim().to_owned();
    b.unit = b.unit.trim().to_owned();
    b.brand = clean(b.brand);
    b.description = clean(b.description);
    b.hsn_code = clean(b.hsn_code);
    let mut v = Validator::new();
    v.text("name", &b.name, 200)
        .text("unit", &b.unit, 20)
        .check(b.brand.as_ref().is_none_or(|x| x.chars().count() <= 100), "brand", "is too long")
        .check(b.description.as_ref().is_none_or(|x| x.chars().count() <= 5000), "description", "is too long")
        .check(
            b.hsn_code
                .as_ref()
                .is_none_or(|h| (4..=8).contains(&h.len()) && h.bytes().all(|c| c.is_ascii_digit())),
            "hsn_code",
            "must be 4 to 8 digits",
        )
        .check(
            b.gst_rate <= Decimal::ONE_HUNDRED && decimals(b.gst_rate, 3),
            "gst_rate",
            "must be between 0 and 100 with at most 3 decimals",
        )
        .check(b.variants.len() <= MAX_VARIANTS, "variants", "are too many");
    for (i, x) in b.variants.iter_mut().enumerate() {
        x.sku = x.sku.trim().to_owned();
        x.name = x.name.trim().to_owned();
        x.barcode = clean(x.barcode.take());
        let f = |name: &str| format!("variants[{i}].{name}");
        v.text(f("sku"), &x.sku, 64)
            .check(x.name.chars().count() <= 100, f("name"), "is too long")
            .check(x.barcode.as_ref().is_none_or(|c| c.chars().count() <= 64), f("barcode"), "is too long")
            .money(f("mrp"), x.mrp.unwrap_or_default())
            .check(decimals(x.sale_price, 4), f("sale_price"), PRICE)
            .check(decimals(x.purchase_price, 4), f("purchase_price"), PRICE)
            .check(
                decimals(x.reorder_level, 3),
                f("reorder_level"),
                "must be a quantity with at most 3 decimals",
            );
    }
    v.finish()?;
    Ok(b)
}

async fn insert_variant(tx: &mut Tx, s: &Session, product: Uuid, v: &VariantInput) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO product_variants (id, organization_id, product_id, sku, barcode, name, mrp, sale_price,
           sale_price_includes_tax, purchase_price, reorder_level, is_active)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)",
    )
    .bind(Uuid::now_v7())
    .bind(s.org_id)
    .bind(product)
    .bind(&v.sku)
    .bind(&v.barcode)
    .bind(&v.name)
    .bind(v.mrp)
    .bind(v.sale_price)
    .bind(v.sale_price_includes_tax)
    .bind(v.purchase_price)
    .bind(v.reorder_level)
    .bind(v.is_active)
    .execute(&mut **tx)
    .await
    .map_err(duplicate(DUPLICATE))?;
    Ok(())
}

const CATEGORY: &str = "SELECT 1 FROM categories WHERE id = $1";

/// Audit details; costs are left out because audit readers may not be allowed to see them.
fn details(p: &Product) -> serde_json::Value {
    let prices: Vec<_> =
        p.variants.iter().map(|v| json!({"sku": v.sku, "sale_price": v.sale_price})).collect();
    json!({"name": p.name, "gst_rate": p.gst_rate, "is_active": p.is_active, "prices": prices})
}

#[utoipa::path(post, path = "/products", tag = "products", request_body = ProductInput,
    responses((status = 201, body = Product), (status = "4XX", body = ErrorBody)))]
async fn create_product(
    State(state): State<AppState>,
    s: Session,
    Json(b): Json<ProductInput>,
) -> ApiResult<(StatusCode, Json<Product>)> {
    s.require("products.write")?;
    let b = validate(b)?;
    if b.variants.is_empty() {
        return Err(ApiError::field("variants", "at least one is required"));
    }
    if let Some(i) = b.variants.iter().position(|v| v.id.is_some()) {
        return Err(ApiError::field(format!("variants[{i}].id"), "must be empty for a new product"));
    }
    let mut tx = s.tx(&state).await?;
    must_exist(&mut tx, CATEGORY, b.category_id, "category").await?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO products (id, organization_id, category_id, name, brand, description, hsn_code, gst_rate, unit,
           track_batches, is_active) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
    )
    .bind(id)
    .bind(s.org_id)
    .bind(b.category_id)
    .bind(&b.name)
    .bind(&b.brand)
    .bind(&b.description)
    .bind(&b.hsn_code)
    .bind(b.gst_rate)
    .bind(&b.unit)
    .bind(b.track_batches)
    .bind(b.is_active)
    .execute(&mut *tx)
    .await?;
    for v in &b.variants {
        insert_variant(&mut tx, &s, id, v).await?;
    }
    let out = load(&mut tx, &s, id).await?;
    audit::record(&mut tx, &s, "product.created", "product", id, details(&out)).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(out)))
}

/// Variants with an id are updated, those without are added, omitted ones stay as they are.
#[utoipa::path(put, path = "/products/{id}", tag = "products", params(("id" = Uuid, Path)),
    request_body = ProductInput,
    responses((status = 200, body = Product), (status = "4XX", body = ErrorBody)))]
async fn update_product(
    State(state): State<AppState>,
    s: Session,
    Path(id): Path<Uuid>,
    Json(b): Json<ProductInput>,
) -> ApiResult<Json<Product>> {
    s.require("products.write")?;
    let b = validate(b)?;
    let mut tx = s.tx(&state).await?;
    let current: Option<(i32, bool)> =
        sqlx::query_as("SELECT version, track_batches FROM products WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let (version, track_batches) = current.ok_or(ApiError::NotFound("product"))?;
    check_version(b.version, version)?;
    must_exist(&mut tx, CATEGORY, b.category_id, "category").await?;
    if track_batches != b.track_batches {
        let moved: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM stock_movements m JOIN product_variants v
               ON v.organization_id = m.organization_id AND v.id = m.variant_id WHERE v.product_id = $1)",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if moved {
            return Err(ApiError::conflict(
                "INVALID_STATE",
                "batch tracking cannot change once the product has stock movements",
            ));
        }
    }
    sqlx::query(
        "UPDATE products SET category_id=$2, name=$3, brand=$4, description=$5, hsn_code=$6, gst_rate=$7, unit=$8,
           track_batches=$9, is_active=$10, version=version+1 WHERE id=$1",
    )
    .bind(id)
    .bind(b.category_id)
    .bind(&b.name)
    .bind(&b.brand)
    .bind(&b.description)
    .bind(&b.hsn_code)
    .bind(b.gst_rate)
    .bind(&b.unit)
    .bind(b.track_batches)
    .bind(b.is_active)
    .execute(&mut *tx)
    .await?;
    // Users who cannot see costs send back the zeros they were shown.
    let may_set_cost = s.can("purchases.read");
    for v in &b.variants {
        let Some(variant) = v.id else {
            insert_variant(&mut tx, &s, id, v).await?;
            continue;
        };
        let n = sqlx::query(
            "UPDATE product_variants SET sku=$3, barcode=$4, name=$5, mrp=$6, sale_price=$7, sale_price_includes_tax=$8,
               purchase_price=CASE WHEN $9 THEN $10 ELSE purchase_price END, reorder_level=$11, is_active=$12
             WHERE id=$1 AND product_id=$2",
        )
        .bind(variant)
        .bind(id)
        .bind(&v.sku)
        .bind(&v.barcode)
        .bind(&v.name)
        .bind(v.mrp)
        .bind(v.sale_price)
        .bind(v.sale_price_includes_tax)
        .bind(may_set_cost)
        .bind(v.purchase_price)
        .bind(v.reorder_level)
        .bind(v.is_active)
        .execute(&mut *tx)
        .await
        .map_err(duplicate(DUPLICATE))?;
        if n.rows_affected() == 0 {
            return Err(ApiError::NotFound("variant"));
        }
    }
    let out = load(&mut tx, &s, id).await?;
    audit::record(&mut tx, &s, "product.updated", "product", id, details(&out)).await?;
    tx.commit().await?;
    Ok(Json(out))
}
