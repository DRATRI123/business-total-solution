//! Applies mutations made offline. Every mutation is decided exactly once: the verdict is stored
//! together with its effect, so a client that lost the response can push again.
use std::time::{Duration, Instant};

use axum::extract::State;
use businessos_contracts::{
    finance::PaymentInput,
    sales::{OrderInput, PosSaleInput},
    sync::{
        Mutation, MutationKind, MutationResult, MutationStatus, NewCustomer, PushRequest, PushResponse,
        VisitInput,
    },
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{
    invoicing::pos,
    parties::create_customer_record,
    payments,
    prelude::*,
    sales::{
        self,
        support::{clamp_instant, text_enum},
    },
    visits,
};

const MAX_MUTATIONS: usize = 100;
/// Stops early enough that the verdicts reach the client before the request times out.
const TIME_BUDGET: Duration = Duration::from_secs(15);

struct Applied {
    record_id: Uuid,
    document_no: Option<String>,
    grand_total: Option<Decimal>,
    warnings: Vec<String>,
}

fn parse<T: DeserializeOwned>(payload: &Value) -> ApiResult<T> {
    T::deserialize(payload).map_err(|e| ApiError::invalid(format!("invalid payload: {e}")))
}

fn need_id(id: Option<Uuid>) -> ApiResult<Uuid> {
    id.ok_or_else(|| ApiError::field("id", "is required"))
}

async fn run(tx: &mut Tx, s: &Session, m: &Mutation) -> ApiResult<Applied> {
    let done =
        |record_id, document_no| Applied { record_id, document_no, grand_total: None, warnings: vec![] };
    Ok(match m.kind {
        MutationKind::OrderCreate => {
            let input: OrderInput = parse(&m.payload)?;
            let id = need_id(input.id)?;
            let order = sales::service::create(tx, s, &input).await?;
            Applied { grand_total: Some(order.totals.grand_total), ..done(id, Some(order.order_no)) }
        }
        MutationKind::PosSaleCreate => {
            let input: PosSaleInput = parse(&m.payload)?;
            if input.offline.is_none() {
                return Err(ApiError::field("offline", "is required for a synced bill"));
            }
            let sale = pos::sell(tx, s, &input).await?;
            Applied {
                grand_total: Some(sale.invoice.totals.grand_total),
                warnings: sale.warnings,
                ..done(input.id, Some(sale.invoice.invoice_no))
            }
        }
        MutationKind::PaymentCreate => {
            let input: PaymentInput = parse(&m.payload)?;
            let id = need_id(input.id)?;
            done(id, Some(payments::service::create(tx, s, &input).await?.payment_no))
        }
        MutationKind::VisitCreate => {
            let input: VisitInput = parse(&m.payload)?;
            let id = need_id(input.id)?;
            visits::create(tx, s, &input).await?;
            done(id, None)
        }
        MutationKind::CustomerCreate => {
            let input: NewCustomer = parse(&m.payload)?;
            done(input.id, Some(create_customer_record(tx, s, input.id, input.customer).await?.code))
        }
    })
}

/// Waits for a concurrent push of the same mutation, then returns its verdict if there is one.
async fn stored(tx: &mut Tx, s: &Session, id: Uuid) -> ApiResult<Option<MutationResult>> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("{}:mutation:{id}", s.org_id))
        .execute(&mut **tx)
        .await?;
    #[derive(sqlx::FromRow)]
    struct Row {
        user_id: Uuid,
        status: String,
        error_code: Option<String>,
        error_message: Option<String>,
        result: Option<Value>,
        warnings: Vec<String>,
    }
    let row: Option<Row> = sqlx::query_as(
        "SELECT user_id, status, error_code, error_message, result, warnings FROM sync_mutations WHERE mutation_id = $1",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(r) = row else { return Ok(None) };
    if r.user_id != s.user_id {
        let e = ApiError::conflict("IDEMPOTENCY_MISMATCH", "this mutation id is already in use");
        return Ok(Some(rejection(id, &e)));
    }
    let result = r.result.unwrap_or_default();
    Ok(Some(MutationResult {
        id,
        status: text_enum(&r.status)?,
        record_id: result["record_id"].as_str().and_then(|v| v.parse().ok()),
        document_no: result["document_no"].as_str().map(str::to_owned),
        grand_total: result["grand_total"].as_str().and_then(|v| v.parse().ok()),
        error_code: r.error_code,
        error_message: r.error_message,
        warnings: r.warnings,
    }))
}

