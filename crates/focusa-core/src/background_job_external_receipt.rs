//! Terminal observations for externally executed CI in the background-job ledger.
//! Storage only: the daemon adapter must obtain the binding from an admitted
//! dispatch and fetch the observation from the authenticated provider, not a client.
use crate::scoped_state::AttachmentKey;
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GithubAttempt {
    pub repository_id: u64,
    pub run_id: u64,
    pub run_attempt: u32,
    pub head_sha: String,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Conclusion {
    Success,
    Failure,
    Cancelled,
    TimedOut,
    ActionRequired,
    Skipped,
    Neutral,
    Stale,
    StartupFailure,
}

/// Read one durable observation for an already authenticated recipient. An
/// unknown receipt and a different recipient disclose the same result. This
/// read cannot create storage or count as acknowledgement of an effect.
pub fn terminal_for_recipient(
    conn: &Connection,
    dispatch_receipt: &str,
    recipient: &AttachmentKey,
) -> Result<Option<(GithubAttempt, Conclusion)>> {
    recipient.validate()?;
    let exists: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE name='bg_external_github_terminal_v1')",
        [],
        |row| row.get(0),
    )?;
    if !exists {
        return Ok(None);
    }
    let body: Option<String> = conn
        .query_row(
            "SELECT body FROM bg_external_github_terminal_v1 WHERE dispatch_receipt=?1",
            [dispatch_receipt],
            |row| row.get(0),
        )
        .optional()?;
    let Some(body) = body else {
        return Ok(None);
    };
    let (saved, attempt, conclusion): (AttachmentKey, GithubAttempt, Conclusion) =
        serde_json::from_str(&body)?;
    Ok((&saved == recipient).then_some((attempt, conclusion)))
}

/// Append an immutable observation. Exact redelivery is a no-op. Neither a
/// local PID nor a synthetic process exit code is part of an external receipt.
pub fn record_github_terminal(
    conn: &Connection,
    dispatch_receipt: &str,
    recipient: &AttachmentKey,
    expected: &GithubAttempt,
    observed: &GithubAttempt,
    status: &str,
    conclusion: Conclusion,
) -> Result<bool> {
    recipient.validate()?;
    ensure!(
        !dispatch_receipt.trim().is_empty(),
        "missing dispatch receipt"
    );
    ensure!(
        expected == observed && status == "completed",
        "not the admitted terminal attempt"
    );
    ensure!(
        expected.repository_id != 0
            && expected.run_id != 0
            && expected.run_attempt != 0
            && expected.head_sha.len() == 40
            && expected
                .head_sha
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)),
        "invalid provider identity"
    );
    let body = serde_json::to_string(&(recipient, observed, conclusion))?;
    conn.execute_batch("CREATE TABLE IF NOT EXISTS bg_external_github_terminal_v1 (dispatch_receipt TEXT PRIMARY KEY, body TEXT NOT NULL)")?;
    let inserted = conn.execute("INSERT INTO bg_external_github_terminal_v1(dispatch_receipt,body) VALUES (?1,?2) ON CONFLICT(dispatch_receipt) DO NOTHING", params![dispatch_receipt, body])?;
    if inserted == 0 {
        let saved: String = conn.query_row(
            "SELECT body FROM bg_external_github_terminal_v1 WHERE dispatch_receipt=?1",
            [dispatch_receipt],
            |row| row.get(0),
        )?;
        ensure!(saved == body, "conflicting external completion");
    }
    Ok(inserted == 1)
}
