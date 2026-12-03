//! An operator pins a prospective recipient's session public key after private
//! confirmation in that native session. Neither an identifier nor a device
//! bearer alone can redeem the resulting challenge. Provision no writer here.
#[cfg(test)]
#[path = "attachment_possession_tests.rs"]
mod tests;
use super::commission::CommissionTarget;
use crate::middleware::principal::{ApiPrincipalSource, ApiRequestPrincipal};
use anyhow::{Result, ensure};
use ed25519_dalek::{Signature, VerifyingKey};
use rand::{RngCore, rngs::OsRng};
use rusqlite::{Connection, Transaction, params};

pub(super) fn issue(
    db: &Connection,
    operator: &ApiRequestPrincipal,
    target: &CommissionTarget,
    key: [u8; 32],
    now: i64,
) -> Result<String> {
    ensure!(
        operator.source == ApiPrincipalSource::AdminToken
            && operator.principal.authenticated
            && operator.principal.principal_id != target.actor_id
            && target.actor_id.starts_with("principal:device:"),
        "separate authenticated operator and paired recipient required"
    );
    issue_checked(db, &operator.principal.principal_id, target, key, now)
}

pub(super) fn issue_checked(
    db: &Connection,
    issuer: &str,
    target: &CommissionTarget,
    key: [u8; 32],
    now: i64,
) -> Result<String> {
    target.attachment.validate()?;
    ensure!(
        target
            .evidence_write_target
            .is_none_or(|id| id == target.workpoint_id),
        "evidence write target differs from assignment"
    );
    ensure!(
        !target.grant_id.trim().is_empty() && !VerifyingKey::from_bytes(&key)?.is_weak(),
        "invalid grant or session key"
    );
    let mut nonce = [0u8; 32];
    OsRng.fill_bytes(&mut nonce);
    let challenge = format!("focusa:interactive-commission:v1:{}", hex::encode(nonce));
    db.execute_batch("CREATE TABLE IF NOT EXISTS attachment_possession_v1 (grant_id TEXT PRIMARY KEY,target TEXT NOT NULL,issuer TEXT NOT NULL,key BLOB NOT NULL,challenge TEXT UNIQUE NOT NULL,expires INTEGER NOT NULL,state TEXT NOT NULL)")?;
    db.execute(
        "INSERT INTO attachment_possession_v1 VALUES (?1,?2,?3,?4,?5,?6,'pending')",
        params![
            target.grant_id,
            serde_json::to_string(target)?,
            issuer,
            key.as_slice(),
            challenge,
            now + 120
        ],
    )?;
    Ok(challenge)
}

pub(super) fn revoke(db: &Connection, operator: &ApiRequestPrincipal, grant: &str) -> Result<()> {
    ensure!(
        operator.source == ApiPrincipalSource::AdminToken && operator.principal.authenticated,
        "operator required"
    );
    ensure!(
        db.execute(
            "UPDATE attachment_possession_v1 SET state='revoked' WHERE grant_id=?1",
            params![grant]
        )? == 1,
        "unknown grant"
    );
    Ok(())
}

pub(super) fn read_receipt(
    db: &Connection,
    actor: &ApiRequestPrincipal,
    target: &CommissionTarget,
    signature: &[u8],
) -> Result<(uuid::Uuid, bool)> {
    exact_actor(actor, target)?;
    let (receipt, key, challenge, state): (String,Vec<u8>,String,String) = db.query_row("SELECT r.receipt_id,g.key,g.challenge,g.state FROM attachment_commission_v1 r JOIN attachment_possession_v1 g ON r.target_json=g.target WHERE g.grant_id=?1 AND g.target=?2 AND g.state IN ('spent','revoked')", params![target.grant_id,serde_json::to_string(target)?], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
    verify_signature(
        key,
        &format!("focusa:interactive-readback:v1:{challenge}"),
        signature,
    )?;
    Ok((
        uuid::Uuid::parse_str(&receipt)?,
        state == "revoked" || !issuer_active(db, &target.grant_id, chrono::Utc::now().timestamp())?,
    ))
}

fn issuer_active(db: &Connection, grant: &str, now: i64) -> Result<bool> {
    let issuer: String = db.query_row(
        "SELECT issuer FROM attachment_possession_v1 WHERE grant_id=?1",
        [grant],
        |r| r.get(0),
    )?;
    if !issuer.starts_with("commission-spent:") {
        return Ok(true);
    }
    let expiry: i64 = issuer
        .split(':')
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("invalid issuer"))?
        .parse()?;
    Ok(expiry>now && db.query_row("SELECT EXISTS(SELECT 1 FROM device_tokens WHERE commission_once=?1 AND unixepoch(expires_at)>?2)",params![issuer,now],|r|r.get::<_,bool>(0))?)
}
fn exact_actor(actor: &ApiRequestPrincipal, target: &CommissionTarget) -> Result<()> {
    ensure!(
        actor.source == ApiPrincipalSource::PairedDevice
            && actor.principal.authenticated
            && actor.principal.principal_id == target.actor_id,
        "wrong receiver"
    );
    Ok(())
}

pub(super) fn consume(
    tx: &Transaction<'_>,
    actor: &ApiRequestPrincipal,
    target: &CommissionTarget,
    signature: &[u8],
    now: i64,
) -> Result<()> {
    exact_actor(actor, target)?;
    let (key,challenge):(Vec<u8>,String)=tx.query_row("SELECT key,challenge FROM attachment_possession_v1 WHERE grant_id=?1 AND target=?2 AND expires>?3 AND state='pending'",params![target.grant_id,serde_json::to_string(target)?,now],|row|Ok((row.get(0)?,row.get(1)?)))?;
    ensure!(
        issuer_active(tx, &target.grant_id, now)?,
        "delegation expired or revoked"
    );
    verify_signature(key, &challenge, signature)?;
    ensure!(tx.execute("UPDATE attachment_possession_v1 SET state='spent' WHERE grant_id=?1 AND state='pending'",[&target.grant_id])? == 1,"challenge no longer pending");
    Ok(())
}

fn verify_signature(key: Vec<u8>, challenge: &str, signature: &[u8]) -> Result<()> {
    let key: [u8; 32] = key
        .try_into()
        .map_err(|_| anyhow::anyhow!("invalid stored key"))?;
    VerifyingKey::from_bytes(&key)?
        .verify_strict(challenge.as_bytes(), &Signature::from_slice(signature)?)?;
    Ok(())
}
