//! Explicit administrative delegation on an existing durable device permission row.
//! Never interpret legacy scope strings (including wildcard) as this authority.
use anyhow::{Result, ensure};
use rusqlite::{Transaction, params};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CommissionDelegation {
    pub schema: String,
    pub grant_id: String,
    pub target_sha256: String,
    pub recipient: String,
    pub expires_at: i64,
}

#[cfg(test)]
#[test]
fn exact_delegation_denies_expired_revoked_wrong_or_second_redemption() {
    let mut db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE device_tokens(token TEXT PRIMARY KEY, device_id TEXT, expires_at TEXT); INSERT INTO device_tokens VALUES ('fixture','delegate','2030-01-01T00:00:00Z')").unwrap();
    let tx = db.transaction().unwrap();
    let d = CommissionDelegation {
        schema: "focusa.permissions.commission.once.v1".into(),
        grant_id: "grant".into(),
        target_sha256: "a".repeat(64),
        recipient: "principal:device:recipient".into(),
        expires_at: 20,
    };
    let use_at = |now| {
        redeem(
            &tx,
            "fixture",
            "delegate",
            "grant",
            &d.target_sha256,
            &d.recipient,
            now,
        )
    };
    assert!(use_at(10).is_err());
    grant(&tx, "delegate", &d, 10).unwrap();
    assert!(use_at(20).is_err());
    assert!(
        redeem(
            &tx,
            "fixture",
            "delegate",
            "grant",
            "wrong",
            &d.recipient,
            10
        )
        .is_err()
    );
    assert_eq!(revoke_pending(&tx, "grant").unwrap(), 1);
    assert!(use_at(10).is_err());
    grant(&tx, "delegate", &d, 10).unwrap();
    assert!(use_at(11).is_ok());
    assert!(use_at(12).is_err());
    tx.commit().unwrap();
}

/// Only the separately authenticated administrative issuance route may call this.
/// Refuse implicit overwrite, ambiguous device identity and expired device tokens.
pub fn grant(tx: &Transaction<'_>, device: &str, d: &CommissionDelegation, now: i64) -> Result<()> {
    ensure!(
        d.schema == "focusa.permissions.commission.once.v1"
            && !d.grant_id.is_empty()
            && d.recipient.starts_with("principal:device:")
            && d.recipient != format!("principal:device:{device}")
            && !device.is_empty()
            && d.target_sha256.len() == 64
            && d.target_sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && d.expires_at > now,
        "invalid delegation"
    );
    let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('device_tokens') WHERE name='commission_once')",[],|r|r.get(0))?;
    if !exists {
        tx.execute_batch("ALTER TABLE device_tokens ADD COLUMN commission_once TEXT")?;
    }
    let same_id:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM device_tokens WHERE CASE WHEN json_valid(commission_once) THEN json_extract(commission_once,'$.grant_id') END=?1)",[&d.grant_id],|r|r.get(0))?;
    ensure!(!same_id, "grant identity already in use");
    let changed=tx.execute("UPDATE device_tokens SET commission_once=?1 WHERE device_id=?2 AND (commission_once IS NULL OR CASE WHEN json_valid(commission_once) THEN json_extract(commission_once,'$.expires_at')<=?3 WHEN commission_once LIKE 'commission-spent:%' THEN CAST(substr(commission_once,18) AS INTEGER)<=?3 ELSE 0 END) AND unixepoch(expires_at)>?3",params![serde_json::to_string(d)?,device,now])?;
    ensure!(
        changed == 1,
        "one unambiguous active delegate token required"
    );
    Ok(())
}

/// Revoke an unspent delegation by exact grant id; never clear a newer grant.
pub fn revoke_pending(tx: &Transaction<'_>, grant_id: &str) -> Result<usize> {
    let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('device_tokens') WHERE name='commission_once')",[],|r|r.get(0))?;
    if !exists {
        return Ok(0);
    }
    Ok(tx.execute("UPDATE device_tokens SET commission_once=NULL WHERE CASE WHEN json_valid(commission_once) THEN json_extract(commission_once,'$.grant_id') END=?1",[grant_id])?)
}

/// Replace the one-use grant with a fresh non-secret marker on the exact token row.
/// Revocation, replacement, expiration or token deletion invalidates the marker.
pub fn redeem(
    tx: &Transaction<'_>,
    token: &str,
    device: &str,
    grant_id: &str,
    target: &str,
    recipient: &str,
    now: i64,
) -> Result<String> {
    let raw:String=tx.query_row("SELECT commission_once FROM device_tokens WHERE token=?1 AND device_id=?2 AND unixepoch(expires_at)>?3",params![token,device,now],|r|r.get(0))?;
    let d: CommissionDelegation = serde_json::from_str(&raw)?;
    ensure!(
        d.schema == "focusa.permissions.commission.once.v1"
            && d.expires_at > now
            && d.grant_id == grant_id
            && d.target_sha256 == target
            && d.recipient == recipient,
        "delegation target mismatch or expired"
    );
    let marker = format!("commission-spent:{}:{}", d.expires_at, uuid::Uuid::now_v7());
    ensure!(
        tx.execute(
            "UPDATE device_tokens SET commission_once=?3 WHERE token=?1 AND commission_once=?2",
            params![token, raw, marker]
        )? == 1,
        "delegation already spent"
    );
    Ok(marker)
}
