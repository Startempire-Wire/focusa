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
    let challenge = possession::issue(
        &db(&s)?,
        &actor,
        &r.target,
        r.session_public_key,
        chrono::Utc::now().timestamp(),
    )
    .map_err(|_| StatusCode::FORBIDDEN)?;
    Ok(Json(
        json!({"challenge":challenge,"execution_admission":false}),
    ))
}
async fn revoke(
    State(s): State<Arc<AppState>>,
    h: HeaderMap,
    Json(r): Json<Revoke>,
) -> Result<StatusCode, StatusCode> {
    let actor = request_principal(&h)
        .await
        .ok_or(StatusCode::UNAUTHORIZED)?;
    possession::revoke(&db(&s)?, &actor, &r.grant_id).map_err(|_| StatusCode::FORBIDDEN)?;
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
        .route("/v1/attachments/commission/approve", post(approve))
        .route("/v1/attachments/commission/accept", post(accept))
        .route("/v1/attachments/commission/revoke", post(revoke))
        .route("/v1/attachments/commission/receipt", post(receipt))
}
