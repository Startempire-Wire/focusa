//! Project-owned Beads inventory and deterministic first-task selection.
use super::project_genesis_support::GenesisTaskInput;
use serde_json::Value;
use std::{
    fs::File,
    io::{BufRead, BufReader, Read},
    path::Path,
};

pub(super) fn discover_beads_tasks(root: &Path) -> Vec<GenesisTaskInput> {
    let path = root.join(".beads").join("issues.jsonl");
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    project_beads_tasks(
        BufReader::new(file)
            .lines()
            .map_while(Result::ok)
            .filter_map(|line| serde_json::from_str(&line).ok()),
    )
}

/// Automatic preparation never picks a new task by title or priority. Prove
/// the already selected task against the same project-owned provider used by
/// local Genesis, and reject unavailable or ambiguous provider records.
pub(super) fn existing_ready_beads_task(root: &Path, id: &str) -> bool {
    const MAX_EXPORT_BYTES: u64 = 32 * 1024 * 1024;
    let index = root.join(".beads/issues.jsonl");
    if !index.canonicalize().is_ok_and(|path| path == index)
        || !index
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() <= MAX_EXPORT_BYTES)
    {
        return false;
    }
    let Ok(file) = File::open(index) else {
        return false;
    };
    let mut exact = None;
    let mut processed = 0_u64;
    for line in BufReader::new(file.take(MAX_EXPORT_BYTES + 1)).lines() {
        let Ok(line) = line else { return false };
        processed += line.len() as u64 + 1;
        if processed >= MAX_EXPORT_BYTES {
            return false;
        }
        if line.trim().is_empty() {
            continue;
        }
        let Ok(issue) = serde_json::from_str::<Value>(&line) else {
            return false;
        };
        if issue.get("id").and_then(Value::as_str) != Some(id) {
            continue;
        }
        if exact.is_some()
            || !matches!(
                issue.get("status").and_then(Value::as_str),
                Some("open" | "ready")
            )
            || issue.get("assignee").is_some_and(|assignee| {
                !assignee.is_null() && !assignee.as_str().is_some_and(|name| name.trim().is_empty())
            })
        {
            return false;
        }
        exact = Some(issue);
    }
    select_first_task(&project_beads_tasks(exact.into_iter())).is_some()
}

fn project_beads_tasks(issues: impl Iterator<Item = Value>) -> Vec<GenesisTaskInput> {
    issues
        .filter_map(|issue| {
            let title = issue.get("title")?.as_str()?.trim();
            if title.is_empty() {
                return None;
            }
            let blocked_by = issue
                .get("dependencies")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|dependency| {
                    dependency
                        .get("depends_on_id")
                        .or_else(|| dependency.get("id"))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .collect();
            Some(GenesisTaskInput {
                id: issue.get("id").and_then(Value::as_str).map(str::to_string),
                title: title.to_string(),
                status: issue
                    .get("status")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                priority: issue.get("priority").and_then(Value::as_i64),
                blocked_by,
                evidence_refs: Vec::new(),
            })
        })
        .collect()
}

pub(super) fn select_first_task(tasks: &[GenesisTaskInput]) -> Option<GenesisTaskInput> {
    let mut ready = tasks
        .iter()
        .filter(|task| {
            matches!(
                task.status.as_deref().unwrap_or("open"),
                "open" | "in_progress" | "ready"
            ) && task.blocked_by.is_empty()
        })
        .cloned()
        .collect::<Vec<_>>();
    ready.sort_by_key(|task| {
        (
            task.priority.unwrap_or(2),
            task.id.clone().unwrap_or_default(),
        )
    });
    ready.into_iter().next()
}
