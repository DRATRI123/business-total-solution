//! The web app and the API on one address, as the Caddyfile does on a server.

use std::path::Path;

use axum::{
    Json, Router,
    body::Body,
    extract::Request,
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::any,
};
use serde_json::json;
use tower_http::{
    services::{ServeDir, ServeFile},
    set_header::SetResponseHeaderLayer,
};

const CSP: &str = "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; \
    font-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

pub fn router(api: Router, web: &Path) -> Router {
    let set = |name, value| SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value));
    let files = ServeDir::new(web).fallback(ServeFile::new(web.join("index.html")));
    let web = Router::new()
        .fallback_service(files)
        .layer(set(header::CONTENT_SECURITY_POLICY, CSP))
        .layer(set(header::CACHE_CONTROL, "no-cache"))
        .layer(set(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(set(header::X_FRAME_OPTIONS, "DENY"))
        .layer(set(header::REFERRER_POLICY, "strict-origin-when-cross-origin"));
    let api = api.into_service::<Body>();
    Router::new()
        .route_service("/api/v1/{*rest}", api.clone())
        .route_service("/health", api)
        .route("/api/{*rest}", any(no_marketing))
        .fallback_service(web)
        .layer(middleware::from_fn(only_local_names))
}

/// Not a 5xx: the web app would repeat the question before it shows the message.
async fn no_marketing() -> Response {
    let message = "Marketing is not part of the single-computer version. It needs the server installation.";
    let body = json!({"error": {"code": "NOT_AVAILABLE", "message": message, "fields": {}}});
    (StatusCode::NOT_FOUND, Json(body)).into_response()
}

/// A web site could point its own name at 127.0.0.1 and then talk to us from the user's browser.
async fn only_local_names(request: Request, next: Next) -> Response {
    let host = request.headers().get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or_default();
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    if name.eq_ignore_ascii_case("localhost") || name == "127.0.0.1" {
        next.run(request).await
    } else {
        (StatusCode::MISDIRECTED_REQUEST, "This program answers only on this computer.").into_response()
    }
}
