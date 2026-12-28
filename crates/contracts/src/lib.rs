//! Wire contract: every request and response body of the BusinessOS API.
//! The server, the offline clients and (through OpenAPI) the TypeScript apps all use these.
//! Change only through docs/contracts/README.md.

macro_rules! dto {
    ($($(#[$m:meta])* pub struct $n:ident { $($body:tt)* })*) => {$(
        $(#[$m])*
        #[derive(Debug, Clone, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
        pub struct $n { $($body)* }
    )*};
}
// `$s:tt`, not `literal`: utoipa silently ignores a serde rename whose value arrives as a captured literal.
macro_rules! text_enum {
    ($($(#[$m:meta])* pub enum $n:ident { $($v:ident = $s:tt),* $(,)? })*) => {$(
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
        pub enum $n { $(#[serde(rename = $s)] $v),* }
        impl $n {
            pub const ALL: &'static [$n] = &[$($n::$v),*];
            pub fn as_str(self) -> &'static str { match self { $($n::$v => $s),* } }
        }
        impl std::str::FromStr for $n {
            type Err = String;
            fn from_str(s: &str) -> Result<Self, String> {
                match s { $($s => Ok($n::$v),)* _ => Err(format!("unknown {}: {s}", stringify!($n))) }
            }
        }
    )*};
}

pub mod auth;
pub mod catalog;
pub mod common;
pub mod finance;
pub mod inventory;
pub mod parties;
pub mod permissions;
pub mod purchasing;
pub mod reports;
pub mod sales;
pub mod sync;

pub use businessos_domain::{channel::Channel, pricing::PriceSource};

#[cfg(test)]
mod tests {
    use utoipa::PartialSchema;

    /// The exported specification must list the values that are really sent.
    #[test]
    fn enum_schemas_use_wire_values() {
        macro_rules! check { ($($t:path),* $(,)?) => {$({
            let schema = serde_json::to_value(<$t>::schema()).unwrap();
            let sent: Vec<_> = <$t>::ALL.iter().map(|v| serde_json::to_value(v).unwrap()).collect();
            let names: Vec<_> = <$t>::ALL.iter().map(|v| v.as_str()).collect();
            assert_eq!(schema["enum"], serde_json::json!(sent), stringify!($t));
            assert_eq!(sent, names, stringify!($t));
        })*}; }
        check!(
            crate::parties::CustomerType,
            crate::parties::PartyStatus,
            crate::inventory::MovementKind,
            crate::purchasing::PurchaseOrderStatus,
            crate::sales::OrderStatus,
            crate::sales::InvoicePaymentStatus,
            crate::finance::PaymentMethod,
            crate::finance::PaymentDirection,
            crate::sync::MutationKind,
            crate::sync::MutationStatus,
            crate::sync::SyncEntity,
        );
    }
}
