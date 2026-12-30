//! The web app and the API on one address, as the Caddyfile does on a server.

use std::{path::Path, sync::Arc};

use axum::{
    Json, Router,
    extract::{Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use serde_json::json;
use tokio::sync::Mutex;
use tower::ServiceExt;
use tower_http::{
    services::{ServeDir, ServeFile},
    set_header::SetResponseHeaderLayer,
};

const CSP: &str = "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; \
    font-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

/// `open`: there is no business yet, so one may register.
pub fn router(api: Router, web: &Path, open: bool) -> Router {
    let api = api.layer(middleware::from_fn_with_state(Arc::new(Mutex::new(open)), one_business));
    let set = |name, value| SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value));
    let files = ServeDir::new(web).fallback(ServeFile::new(web.join("index.html")));
    let web = Router::new()
        .fallback_service(files)
        .layer(set(header::CONTENT_SECURITY_POLICY, CSP))
        .layer(set(header::CACHE_CONTROL, "no-cache"))
        .layer(set(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(set(header::X_FRAME_OPTIONS, "DENY"))
        .layer(set(header::REFERRER_POLICY, "strict-origin-when-cross-origin"));
    // Not as routes: their wildcard would count as one more path parameter in the API's handlers.
    let parts = Parts { api, web };
    Router::new().fallback(dispatch).with_state(parts).layer(middleware::from_fn(only_local_names))
}

#[derive(Clone)]
struct Parts {
    api: Router,
    web: Router,
}

async fn dispatch(State(parts): State<Parts>, request: Request) -> Response {
    let path = request.uri().path();
    let to = if path.starts_with("/api/v1/") || path == "/health" {
        parts.api
    } else if path.starts_with("/api/") {
        return no_marketing();
    } else {
        parts.web
    };
    to.oneshot(request).await.into_response()
}

/// The server decides about sign-up when it starts; here it ends with the first business.
async fn one_business(State(open): State<Arc<Mutex<bool>>>, request: Request, next: Next) -> Response {
    if request.method() != Method::POST || request.uri().path() != "/api/v1/auth/register" {
        return next.run(request).await;
    }
    let mut open = open.lock().await;
    if !*open {
        let body = json!({"error": {"code": "FORBIDDEN", "message": "There is already a business on this computer. Sign in.", "fields": {}}});
        return (StatusCode::FORBIDDEN, Json(body)).into_response();
    }
    let response = next.run(request).await;
    *open = !response.status().is_success();
    response
}

/// Not a 5xx: the web app would repeat the question before it shows the message.
fn no_marketing() -> Response {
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
