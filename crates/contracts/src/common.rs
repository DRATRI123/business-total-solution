use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub total: i64,
    pub page: i64,
    pub per_page: i64,
}

/// Common list query. `page` starts at 1; `per_page` is clamped to 1..=200 (default 50).
#[derive(Debug, Clone, Default, Serialize, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    pub q: Option<String>,
    pub page: Option<i64>,
    pub per_page: Option<i64>,
}

impl ListQuery {
    pub fn page(&self) -> i64 {
        self.page.unwrap_or(1).clamp(1, 1_000_000)
    }
    pub fn per_page(&self) -> i64 {
        self.per_page.unwrap_or(50).clamp(1, 200)
    }
    pub fn offset(&self) -> i64 {
        (self.page() - 1) * self.per_page()
    }
    /// `%term%` with LIKE wildcards escaped, or `%` when no search was given.
    pub fn pattern(&self) -> String {
        match self.q.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
            None => "%".into(),
            Some(q) => {
                format!("%{}%", q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))
            }
        }
    }
}

dto! {
    /// Every non-2xx response has this body.
    pub struct ErrorBody { pub error: ErrorDetail }
    pub struct ErrorDetail {
        /// Stable machine-readable code, see docs/contracts/README.md.
        pub code: String,
        pub message: String,
        /// Field name -> problem, for VALIDATION_FAILED.
        #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
        pub fields: std::collections::BTreeMap<String, String>,
    }
    pub struct Created { pub id: uuid::Uuid }
}