fn rejection(id: Uuid, e: &ApiError) -> MutationResult {
    let detail = e.detail();
    MutationResult {
        id,
        status: MutationStatus::Rejected,
        record_id: None,
        document_no: None,
        grand_total: None,
        error_code: Some(detail.code),
        error_message: Some(detail.message.replace('\0', "")),
        warnings: vec![],
    }
}

/// jsonb cannot hold NUL. Without this such a payload could never get a verdict.
fn strip_nul(v: &Value) -> Value {
    match v {
        Value::String(t) => t.replace('\0', "").into(),
        Value::Array(a) => a.iter().map(strip_nul).collect(),
        Value::Object(o) => o.iter().map(|(k, v)| (k.replace('\0', ""), strip_nul(v))).collect(),
        other => other.clone(),
    }
}

async fn store(
    tx: &mut Tx,
    s: &Session,
    device: Option<Uuid>,
    m: &Mutation,
    r: &MutationResult,
) -> ApiResult<()> {
    let applied = r.status == MutationStatus::Applied;
    sqlx::query(
        "INSERT INTO sync_mutations (organization_id, mutation_id, user_id, device_id, kind, payload, status, error_code, error_message, result, warnings, client_created_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)",
    )
    .bind(s.org_id)
    .bind(m.id)
    .bind(s.user_id)
    .bind(device)
    .bind(m.kind.as_str())
    .bind(strip_nul(&m.payload))
    .bind(r.status.as_str())
    .bind(&r.error_code)
    .bind(&r.error_message)
    .bind(applied.then(|| json!({"record_id": r.record_id, "document_no": r.document_no, "grand_total": r.grand_total})))
    .bind(&r.warnings)
    .bind(clamp_instant(m.created_at))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Err only for transient failures: the mutation stays undecided.
async fn decide(
    state: &AppState,
    s: &Session,
    device: Option<Uuid>,
    m: &Mutation,
) -> ApiResult<MutationResult> {
    let mut tx = s.tx(state).await?;
    if let Some(done) = stored(&mut tx, s, m.id).await? {
        return Ok(done);
    }
    let refused = match run(&mut tx, s, m).await {
        Ok(a) => {
            let result = MutationResult {
                id: m.id,
                status: MutationStatus::Applied,
                record_id: Some(a.record_id),
                document_no: a.document_no,
                grand_total: a.grand_total,
                error_code: None,
                error_message: None,
                warnings: a.warnings,
            };
            store(&mut tx, s, device, m, &result).await?;
            tx.commit().await?;
            return Ok(result);
        }
        Err(e) if e.is_transient() => return Err(e),
        Err(e) => e,
    };
    tx.rollback().await?;
    let mut tx = s.tx(state).await?;
    // The lock was released with the rollback, so another push may have decided meanwhile.
    if let Some(done) = stored(&mut tx, s, m.id).await? {
        return Ok(done);
    }
    let result = rejection(m.id, &refused);
    store(&mut tx, s, device, m, &result).await?;
    tx.commit().await?;
    Ok(result)
}

/// Applies up to 100 offline mutations in order. Pushing a decided mutation again returns its stored result.
#[utoipa::path(post, path = "/sync/push", tag = "sync", request_body = PushRequest,
    responses((status = 200, body = PushResponse), (status = "4XX", body = ErrorBody)))]
pub(super) async fn push_mutations(
    State(state): State<AppState>,
    s: Session,
    Json(b): Json<PushRequest>,
) -> ApiResult<Json<PushResponse>> {
    if b.mutations.len() > MAX_MUTATIONS {
        return Err(ApiError::field("mutations", format!("at most {MAX_MUTATIONS} per request")));
    }
    if let Some(device) = b.device_id {
        let mut tx = s.tx(&state).await?;
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM devices WHERE id = $1")
            .bind(device)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(ApiError::NotFound("device"))?;
    }
    let started = Instant::now();
    let mut results = Vec::with_capacity(b.mutations.len());
    for m in &b.mutations {
        if started.elapsed() > TIME_BUDGET {
            break;
        }
        match decide(&state, &s, b.device_id, m).await {
            Ok(r) => results.push(r),
            Err(e) => {
                tracing::error!(mutation = %m.id, error = ?e, "sync batch stopped, mutation left undecided");
                break;
            }
        }
    }
    Ok(Json(PushResponse { results }))
}
