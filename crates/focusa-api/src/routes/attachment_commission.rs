//! Attachment owner transaction for prospective (never historical) commissioning.
//! Internal only: do not expose this writer with caller-supplied approval facts.
use chrono::{DateTime, Utc};
use focusa_core::{
    daemon_auth::DaemonAuthorizationReceipt,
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
}

/// No grant is issued here. The owning adapter must resolve the current native
/// identity independently of request JSON, retain the state guard, and check
/// the existing approval/revocation and attachment conflict owners under the
/// transaction. Exact replay also rechecks authorization. No writer is issued.
#[allow(dead_code)]
pub(super) fn commission(
    db: &mut Connection,
    state: &FocusaState,
    actor: &crate::middleware::principal::ApiRequestPrincipal,
    native: &DaemonAuthorizationReceipt,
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
        root.scope_kind == ScopeKind::Project
            && root.root_path.to_str() == Some(native.project_root.as_str())
            && key.workstream.continuity_id == native.continuity_id
            && native.native_session_id == key.session_id
            && target.working_subpath_id == "primary"
            && native.working_subpath_id == target.working_subpath_id,
        "native identity and commissioning target disagree"
    );
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let assignment = existing_commissioning_target(
        &tx,
        &native.project_root,
        &native.continuity_id,
        &target.workstream_id,
    )?;
    ensure!(
        super::super::workpoint::commissioning_workpoint(state, &assignment, target.workpoint_id)
            .is_some(),
        "commissioning Workpoint is not exact and active"
    );
    verify_grant_and_conflicts(&tx, target, Utc::now())?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS attachment_commission_v1 (session_id TEXT PRIMARY KEY, attachment_id TEXT NOT NULL UNIQUE, receipt_id TEXT NOT NULL UNIQUE, target_json TEXT NOT NULL)")?;
    let body = serde_json::to_string(target)?;
    tx.execute("INSERT INTO attachment_commission_v1 VALUES (?1,?2,?3,?4) ON CONFLICT(session_id) DO NOTHING", params![key.session_id,key.attachment_id,Uuid::new_v4().to_string(),body])?;
    let (id, saved): (String, String) = tx.query_row(
        "SELECT receipt_id,target_json FROM attachment_commission_v1 WHERE session_id=?1",
        [&key.session_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    ensure!(
        saved == body,
        "native session already commissioned to another target"
    );
    let id = Uuid::parse_str(&id)?;
    tx.commit()?;
    Ok(id)
}
