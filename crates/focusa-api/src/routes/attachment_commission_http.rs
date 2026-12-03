use super::{
    commission::{CommissionTarget, commission},
    possession,
};
use crate::{middleware::principal::request_principal, server::AppState};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::post,
};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Approve {
    target: CommissionTarget,
    session_public_key: [u8; 32],
    confirm: bool,
    #[serde(default)]
    delegated_only: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Accept {
    target: CommissionTarget,
    signature_hex: String,
}
#[derive(Deserialize)]
struct Revoke {
    grant_id: String,
}
fn db(s: &AppState) -> Result<Connection, StatusCode> {
    Connection::open(crate::routes::events_sqlite::focusa_db_path(
        &s.config.data_dir,
    ))
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}
async fn approve(
    State(s): State<Arc<AppState>>,
    h: HeaderMap,
    Json(r): Json<Approve>,
) -> Result<Json<Value>, StatusCode> {
    let actor = request_principal(&h)
        .await
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if !r.confirm {
        return Err(StatusCode::BAD_REQUEST);
    }
    let now = chrono::Utc::now().timestamp();
    let mut conn = db(&s)?;
    let challenge =
        if actor.source == crate::middleware::principal::ApiPrincipalSource::PairedDevice {
            let delegate = actor
                .principal
                .principal_id
                .strip_prefix("principal:device:")
                .ok_or(StatusCode::FORBIDDEN)?;
            let bearer = h
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
                .ok_or(StatusCode::FORBIDDEN)?;
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
            let issuer = focusa_core::permissions::commission::redeem(
                &tx,
                bearer,
                delegate,
                &r.target.grant_id,
                &digest(&r.target)?,
                &r.target.actor_id,
                now,
            )
            .map_err(|_| StatusCode::FORBIDDEN)?;
            let challenge =
                possession::issue_checked(&tx, &issuer, &r.target, r.session_public_key, now)
                    .map_err(|_| StatusCode::FORBIDDEN)?;
            tx.commit().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
            challenge
        } else {
            if r.delegated_only {
                return Err(StatusCode::FORBIDDEN);
            }
            possession::issue(&conn, &actor, &r.target, r.session_public_key, now)
                .map_err(|_| StatusCode::FORBIDDEN)?
        };
    Ok(Json(
        json!({"challenge":challenge,"execution_admission":false}),
    ))
}
fn digest(target: &CommissionTarget) -> Result<String, StatusCode> {
    use sha2::{Digest, Sha256};
    if target
        .evidence_write_target
        .is_some_and(|id| id != target.workpoint_id)
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(hex::encode(Sha256::digest(
        serde_json::to_vec(target).map_err(|_| StatusCode::BAD_REQUEST)?,
    )))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Delegate {
    target: CommissionTarget,
    delegate_device_id: String,
    expires_at: i64,
    confirm: bool,
}
async fn delegate(
    State(s): State<Arc<AppState>>,
    h: HeaderMap,
    Json(r): Json<Delegate>,
) -> Result<StatusCode, StatusCode> {
    use focusa_core::permissions::commission::{CommissionDelegation, grant};
    let a = request_principal(&h)
        .await
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if !r.confirm || a.source != crate::middleware::principal::ApiPrincipalSource::AdminToken {
        return Err(StatusCode::FORBIDDEN);
    }
    r.target
        .attachment
        .validate()
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    let d = CommissionDelegation {
        schema: "focusa.permissions.commission.once.v1".into(),
        target_sha256: digest(&r.target)?,
        grant_id: r.target.grant_id,
        recipient: r.target.actor_id,
        expires_at: r.expires_at,
    };
    let mut conn = db(&s)?;
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let has_ledger: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='attachment_possession_v1')",
            [],
            |row| row.get(0),
        )
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if has_ledger
        && tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM attachment_possession_v1 WHERE grant_id=?1)",
                [&d.grant_id],
                |row| row.get::<_, bool>(0),
            )
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
    {
        return Err(StatusCode::CONFLICT);
    }
    grant(
        &tx,
        &r.delegate_device_id,
        &d,
        chrono::Utc::now().timestamp(),
    )
    .map_err(|_| StatusCode::FORBIDDEN)?;
    tx.commit().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(StatusCode::NO_CONTENT)
}
async fn revoke(
    State(s): State<Arc<AppState>>,
    h: HeaderMap,
    Json(r): Json<Revoke>,
) -> Result<StatusCode, StatusCode> {
    let actor = request_principal(&h)
        .await
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if actor.source != crate::middleware::principal::ApiPrincipalSource::AdminToken {
        return Err(StatusCode::FORBIDDEN);
    }
    let mut conn = db(&s)?;
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if focusa_core::permissions::commission::revoke_pending(&tx, &r.grant_id)
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        == 0
    {
        possession::revoke(&tx, &actor, &r.grant_id).map_err(|_| StatusCode::FORBIDDEN)?;
        let marker: String = tx
            .query_row(
                "SELECT issuer FROM attachment_possession_v1 WHERE grant_id=?1",
                [&r.grant_id],
                |row| row.get(0),
            )
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        if marker.starts_with("commission-spent:") {
            tx.execute(
                "UPDATE device_tokens SET commission_once=NULL WHERE commission_once=?1",
                [marker],
            )
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        }
    }
    tx.commit().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(StatusCode::NO_CONTENT)
}
async fn accept(
    State(s): State<Arc<AppState>>,
    h: HeaderMap,
    Json(r): Json<Accept>,
) -> Result<Json<Value>, StatusCode> {
    let actor = request_principal(&h)
        .await
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let sig = hex::decode(r.signature_hex).map_err(|_| StatusCode::BAD_REQUEST)?;
    let state = s.focusa.read().await;
    if state
        .attachments
        .iter()
        .any(|a| a.session_id.to_string() == r.target.attachment.session_id)
    {
        return Err(StatusCode::CONFLICT);
    }
    let receipt = commission(&mut db(&s)?, &state, &actor, &r.target, |tx, t, now| {
        possession::consume(tx, &actor, t, &sig, now.timestamp())
    })
    .map_err(|_| StatusCode::FORBIDDEN)?;
    Ok(Json(
        json!({"attachment_receipt":receipt,"execution_admission":false}),
    ))
}
async fn receipt(
    State(s): State<Arc<AppState>>,
    h: HeaderMap,
    Json(r): Json<Accept>,
) -> Result<Json<Value>, StatusCode> {
    let actor = request_principal(&h)
        .await
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let sig = hex::decode(r.signature_hex).map_err(|_| StatusCode::BAD_REQUEST)?;
    let path = crate::routes::events_sqlite::focusa_db_path(&s.config.data_dir);
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let (id, revoked) = possession::read_receipt(&db, &actor, &r.target, &sig)
        .map_err(|_| StatusCode::FORBIDDEN)?;
    Ok(Json(
        json!({"attachment_receipt":id,"grant_status":if revoked {"revoked"} else {"active"},"execution_admission":false,"writer_granted":false}),
    ))
}
pub(super) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route("/v1/attachments/commission/delegate", post(delegate))
        .route("/v1/attachments/commission/approve", post(approve))
        .route("/v1/attachments/commission/accept", post(accept))
        .route("/v1/attachments/commission/revoke", post(revoke))
        .route("/v1/attachments/commission/receipt", post(receipt))
}
