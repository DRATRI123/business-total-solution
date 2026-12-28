use chrono::{DateTime, Utc};
use uuid::Uuid;

dto! {
    pub struct RegisterOrganizationRequest {
        pub organization_name: String,
        /// Two-digit GST state code, e.g. "24" for Gujarat.
        pub state_code: String,
        pub gstin: Option<String>,
        pub full_name: String,
        pub email: String,
        /// At least 10 characters.
        pub password: String,
    }
    pub struct LoginRequest { pub email: String, pub password: String }
    pub struct RefreshRequest {
        /// Native clients only; browsers use the HttpOnly cookie.
        pub refresh_token: Option<String>,
    }
    pub struct SessionResponse {
        pub access_token: String,
        pub expires_at: DateTime<Utc>,
        /// Only returned when the request carried `X-Client-Type: native`.
        pub refresh_token: Option<String>,
        pub me: Me,
    }
    pub struct Me {
        pub user: User,
        pub organization: Organization,
        /// `*` means everything.
        pub permissions: Vec<String>,
    }
    pub struct Organization {
        pub id: Uuid,
        pub name: String,
        pub legal_name: Option<String>,
        pub gstin: Option<String>,
        pub state_code: String,
        pub address: Option<String>,
        pub phone: Option<String>,
        pub email: Option<String>,
        pub currency: String,
        pub timezone: String,
    }
    pub struct OrganizationInput {
        pub name: String,
        pub legal_name: Option<String>,
        pub gstin: Option<String>,
        pub state_code: String,
        pub address: Option<String>,
        pub phone: Option<String>,
        pub email: Option<String>,
    }
    pub struct User {
        pub id: Uuid,
        pub email: String,
        pub full_name: String,
        pub phone: Option<String>,
        pub role_id: Uuid,
        pub role_name: String,
        pub territory_id: Option<Uuid>,
        pub is_active: bool,
        pub last_login_at: Option<DateTime<Utc>>,
    }
    pub struct CreateUserRequest {
        pub email: String,
        pub full_name: String,
        pub phone: Option<String>,
        pub password: String,
        pub role_id: Uuid,
        pub territory_id: Option<Uuid>,
    }
    pub struct UpdateUserRequest {
        pub full_name: String,
        pub phone: Option<String>,
        pub role_id: Uuid,
        pub territory_id: Option<Uuid>,
        pub is_active: bool,
        /// Sets a new password and revokes the user's sessions when present.
        pub password: Option<String>,
    }
    pub struct Role { pub id: Uuid, pub name: String, pub is_system: bool, pub permissions: Vec<String> }
    pub struct RoleInput { pub name: String, pub permissions: Vec<String> }
    pub struct AuditEntry {
        pub id: i64,
        pub user_id: Option<Uuid>,
        pub user_name: Option<String>,
        pub action: String,
        pub entity: String,
        pub entity_id: Option<Uuid>,
        #[schema(value_type = Object)]
        pub details: serde_json::Value,
        pub created_at: DateTime<Utc>,
    }
    pub struct Territory { pub id: Uuid, pub name: String, pub parent_id: Option<Uuid> }
    pub struct TerritoryInput { pub name: String, pub parent_id: Option<Uuid> }
}
