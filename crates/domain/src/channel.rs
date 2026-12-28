use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    Retail,
    Wholesale,
    Distributor,
    Dealer,
    Mr,
    FieldSales,
    Direct,
    Ecommerce,
    Marketplace,
    CustomerPortal,
    DistributorPortal,
    Pos,
    Phone,
    Whatsapp,
}

impl Channel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Retail => "retail",
            Self::Wholesale => "wholesale",
            Self::Distributor => "distributor",
            Self::Dealer => "dealer",
            Self::Mr => "mr",
            Self::FieldSales => "field_sales",
            Self::Direct => "direct",
            Self::Ecommerce => "ecommerce",
            Self::Marketplace => "marketplace",
            Self::CustomerPortal => "customer_portal",
            Self::DistributorPortal => "distributor_portal",
            Self::Pos => "pos",
            Self::Phone => "phone",
            Self::Whatsapp => "whatsapp",
        }
    }
}
