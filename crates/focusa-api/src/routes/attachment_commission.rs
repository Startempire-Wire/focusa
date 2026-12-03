//! Attachment owner transaction for prospective (never historical) commissioning.
//! Internal only: do not expose this writer with caller-supplied approval facts.
use chrono::{DateTime, Utc};
use focusa_core::{
    scoped_state::{AttachmentKey, ScopeKind},
    types::FocusaState,
    workstream_root::existing_commissioning_target,
};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Both the approval owner and the attachment writer compare the entire target.
#[derive(Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct CommissionTarget {
    pub attachment: AttachmentKey,
    pub workstream_id: String,
    pub working_subpath_id: String,
    pub workpoint_id: Uuid,
    pub actor_id: String,
    pub grant_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<RecoveryGeneration>,
    /// Optional narrow resource for a subsequent, separately admitted evidence write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_write_target: Option<Uuid>,
}
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct RecoveryGeneration {
    pub original_receipt: Uuid,
    pub prior_grant_id: String,
}

/// No grant is issued here. The owning adapter must resolve the current native
/// identity independently of request JSON, retain the state guard, and check
/// the existing approval/revocation and attachment conflict owners under the
/// transaction. Exact replay also rechecks authorization. No writer is issued.
pub(super) fn commission(
    db: &mut Connection,
    state: &FocusaState,
    actor: &crate::middleware::principal::ApiRequestPrincipal,
    target: &CommissionTarget,
    verify_grant_and_conflicts: impl FnOnce(
        &Transaction<'_>,
        &CommissionTarget,
        DateTime<Utc>,
    ) -> anyhow::Result<()>,
) -> anyhow::Result<Uuid> {
    use anyhow::ensure;
    let key = &target.attachment;
    key.validate()?;
    let root = &key.workstream.root_scope;
    ensure!(
        actor.principal.authenticated
            && actor.principal.principal_id == target.actor_id
            && !target.actor_id.trim().is_empty()
            && !target.grant_id.trim().is_empty(),
        "authenticated commission actor and grant required"
    );
    ensure!(
        root.scope_kind == ScopeKind::Project && target.working_subpath_id == "primary",
        "native identity and commissioning target disagree"
    );
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let assignment = existing_commissioning_target(
        &tx,
        root.root_path
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("non-UTF8 project root"))?,
        &key.workstream.continuity_id,
        &target.workstream_id,
    )?;
    ensure!(
        super::super::workpoint::commissioning_workpoint(state, &assignment, target.workpoint_id)
            .is_some(),
        "commissioning Workpoint is not exact and active"
    );
    verify_grant_and_conflicts(&tx, target, Utc::now())?;
    let id = persist_receipt(&tx, target)?;
    tx.commit()?;
    Ok(id)
}

pub(super) fn persist_receipt(
    tx: &Transaction<'_>,
    target: &CommissionTarget,
) -> anyhow::Result<Uuid> {
    use anyhow::ensure;
    let key = &target.attachment;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS attachment_commission_v1 (session_id TEXT PRIMARY KEY, attachment_id TEXT NOT NULL UNIQUE, receipt_id TEXT NOT NULL UNIQUE, target_json TEXT NOT NULL)")?;
    let body = serde_json::to_string(target)?;
    if let Some(ref expected) = target.recovery {
        let receipt = expected.original_receipt.to_string();
        let old: String = tx.query_row(
            "SELECT target_json FROM attachment_commission_v1 WHERE receipt_id=?1",
            [&receipt],
            |row| row.get(0),
        )?;
        let prior: CommissionTarget = serde_json::from_str(&old)?;
        ensure!(
            prior.grant_id == expected.prior_grant_id
                && prior.grant_id != target.grant_id
                && prior.attachment.workstream == key.workstream
                && prior.attachment.session_id == key.session_id
                && prior.attachment.attachment_id == key.attachment_id
                && prior.workstream_id == target.workstream_id
                && prior.working_subpath_id == target.working_subpath_id
                && prior.workpoint_id == target.workpoint_id
                && prior.evidence_write_target == target.evidence_write_target
                && prior.actor_id == target.actor_id,
            "assignment or generation mismatch"
        );
        ensure!(tx.execute("UPDATE attachment_commission_v1 SET target_json=?1 WHERE receipt_id=?2 AND target_json=?3",params![body,receipt,old])?==1,"stale recovery");
        ensure!(tx.execute("UPDATE attachment_possession_v1 SET state='superseded' WHERE grant_id=?1 AND state='spent'",[&prior.grant_id])?==1,"prior grant not accepted or revoked");
        return Ok(expected.original_receipt);
    }
    tx.execute("INSERT INTO attachment_commission_v1 VALUES (?1,?2,?3,?4) ON CONFLICT(session_id) DO NOTHING", params![key.session_id,key.attachment_id,Uuid::now_v7().to_string(),body])?;
    let (id, saved): (String, String) = tx.query_row(
        "SELECT receipt_id,target_json FROM attachment_commission_v1 WHERE session_id=?1",
        [&key.session_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    ensure!(
        saved == body,
        "native session already commissioned to another target"
    );
    Ok(Uuid::parse_str(&id)?)
}
