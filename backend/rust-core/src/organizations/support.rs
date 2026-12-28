//! Query helpers shared by the master-data modules.
use serde::de::{Deserialize, IntoDeserializer, value::Error as ValueError};
use sqlx::{Row, postgres::PgRow};
use uuid::Uuid;

use crate::{
    db::Tx,
    error::{ApiError, ApiResult},
};

/// Builds a contract type from a row: listed fields come from columns of the same name.
/// The row is consumed, so read values for `with` fields beforehand.
macro_rules! from_row {
    ($r:expr => $t:path { $($f:ident),* $(,)? } $(with { $($g:ident: $v:expr),* $(,)? })?) => {{
        #[allow(unused_imports)]
        use sqlx::Row as _;
        type Out = $t;
        let row: sqlx::postgres::PgRow = $r;
        Ok::<_, sqlx::Error>(Out { $($f: row.try_get(stringify!($f))?,)* $($($g: $v,)*)? })
    }};
}

/// Runs a count and a page query over the same `FROM ... WHERE` and binds. `$order` must end with
/// `LIMIT $n OFFSET $n+1`, the two placeholders after the listed binds.
macro_rules! paged {
    ($tx:expr, $list:expr, $select:literal, $from:literal, $order:literal, [$($b:expr),* $(,)?], $map:expr) => {{
        let list: &businessos_contracts::common::ListQuery = &$list;
        let total: i64 = sqlx::query_scalar(concat!("SELECT count(*) ", $from))
            $(.bind($b))*
            .fetch_one(&mut *$tx)
            .await?;
        let items = sqlx::query(concat!($select, " ", $from, " ", $order))
            $(.bind($b))*
            .bind(list.per_page())
            .bind(list.offset())
            .try_map($map)
            .fetch_all(&mut *$tx)
            .await?;
        businessos_contracts::common::Page { items, total, page: list.page(), per_page: list.per_page() }
    }};
}
pub(crate) use {from_row, paged};

pub(crate) fn parse_enum<T: for<'de> Deserialize<'de>>(v: &str) -> sqlx::Result<T> {
    let d: serde::de::value::StrDeserializer<'_, ValueError> = v.into_deserializer();
    T::deserialize(d).map_err(|e| sqlx::Error::Decode(e.into()))
}

pub(crate) fn enum_col<T: for<'de> Deserialize<'de>>(r: &PgRow, col: &str) -> sqlx::Result<T> {
    parse_enum(&r.try_get::<String, _>(col)?)
}

/// `sql` selects something by `$1`; no row means 404.
pub(crate) async fn must_exist(
    tx: &mut Tx,
    sql: &'static str,
    id: Option<Uuid>,
    what: &'static str,
) -> ApiResult<()> {
    let Some(id) = id else { return Ok(()) };
    match sqlx::query(sql).bind(id).fetch_optional(&mut **tx).await? {
        Some(_) => Ok(()),
        None => Err(ApiError::NotFound(what)),
    }
}

/// Readable message for a unique violation, picked by a fragment of the constraint name.
pub(crate) fn duplicate(
    messages: &'static [(&'static str, &'static str)],
) -> impl Fn(sqlx::Error) -> ApiError {
    move |e| {
        let unique = e.as_database_error().filter(|d| d.is_unique_violation());
        let name = unique.and_then(|d| d.constraint()).unwrap_or("");
        match messages.iter().find(|(part, _)| !name.is_empty() && name.contains(part)) {
            Some((_, message)) => ApiError::conflict("DUPLICATE", *message),
            None => e.into(),
        }
    }
}

pub(crate) fn check_version(given: Option<i32>, current: i32) -> ApiResult<()> {
    match given {
        None => Err(ApiError::field("version", "is required")),
        Some(v) if v == current => Ok(()),
        Some(_) => {
            Err(ApiError::conflict("VERSION_CONFLICT", "changed by someone else; reload and try again"))
        }
    }
}

#[derive(Debug, Clone, Copy, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct DateRange {
    /// First day, inclusive, in the organization's timezone.
    pub from: Option<chrono::NaiveDate>,
    /// Last day, inclusive.
    pub to: Option<chrono::NaiveDate>,
}
