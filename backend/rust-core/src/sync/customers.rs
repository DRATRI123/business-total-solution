//! Customers created offline.
use businessos_contracts::{
    parties::{CustomerType, PartyStatus},
    sync::NewCustomer,
};
use serde_json::json;

use crate::{kernel::validate::clean, prelude::*, sales::support::check_optional};

/// Returns the customer code. Credit terms, price list and status are only taken from callers
/// with `orders.override_credit`; for others they are ignored, not refused, as the customer
/// was already created on the device.
pub(super) async fn create(tx: &mut Tx, s: &Session, input: &NewCustomer) -> ApiResult<String> {
    s.require("customers.write")?;
    let c = input.customer.clone();
    let code = clean(c.code);
    let gstin = clean(c.gstin).map(|g| g.to_uppercase());
    let (email, phone) = (clean(c.email).map(|e| e.to_lowercase()), clean(c.phone));
    let (contact, licence) = (clean(c.contact_person), clean(c.drug_license_no));
    let (billing, shipping) = (clean(c.billing_address), clean(c.shipping_address));
    let mut v = Validator::new();
    v.text("name", &c.name, 200)
        .state_code("state_code", &c.state_code)
        .gstin("gstin", gstin.as_deref(), &c.state_code)
        .email("email", email.as_deref())
        .phone("phone", phone.as_deref());
    check_optional(&mut v, "code", code.as_deref(), 40);
    check_optional(&mut v, "contact_person", contact.as_deref(), 200);
    check_optional(&mut v, "drug_license_no", licence.as_deref(), 100);
    check_optional(&mut v, "billing_address", billing.as_deref(), 1000);
    check_optional(&mut v, "shipping_address", shipping.as_deref(), 1000);

    let trusted = s.can("orders.override_credit");
    let needs_approval = matches!(c.customer_type, CustomerType::Distributor | CustomerType::Dealer);
    let default_status =
        if needs_approval && !trusted { PartyStatus::Pending } else { PartyStatus::Approved };
    let (limit, days, price_list, status) = if trusted {
        if let Some(limit) = c.credit_limit {
            v.money("credit_limit", limit);
        }
        v.check((0..=365).contains(&c.credit_days), "credit_days", "must be between 0 and 365");
        (c.credit_limit, c.credit_days, c.price_list_id, c.status.unwrap_or(default_status))
    } else {
        (Some(Decimal::ZERO), 0, None, default_status)
    };
    v.finish()?;

    for _ in 0..5 {
        let candidate = match &code {
            Some(code) => code.clone(),
            None => {
                let n: i64 = sqlx::query_scalar(
                    "SELECT coalesce(max(substring(code FROM '^C([0-9]{5,12})$')::bigint), 0) + 1 FROM parties WHERE kind = 'customer'",
                )
                .fetch_one(&mut **tx)
                .await?;
                format!("C{n:05}")
            }
        };
        let done = sqlx::query(
            "INSERT INTO parties (id, organization_id, kind, customer_type, code, name, contact_person, phone, email, gstin, drug_license_no,
               state_code, billing_address, shipping_address, credit_limit, credit_days, price_list_id, territory_id, status,
               email_opt_in, sms_opt_in, whatsapp_opt_in, created_by)
             VALUES ($1,$2,'customer',$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20,$21,$22)
             ON CONFLICT (organization_id, kind, code) DO NOTHING",
        )
        .bind(input.id)
        .bind(s.org_id)
        .bind(c.customer_type.as_str())
        .bind(&candidate)
        .bind(c.name.trim())
        .bind(&contact)
        .bind(&phone)
        .bind(&email)
        .bind(&gstin)
        .bind(&licence)
        .bind(&c.state_code)
        .bind(&billing)
        .bind(&shipping)
        .bind(limit)
        .bind(days)
        .bind(price_list)
        .bind(c.territory_id)
        .bind(status.as_str())
        .bind(c.email_opt_in)
        .bind(c.sms_opt_in)
        .bind(c.whatsapp_opt_in)
        .bind(s.user_id)
        .execute(&mut **tx)
        .await?;
        if done.rows_affected() == 1 {
            let details = json!({"code": candidate, "source": "sync"});
            audit::record(tx, s, "customer.created", "customer", input.id, details).await?;
            return Ok(candidate);
        }
        if code.is_some() {
            return Err(ApiError::conflict(
                "DUPLICATE",
                format!("customer code {candidate} is already used"),
            ));
        }
    }
    Err(ApiError::conflict("RETRY", "could not assign a customer code, please retry"))
}
