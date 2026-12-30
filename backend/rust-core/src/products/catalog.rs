use axum::extract::State;
use businessos_contracts::catalog::CatalogItem;
use serde::Deserialize;
use utoipa::IntoParams;

use crate::{
    kernel::validate::clean,
    organizations::support::{from_row, paged},
    prelude::*,
};

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(list_catalog))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct CatalogFilter {
    /// Exact match, for scanners.
    barcode: Option<String>,
}

/// Sellable variants by name. `q` matches name, brand, SKU or barcode.
#[utoipa::path(get, path = "/catalog", tag = "products", params(ListQuery, CatalogFilter),
    responses((status = 200, body = Page<CatalogItem>), (status = "4XX", body = ErrorBody)))]
async fn list_catalog(
    State(state): State<AppState>,
    s: Session,
    Query(l): Query<ListQuery>,
    Query(f): Query<CatalogFilter>,
) -> ApiResult<Json<Page<CatalogItem>>> {
    s.require("products.read")?;
    let (pattern, barcode) = (l.pattern(), clean(f.barcode));
    let mut tx = s.tx(&state).await?;
    let page = paged!(
        tx,
        l,
        "SELECT v.id AS variant_id, p.id AS product_id, v.sku, v.barcode, trim(p.name || ' ' || v.name) AS name, p.brand,
                p.category_id, p.hsn_code, p.gst_rate, p.unit, p.track_batches, v.mrp, v.sale_price,
                v.sale_price_includes_tax, true AS is_active",
        "FROM product_variants v JOIN products p ON p.organization_id = v.organization_id AND p.id = v.product_id
         WHERE v.is_active AND p.is_active AND ($1::text IS NULL OR v.barcode = $1)
           AND (p.name || ' ' || v.name ILIKE $2 OR p.brand ILIKE $2 OR v.sku ILIKE $2 OR v.barcode ILIKE $2)",
        "ORDER BY lower(p.name), lower(v.name), v.id LIMIT $3 OFFSET $4",
        [&barcode, &pattern],
        |r| from_row!(r => CatalogItem {
            variant_id, product_id, sku, barcode, name, brand, category_id, hsn_code, gst_rate, unit, track_batches,
            mrp, sale_price, sale_price_includes_tax, is_active
        })
    );
    Ok(Json(page))
}
