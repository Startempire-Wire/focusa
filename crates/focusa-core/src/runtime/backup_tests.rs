use super::backup::{
    BACKUP_POLICY_SCHEMA, BackupPolicy, backup_health, create_full_generation, verify_generation,
};
use super::backup_contracts::digest_serializable;
use super::backup_incremental::create_incremental_generation;
use super::backup_restore::restore_generation;
use super::backup_retention::{execute_retention, plan_retention};
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

fn approved_policy(backup_root: PathBuf) -> BackupPolicy {
    let mut policy = BackupPolicy {
        schema: BACKUP_POLICY_SCHEMA.to_string(),
        enabled: true,
        backup_root,
        rpo_seconds: 900,
        rto_seconds: 7_200,
        full_interval_seconds: 3_600,
        incremental_interval_seconds: 900,
        keep_hourly: 24,
        keep_daily: 14,
        keep_weekly: 8,
        keep_monthly: 12,
        restore_interval_seconds: 604_800,
        local_required: true,
        off_host_required: true,
        off_host_remote: None,
        min_free_bytes: 0,
        min_free_percent: 0,
        max_concurrent_operations: 1,
        compression: "zstd".to_string(),
        compression_level: 1,
        incremental_strategy: "experimental_full_snapshot_chunks_v0".to_string(),
        policy_digest: String::new(),
    };
    policy.policy_digest = digest_serializable(&policy).unwrap();
    policy
}

fn seeded_database(path: &Path) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO meta VALUES('schema_version', '6');
         CREATE TABLE events(event_id TEXT PRIMARY KEY, payload_json TEXT NOT NULL);
         INSERT INTO events VALUES('event-1', '{}');
         CREATE TABLE event_hash_chain(
           event_id TEXT PRIMARY KEY, chain_index INTEGER NOT NULL, event_hash TEXT NOT NULL);
         INSERT INTO event_hash_chain VALUES('event-1', 1, 'hash-1');
         CREATE TABLE mutable_rows(id INTEGER PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO mutable_rows(value) VALUES('seed');",
    )
    .unwrap();
}

struct TestDir(PathBuf);
impl TestDir {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("focusa-backup-test-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn filesystem_space_reports_capacity_for_unicode_directory() {
    let root = TestDir::new();
    let path = root.path().join("backup-測試");
    std::fs::create_dir(&path).unwrap();
    let (available, capacity) = super::backup_io::filesystem_space(&path).unwrap();
    assert!(capacity > 0);
    assert!(available <= capacity);
}

#[test]
fn filesystem_space_rejects_missing_directory() {
    let root = TestDir::new();
    assert!(super::backup_io::filesystem_space(&root.path().join("missing")).is_err());
}

#[test]
fn filesystem_space_rejects_null_path() {
    assert!(super::backup_io::filesystem_space(Path::new("invalid\0path")).is_err());
}

fn fixture() -> (TestDir, PathBuf, BackupPolicy) {
    let root = TestDir::new();
    let data = root.path().join("data");
    let backup = root.path().join("backup");
    std::fs::create_dir_all(data.join("ecs/objects")).unwrap();
    std::fs::write(data.join("ecs/objects/object-1"), b"object").unwrap();
    let db = data.join("focusa.sqlite");
    seeded_database(&db);
    (root, db, approved_policy(backup))
}

fn restore_compressed(generation_dir: &Path, destination: &Path) {
    let input = std::fs::File::open(generation_dir.join("focusa.sqlite.zst")).unwrap();
    let mut decoder = zstd::stream::read::Decoder::new(input).unwrap();
    let mut output = std::fs::File::create(destination).unwrap();
    std::io::copy(&mut decoder, &mut output).unwrap();
}

#[test]
fn full_generation_is_consistent_hashed_and_restorable() {
    let (root, db, policy) = fixture();
    let manifest = create_full_generation(&db, &policy, "2026-08-31T16", "test").unwrap();
    assert_eq!(manifest.state, "verified");
    assert_eq!(manifest.event_count, 1);
    assert_eq!(manifest.event_chain_index, Some(1));
    assert_eq!(manifest.event_chain_hash.as_deref(), Some("hash-1"));
    assert!(!manifest.ecs_inventory_digest.is_empty());
    assert_eq!(manifest.artifacts.len(), 1);

    let generation = policy
        .backup_root
        .join("generations")
        .join(&manifest.generation_id);
    let verified = verify_generation(&generation).unwrap();
    assert_eq!(verified.manifest_sha256, manifest.manifest_sha256);
    let restored = root.path().join("restored.sqlite");
    restore_compressed(&generation, &restored);
    let conn = Connection::open(restored).unwrap();
    let quick: String = conn
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(quick, "ok");
}

#[test]
fn same_slot_is_idempotent_and_does_not_duplicate_generation() {
    let (_root, db, policy) = fixture();
    let first = create_full_generation(&db, &policy, "slot-1", "test").unwrap();
    let second = create_full_generation(&db, &policy, "slot-1", "test").unwrap();
    assert_eq!(first.generation_id, second.generation_id);
    assert_eq!(
        std::fs::read_dir(policy.backup_root.join("generations"))
            .unwrap()
            .count(),
        1
    );
}

#[test]
fn artifact_corruption_fails_verification_and_health_excludes_generation() {
    let (_root, db, policy) = fixture();
    let manifest = create_full_generation(&db, &policy, "slot-corrupt", "test").unwrap();
    let generation = policy
        .backup_root
        .join("generations")
        .join(manifest.generation_id);
    std::fs::write(generation.join("focusa.sqlite.zst"), b"corrupt").unwrap();
    assert!(verify_generation(&generation).is_err());
    let health = backup_health(&policy);
    assert_eq!(health.verified_generation_count, 0);
    assert_eq!(health.full_status, "missing");
    assert_eq!(health.rpo_status, "breach_incremental_not_implemented");
}

#[test]
fn failed_snapshot_appends_failure_receipt() {
    let root = TestDir::new();
    let data = root.path().join("data");
    let backup = root.path().join("backup");
    std::fs::create_dir_all(&data).unwrap();
    let db = data.join("focusa.sqlite");
    std::fs::write(&db, b"not a sqlite database").unwrap();
    let policy = approved_policy(backup);
    assert!(create_full_generation(&db, &policy, "slot-invalid", "test").is_err());
    let receipts =
        std::fs::read_to_string(policy.backup_root.join("receipts/backup-receipts.jsonl")).unwrap();
    assert!(receipts.contains("\"phase\":\"planned\""));
    assert!(receipts.contains("\"phase\":\"failed\""));
    assert!(receipts.contains("operation_aborted"));
}

#[test]
fn non_wal_source_is_rejected() {
    let root = TestDir::new();
    let data = root.path().join("data");
    let backup = root.path().join("backup");
    std::fs::create_dir_all(&data).unwrap();
    let db = data.join("focusa.sqlite");
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode=DELETE;
         CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO meta VALUES('schema_version', '9');
         CREATE TABLE events(event_id TEXT PRIMARY KEY, payload_json TEXT NOT NULL);
         CREATE TABLE event_hash_chain(event_id TEXT PRIMARY KEY, chain_index INTEGER NOT NULL, event_hash TEXT NOT NULL);",
    )
    .unwrap();
    drop(conn);
    let error = create_full_generation(&db, &approved_policy(backup), "non-wal", "test")
        .unwrap_err()
        .to_string();
    assert!(error.contains("WAL journal mode"));
}

#[test]
fn manifest_tamper_is_rejected() {
    let (_root, db, policy) = fixture();
    let manifest = create_full_generation(&db, &policy, "tamper", "test").unwrap();
    let generation = policy
        .backup_root
        .join("generations")
        .join(manifest.generation_id);
    let manifest_path = generation.join("manifest.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    value["slot_id"] = serde_json::Value::String("tampered".to_string());
    std::fs::write(&manifest_path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    assert!(verify_generation(&generation).is_err());
}

#[test]
fn missing_incremental_chunk_blocks_restore() {
    let (root, db, policy) = fixture();
    let manifest = create_incremental_generation(&db, &policy, "missing-chunk", "test").unwrap();
    let chunk = manifest.chunks.first().unwrap();
    std::fs::remove_file(policy.backup_root.join(&chunk.storage_key)).unwrap();
    let error = restore_generation(
        &policy.backup_root,
        &manifest.generation_id,
        &root.path().join("missing-chunk-restore.sqlite"),
        policy.rto_seconds,
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("No such file") || error.contains("integrity"));
}

#[test]
fn overlap_lock_fails_closed_before_snapshot_side_effects() {
    let (_root, db, policy) = fixture();
    std::fs::create_dir_all(policy.backup_root.join("locks")).unwrap();
    std::fs::create_dir_all(policy.backup_root.join("staging")).unwrap();
    std::fs::create_dir_all(policy.backup_root.join("generations")).unwrap();
    std::fs::create_dir_all(policy.backup_root.join("receipts")).unwrap();
    // A live overlapping operation: the lock carries this process's live pid,
    // so stale-lock takeover must refuse and fail closed.
    std::fs::write(
        policy.backup_root.join("locks/maintenance.lock"),
        format!(
            "pid={}\nstarted_at=2026-12-24T00:00:00Z",
            std::process::id()
        ),
    )
    .unwrap();
    let error = create_full_generation(&db, &policy, "slot-locked", "test")
        .unwrap_err()
        .to_string();
    assert!(error.contains("already active"));
}

#[test]
fn stale_lock_takeover_recovers_after_dead_holder() {
    let (_root, db, policy) = fixture();
    std::fs::create_dir_all(policy.backup_root.join("locks")).unwrap();
    std::fs::create_dir_all(policy.backup_root.join("staging")).unwrap();
    std::fs::create_dir_all(policy.backup_root.join("generations")).unwrap();
    std::fs::create_dir_all(policy.backup_root.join("receipts")).unwrap();
    // A clean shutdown mid-operation can skip the lock's Drop: the file survives
    // with a dead pid. The next run must take over the stale lock and succeed.
    std::fs::write(
        policy.backup_root.join("locks/maintenance.lock"),
        format!("pid={}\nstarted_at=2026-12-24T00:00:00Z", 4_200_000),
    )
    .unwrap();
    let manifest = create_full_generation(&db, &policy, "slot-stale", "test").unwrap();
    assert_eq!(manifest.generation_kind, "full");
    assert!(!policy.backup_root.join("locks/maintenance.lock").exists());
}

#[test]
fn failed_generation_does_not_leak_staging() {
    let (root, db, policy) = fixture();
    std::fs::create_dir_all(policy.backup_root.join("locks")).unwrap();
    std::fs::create_dir_all(policy.backup_root.join("staging")).unwrap();
    std::fs::create_dir_all(policy.backup_root.join("generations")).unwrap();
    std::fs::create_dir_all(policy.backup_root.join("receipts")).unwrap();
    // Same schema as the fixture but without schema_version meta: the run fails
    // AFTER the staged copy exists ("missing required schema_version metadata").
    let no_meta = root.path().join("data/focusa-no-meta.sqlite");
    let conn = Connection::open(&no_meta).unwrap();
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE events(event_id TEXT PRIMARY KEY, payload_json TEXT NOT NULL);
         CREATE TABLE event_hash_chain(
           event_id TEXT PRIMARY KEY, chain_index INTEGER NOT NULL, event_hash TEXT NOT NULL);",
    )
    .unwrap();
    drop(conn);
    let error = create_full_generation(&no_meta, &policy, "slot-leak", "test")
        .unwrap_err()
        .to_string();
    assert!(error.contains("missing required schema_version"));
    // The failed run must not leak its staged database copy.
    let staging_entries: Vec<_> = std::fs::read_dir(policy.backup_root.join("staging"))
        .unwrap()
        .filter_map(|entry| entry.ok())
        .collect();
    assert!(
        staging_entries.is_empty(),
        "failed generation leaked staging entries: {:?}",
        staging_entries
    );
}

#[test]
fn online_backup_survives_concurrent_wal_writes() {
    let (root, db, policy) = fixture();
    let stop = Arc::new(AtomicBool::new(false));
    let writer_stop = stop.clone();
    let writer_db = db.clone();
    let writer = std::thread::spawn(move || {
        let conn = Connection::open(writer_db).unwrap();
        conn.busy_timeout(Duration::from_secs(2)).unwrap();
        let mut counter = 0_u64;
        while !writer_stop.load(Ordering::Relaxed) {
            let _ = conn.execute(
                "INSERT INTO mutable_rows(value) VALUES(?1)",
                [format!("value-{counter}")],
            );
            counter += 1;
            if counter.is_multiple_of(50) {
                std::thread::yield_now();
            }
        }
    });
    let manifest = create_full_generation(&db, &policy, "slot-writers", "test").unwrap();
    stop.store(true, Ordering::Relaxed);
    writer.join().unwrap();
    let generation = policy
        .backup_root
        .join("generations")
        .join(manifest.generation_id);
    let restored = root.path().join("writer-restored.sqlite");
    restore_compressed(&generation, &restored);
    let conn = Connection::open(restored).unwrap();
    let quick: String = conn
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(quick, "ok");
}

#[test]
fn incremental_generations_reuse_unchanged_content_chunks() {
    let (_root, db, policy) = fixture();
    let conn = Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE large_fixture(id INTEGER PRIMARY KEY, payload BLOB NOT NULL);
         INSERT INTO large_fixture(payload) VALUES(zeroblob(12582912));",
    )
    .unwrap();
    drop(conn);
    let first = create_incremental_generation(&db, &policy, "delta-1", "test").unwrap();
    let conn = Connection::open(&db).unwrap();
    conn.execute(
        "INSERT INTO mutable_rows(value) VALUES(?1)",
        ["one changed row"],
    )
    .unwrap();
    drop(conn);
    let second = create_incremental_generation(&db, &policy, "delta-2", "test").unwrap();
    assert_eq!(
        second.parent_generation_id,
        Some(first.generation_id.clone())
    );
    assert!(!first.chunks.is_empty());
    assert!(!second.chunks.is_empty());
    let first_keys = first
        .chunks
        .iter()
        .map(|chunk| &chunk.storage_key)
        .collect::<std::collections::HashSet<_>>();
    assert!(
        second
            .chunks
            .iter()
            .any(|chunk| first_keys.contains(&chunk.storage_key)),
        "at least one unchanged content chunk must be reused"
    );
}

#[test]
fn incremental_generation_restores_with_semantic_receipt() {
    let (root, db, policy) = fixture();
    let generation = create_incremental_generation(&db, &policy, "delta-restore", "test").unwrap();
    let target = root.path().join("restore-drill/restored.sqlite");
    let receipt = restore_generation(
        &policy.backup_root,
        &generation.generation_id,
        &target,
        policy.rto_seconds,
    )
    .unwrap();
    assert_eq!(receipt.status, "completed");
    assert_eq!(receipt.rto_status, "met");
    assert_eq!(receipt.quick_check.as_deref(), Some("ok"));
    assert_eq!(receipt.event_count, Some(generation.event_count));
    assert_eq!(receipt.event_chain_hash, generation.event_chain_hash);
    assert_eq!(
        receipt.restored_sha256.as_deref(),
        Some(generation.source_snapshot_sha256.as_str())
    );
    assert!(target.is_file());
    let health = backup_health(&policy);
    assert_eq!(health.rpo_status, "breach_incremental_not_implemented");
    assert_eq!(health.restore_status, "ok");
    assert_eq!(health.overall_status, "degraded");
    let receipts =
        std::fs::read_to_string(policy.backup_root.join("receipts/restore-receipts.jsonl"))
            .unwrap();
    assert!(receipts.contains("\"status\":\"planned\""));
    assert!(receipts.contains("\"status\":\"completed\""));
}

#[test]
fn policy_rejects_backup_root_inside_live_data() {
    let root = TestDir::new();
    let data = root.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let policy = approved_policy(data.join("backups"));
    assert!(policy.validate(&data).is_err());
}

#[test]
fn retention_requires_newer_restore_and_never_deletes_last_generation() {
    let (root, db, mut policy) = fixture();
    policy.off_host_required = false;
    policy.policy_digest.clear();
    policy.policy_digest = digest_serializable(&policy).unwrap();
    let first = create_full_generation(&db, &policy, "retention-1", "test").unwrap();
    let second = create_full_generation(&db, &policy, "retention-2", "test").unwrap();
    let latest = create_full_generation(&db, &policy, "retention-3", "test").unwrap();
    let blocked = plan_retention(&policy).unwrap();
    assert!(blocked.candidate_generation_ids.is_empty());
    assert!(
        blocked
            .reasons
            .iter()
            .any(|reason| reason.contains("restore proof missing"))
    );

    let target = root.path().join("retention-restore/restored.sqlite");
    restore_generation(
        &policy.backup_root,
        &latest.generation_id,
        &target,
        policy.rto_seconds,
    )
    .unwrap();
    let approved = plan_retention(&policy).unwrap();
    assert!(
        approved
            .candidate_generation_ids
            .contains(&first.generation_id)
    );
    assert!(
        approved
            .candidate_generation_ids
            .contains(&second.generation_id)
    );
    assert!(
        !approved
            .candidate_generation_ids
            .contains(&latest.generation_id)
    );
    let receipt = execute_retention(&policy).unwrap();
    assert_eq!(receipt.status, "completed");
    assert_eq!(receipt.deleted_generation_ids.len(), 2);
    let remaining = std::fs::read_dir(policy.backup_root.join("generations"))
        .unwrap()
        .count();
    assert_eq!(remaining, 1);
    assert!(
        policy
            .backup_root
            .join("generations")
            .join(latest.generation_id)
            .is_dir()
    );
}

#[test]
fn retention_blocks_local_prune_without_required_off_host_settlement() {
    let (root, db, policy) = fixture();
    let first = create_full_generation(&db, &policy, "offhost-retention-1", "test").unwrap();
    let latest = create_full_generation(&db, &policy, "offhost-retention-2", "test").unwrap();
    restore_generation(
        &policy.backup_root,
        &latest.generation_id,
        &root.path().join("offhost-restore/restored.sqlite"),
        policy.rto_seconds,
    )
    .unwrap();
    let decision = plan_retention(&policy).unwrap();
    assert!(
        !decision
            .candidate_generation_ids
            .contains(&first.generation_id)
    );
    assert!(
        decision
            .reasons
            .iter()
            .any(|reason| reason.contains("off-host settlement missing"))
    );
}

#[test]
fn off_host_remote_policy_rejects_traversal_and_accepts_named_remote() {
    let root = TestDir::new();
    let data = root.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let mut policy = approved_policy(root.path().join("backup"));
    for invalid in [
        "r2:../escape",
        ":local/path",
        "r2:s3:https://example.invalid",
        "r2:prefix?credential=value",
    ] {
        policy.off_host_remote = Some(invalid.to_string());
        assert!(policy.validate(&data).is_err(), "accepted {invalid}");
    }
    policy.off_host_remote = Some("focusa-r2:backups/kh".to_string());
    assert!(policy.validate(&data).is_ok());
}

#[cfg(unix)]
#[test]
fn symlinked_backup_root_is_rejected() {
    use std::os::unix::fs::symlink;
    let (_root, db, mut policy) = fixture();
    let real = policy.backup_root.with_extension("real");
    std::fs::create_dir_all(&real).unwrap();
    symlink(&real, &policy.backup_root).unwrap();
    policy.min_free_bytes = 0;
    let error = create_full_generation(&db, &policy, "slot-link", "test")
        .unwrap_err()
        .to_string();
    assert!(error.contains("symlink"));
}

fn temporal_store(data: &Path) -> super::persistence_sqlite::SqlitePersistence {
    super::persistence_sqlite::SqlitePersistence::new(&crate::types::FocusaConfig {
        data_dir: data.display().to_string(),
        ..Default::default()
    })
    .unwrap()
}

fn schema_version(conn: &Connection) -> String {
    conn.query_row(
        "SELECT value FROM meta WHERE key='schema_version'",
        [],
        |row| row.get(0),
    )
    .unwrap()
}

fn fixture_work_item(root: &str, continuity: &str) -> super::temporal_work_items::WorkItem {
    use super::temporal_work_items::WorkItem;

    let now = chrono::Utc::now();
    WorkItem {
        item_id: "fixture-first".into(),
        project_root: root.into(),
        continuity_id: continuity.into(),
        title: "First item".into(),
        status: "in_progress".into(),
        revision: 2,
        estimate_ms: Some(60_000),
        created_at: now,
        started_at: Some(now),
        paused_at: None,
        completed_at: None,
        evidence_refs: vec!["evidence:before".into()],
        last_reason: Some("started".into()),
        idempotency_keys: vec!["fixture-create-1".into(), "fixture-start-1".into()],
    }
}

#[test]
fn native_full_and_experimental_incremental_cold_restore_exact_temporal_items() {
    use super::backup_contracts::{TemporalWorkItemCoverage, TemporalWorkItemRestoreCoverage};
    use super::temporal_work_items::WorkItem;
    use sha2::{Digest, Sha256};

    let temp = TestDir::new();
    let data = temp.path().join("data");
    let legacy = data.join("temporal-work-items");
    std::fs::create_dir_all(&legacy).unwrap();
    let policy = approved_policy(temp.path().join("backup"));
    let root = "/fixture/project";
    let continuity = "fixture-continuity";
    let legacy_file = legacy.join(format!(
        "{}.json",
        hex::encode(Sha256::digest(format!("{root}\0{continuity}")))
    ));
    let baseline = fixture_work_item(root, continuity);
    let now = baseline.created_at;
    let legacy_bytes = serde_json::to_vec(&[&baseline]).unwrap();
    std::fs::write(&legacy_file, &legacy_bytes).unwrap();
    let store = temporal_store(&data);
    let db = store.database_path();
    assert_eq!(schema_version(&Connection::open(&db).unwrap()), "7");
    let stale = store.read_temporal_work_items(root, continuity).unwrap();
    assert_eq!(stale.items.as_slice(), std::slice::from_ref(&baseline));
    let full = create_full_generation(&db, &policy, "temporal-full", "test").unwrap();
    let mut candidate = store.read_temporal_work_items(root, continuity).unwrap();
    candidate.items[0].status = "completed".into();
    candidate.items[0].completed_at = Some(now);
    candidate.items[0].revision += 1;
    candidate.items[0]
        .evidence_refs
        .push("evidence:after".into());
    candidate.items[0]
        .idempotency_keys
        .push("fixture-complete-1".into());
    candidate.items.push(WorkItem {
        item_id: "fixture-second".into(),
        title: "Second item".into(),
        status: "planned".into(),
        revision: 1,
        started_at: None,
        evidence_refs: vec!["evidence:new".into()],
        last_reason: None,
        idempotency_keys: vec!["fixture-create-2".into()],
        ..baseline.clone()
    });
    let latest = candidate.items.clone();
    assert!(store.commit_temporal_work_items(candidate).unwrap());
    assert!(!store.commit_temporal_work_items(stale).unwrap());
    let incremental =
        create_incremental_generation(&db, &policy, "temporal-incremental", "test").unwrap();
    let completed_full =
        create_full_generation(&db, &policy, "temporal-completed-full", "test").unwrap();
    drop(store);
    assert_eq!(std::fs::read(&legacy_file).unwrap(), legacy_bytes);
    assert_eq!(
        temporal_store(&data)
            .read_temporal_work_items(root, continuity)
            .unwrap()
            .items,
        latest
    );

    for (generation, expected) in [
        (full, vec![baseline]),
        (incremental, latest.clone()),
        (completed_full, latest),
    ] {
        assert_eq!(
            generation.temporal_work_item_coverage,
            Some(TemporalWorkItemCoverage::CanonicalSqliteV1)
        );
        let cold_dir = temp.path().join(&generation.slot_id);
        let receipt = restore_generation(
            &policy.backup_root,
            &generation.generation_id,
            &cold_dir.join("focusa.sqlite"),
            policy.rto_seconds,
        )
        .unwrap();
        assert_eq!(
            receipt.temporal_work_item_coverage,
            TemporalWorkItemRestoreCoverage::CanonicalSqliteV1
        );
        assert_eq!(
            receipt.restored_sha256.as_deref(),
            Some(generation.source_snapshot_sha256.as_str())
        );
        assert!(!cold_dir.join("temporal-work-items").exists());
        let recovered = temporal_store(&cold_dir);
        assert_eq!(
            recovered
                .read_temporal_work_items(root, continuity)
                .unwrap()
                .items,
            expected
        );
        assert!(
            recovered
                .read_temporal_work_items(root, "other-continuity")
                .unwrap()
                .items
                .is_empty()
        );
    }
}

#[test]
fn legacy_cold_start_and_rebackup_preserve_unknown_work_item_history() {
    use super::backup_contracts::{TemporalWorkItemCoverage, TemporalWorkItemRestoreCoverage};

    let temp = TestDir::new();
    let data = temp.path().join("origin");
    let db = temporal_store(&data).database_path();
    let conn = Connection::open(&db).unwrap();
    // Model the original schema on the disposable fixture; there is no sidecar.
    conn.execute_batch(
        "BEGIN; DROP TABLE temporal_work_item_scopes;
         DELETE FROM meta WHERE key = 'temporal_work_items_migrated_v1';
         UPDATE meta SET value='6' WHERE key='schema_version'; COMMIT;",
    )
    .unwrap();
    drop(conn);
    let policy = approved_policy(temp.path().join("backup"));
    let legacy = create_full_generation(&db, &policy, "legacy", "test").unwrap();
    assert_eq!(legacy.temporal_work_item_coverage, None);
    let cold = temp.path().join("cold-legacy");
    let cold_db = cold.join("focusa.sqlite");
    let receipt = restore_generation(
        &policy.backup_root,
        &legacy.generation_id,
        &cold_db,
        policy.rto_seconds,
    )
    .unwrap();
    assert_eq!(
        receipt.temporal_work_item_coverage,
        TemporalWorkItemRestoreCoverage::LegacyUnverified
    );
    assert!(!cold.join("temporal-work-items").exists());
    let (root, continuity) = ("/fixture/new", "cold-restore");
    let store = temporal_store(&cold);
    let mut candidate = store.read_temporal_work_items(root, continuity).unwrap();
    assert!(candidate.items.is_empty());
    let item = fixture_work_item(root, continuity);
    candidate.items.push(item.clone());
    assert!(store.commit_temporal_work_items(candidate).unwrap());
    drop(store);
    let restarted = temporal_store(&cold);
    let db = restarted.database_path();
    let full = create_full_generation(&db, &policy, "after-legacy-full", "test").unwrap();
    let incremental =
        create_incremental_generation(&db, &policy, "after-legacy-incr", "test").unwrap();
    for generation in [full, incremental] {
        assert_eq!(
            generation.temporal_work_item_coverage,
            Some(TemporalWorkItemCoverage::CanonicalStoreLegacyHistoryUnverified)
        );
        let destination = temp.path().join(&generation.slot_id);
        let receipt = restore_generation(
            &policy.backup_root,
            &generation.generation_id,
            &destination.join("focusa.sqlite"),
            policy.rto_seconds,
        )
        .unwrap();
        assert_eq!(
            receipt.temporal_work_item_coverage,
            TemporalWorkItemRestoreCoverage::CanonicalStoreLegacyHistoryUnverified
        );
        assert!(!destination.join("temporal-work-items").exists());
        assert_eq!(
            temporal_store(&destination)
                .read_temporal_work_items(root, continuity)
                .unwrap()
                .items
                .as_slice(),
            std::slice::from_ref(&item)
        );
    }
}

#[test]
fn legacy_work_item_import_is_atomic_for_malformed_and_wrong_scope_files() {
    use super::backup_contracts::TemporalWorkItemCoverage;
    use super::temporal_work_items::{has_coverage, migrate, snapshot_coverage};
    use sha2::{Digest, Sha256};

    for malformed in [true, false] {
        let (_temp, db, _) = fixture();
        let mut conn = Connection::open(&db).unwrap();
        conn.execute("UPDATE meta SET value='6' WHERE key='schema_version'", [])
            .unwrap();
        let data = db.parent().unwrap();
        let legacy = data.join("temporal-work-items");
        std::fs::create_dir(&legacy).unwrap();
        let mut entries = ["/fixture/one", "/fixture/two"].map(|root| {
            let continuity = "legacy";
            let digest = hex::encode(Sha256::digest(format!("{root}\0{continuity}")));
            (
                legacy.join(format!("{digest}.json")),
                fixture_work_item(root, continuity),
            )
        });
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let [(first_path, first), (second_path, second)] = entries;
        let first_bytes = serde_json::to_vec(&[&first]).unwrap();
        std::fs::write(&first_path, &first_bytes).unwrap();
        let broken_bytes = if malformed {
            b"[{}]".to_vec()
        } else {
            first_bytes.clone()
        };
        std::fs::write(&second_path, &broken_bytes).unwrap();
        let error = migrate(&mut conn, data, true).unwrap_err();
        let expected = if malformed {
            "missing field `item_id`"
        } else {
            "does not match its recorded scope"
        };
        assert!(format!("{error:#}").contains(expected), "{error:#}");
        assert!(!has_coverage(&conn).unwrap()); // neither the table nor the migration marker survived
        assert_eq!(schema_version(&conn), "6");
        let markers: i64 = conn
            .query_row(
                "SELECT count(*) FROM meta WHERE key LIKE 'temporal_work_items_%'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(markers, 0);
        assert_eq!(std::fs::read(first_path).unwrap(), first_bytes);
        assert_eq!(std::fs::read(&second_path).unwrap(), broken_bytes);
        std::fs::write(&second_path, serde_json::to_vec(&[&second]).unwrap()).unwrap();
        migrate(&mut conn, data, true).unwrap();
        assert_eq!(schema_version(&conn), "7");
        assert_eq!(
            snapshot_coverage(&conn).unwrap(),
            Some(TemporalWorkItemCoverage::CanonicalStoreLegacyHistoryUnverified)
        );
        for item in [first, second] {
            let json: String = conn.query_row("SELECT items_json FROM temporal_work_item_scopes WHERE project_root=?1 AND continuity_id=?2", [&item.project_root, &item.continuity_id], |row| row.get(0)).unwrap();
            assert_eq!(
                serde_json::from_str::<Vec<super::temporal_work_items::WorkItem>>(&json).unwrap(),
                vec![item]
            );
        }
    }
}

#[test]
fn canonical_v6_candidate_upgrades_without_reimporting_legacy_sidecars() {
    use super::temporal_work_items::migrate;

    let (_temp, db, _) = fixture();
    let data = db.parent().unwrap();
    let mut conn = Connection::open(&db).unwrap();
    migrate(&mut conn, data, true).unwrap();
    let item = fixture_work_item("/fixture/candidate", "candidate");
    let items_json = serde_json::to_string(&[&item]).unwrap();
    conn.execute_batch("UPDATE meta SET value='6' WHERE key='schema_version'")
        .unwrap();
    conn.execute(
        "INSERT INTO temporal_work_item_scopes (project_root, continuity_id, version, items_json)
         VALUES (?1, ?2, 3, '[{}]')",
        [&item.project_root, &item.continuity_id],
    )
    .unwrap();
    let error = migrate(&mut conn, data, true).unwrap_err();
    assert!(format!("{error:#}").contains("missing field `item_id`"));
    assert_eq!(schema_version(&conn), "6");
    conn.execute(
        "UPDATE temporal_work_item_scopes SET items_json=?1",
        [&items_json],
    )
    .unwrap();
    let legacy = data.join("temporal-work-items");
    std::fs::create_dir(&legacy).unwrap();
    let sidecar = legacy.join("invalid-stale-sidecar.json");
    std::fs::write(&sidecar, b"invalid stale sidecar").unwrap();

    for _ in 0..2 {
        migrate(&mut conn, data, true).unwrap();
        assert_eq!(schema_version(&conn), "7");
        let row: (i64, String) = conn
            .query_row(
                "SELECT version, items_json FROM temporal_work_item_scopes",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(row, (3, items_json.clone()));
        assert_eq!(std::fs::read(&sidecar).unwrap(), b"invalid stale sidecar");
    }
}

#[test]
fn v7_without_canonical_coverage_never_reimports_legacy_sidecars() {
    use super::temporal_work_items::{has_coverage, migrate};

    let (_temp, db, _) = fixture();
    let data = db.parent().unwrap();
    let mut conn = Connection::open(&db).unwrap();
    conn.execute_batch("UPDATE meta SET value='7' WHERE key='schema_version'")
        .unwrap();
    let legacy = data.join("temporal-work-items");
    std::fs::create_dir(&legacy).unwrap();
    let sidecar = legacy.join("stale-sidecar.json");
    std::fs::write(&sidecar, b"[]").unwrap();
    let error = migrate(&mut conn, data, true).unwrap_err();
    assert!(format!("{error:#}").contains("SQLite schema 7 requires canonical"));
    assert_eq!(schema_version(&conn), "7");
    assert!(!has_coverage(&conn).unwrap());
    assert_eq!(std::fs::read(&sidecar).unwrap(), b"[]");
}

#[test]
fn reused_slot_must_match_source_temporal_work_item_coverage() {
    use super::backup_io::file_identity;
    use super::temporal_work_items::migrate;

    let (_root, db, policy) = fixture();
    let mut conn = Connection::open(&db).unwrap();
    conn.execute("UPDATE meta SET value='6' WHERE key='schema_version'", [])
        .unwrap();
    let data = db.parent().unwrap();
    let clear_coverage = |conn: &Connection| {
        // Test-only rollback. SQLite retains the freed table page, so the
        // inode and file length that key a slot stay unchanged.
        conn.execute_batch(
            "BEGIN; DROP TABLE temporal_work_item_scopes;
             DELETE FROM meta WHERE key = 'temporal_work_items_migrated_v1';
             UPDATE meta SET value='6' WHERE key='schema_version';
             COMMIT; PRAGMA wal_checkpoint(TRUNCATE);",
        )
        .unwrap();
    };
    migrate(&mut conn, data, false).unwrap();
    clear_coverage(&conn);
    let source_identity = file_identity(&db).unwrap();
    for (kind, create) in [
        (
            "full",
            create_full_generation as fn(&Path, &BackupPolicy, &str, &str) -> _,
        ),
        ("incremental", create_incremental_generation),
    ] {
        let legacy_slot = format!("legacy-{kind}");
        let canonical_slot = format!("canonical-{kind}");
        let legacy = create(&db, &policy, &legacy_slot, "test").unwrap();
        assert!(legacy.temporal_work_item_coverage.is_none());
        assert_eq!(
            create(&db, &policy, &legacy_slot, "test")
                .unwrap()
                .generation_id,
            legacy.generation_id
        );

        migrate(&mut conn, data, false).unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
        assert_eq!(file_identity(&db).unwrap(), source_identity);
        assert!(
            create(&db, &policy, &legacy_slot, "test")
                .unwrap_err()
                .to_string()
                .contains("different temporal work-item coverage")
        );
        let canonical = create(&db, &policy, &canonical_slot, "test").unwrap();
        assert!(canonical.temporal_work_item_coverage.is_some());
        assert_eq!(
            create(&db, &policy, &canonical_slot, "test")
                .unwrap()
                .generation_id,
            canonical.generation_id
        );

        clear_coverage(&conn);
        assert_eq!(file_identity(&db).unwrap(), source_identity);
        assert!(
            create(&db, &policy, &canonical_slot, "test")
                .unwrap_err()
                .to_string()
                .contains("different temporal work-item coverage")
        );
    }
}

#[test]
fn unmigrated_sidecars_block_both_native_generation_paths() {
    let (_root, db, policy) = fixture();
    let legacy = db.parent().unwrap().join("temporal-work-items");
    std::fs::create_dir(&legacy).unwrap();
    std::fs::write(legacy.join("unmigrated.json"), b"[]").unwrap();
    for result in [
        create_full_generation(&db, &policy, "legacy-full", "test"),
        create_incremental_generation(&db, &policy, "legacy-incremental", "test"),
    ] {
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("would omit legacy temporal work items")
        );
    }
}

#[test]
fn restore_distinguishes_legacy_artifacts_and_rejects_missing_advertised_coverage() {
    use super::backup_contracts::{
        BackupRestoreReceipt, TemporalWorkItemCoverage, TemporalWorkItemRestoreCoverage,
    };

    let (root, db, policy) = fixture();
    let mut manifest = create_full_generation(&db, &policy, "legacy", "test").unwrap();
    let generation = policy
        .backup_root
        .join("generations")
        .join(&manifest.generation_id);
    let manifest_path = generation.join("manifest.json");
    let serialized: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    assert!(serialized.get("temporal_work_item_coverage").is_none());
    let legacy = restore_generation(
        &policy.backup_root,
        &manifest.generation_id,
        &root.path().join("legacy.sqlite"),
        policy.rto_seconds,
    )
    .unwrap();
    assert_eq!(
        legacy.temporal_work_item_coverage,
        TemporalWorkItemRestoreCoverage::LegacyUnverified
    );

    manifest.temporal_work_item_coverage = Some(TemporalWorkItemCoverage::CanonicalSqliteV1);
    manifest.manifest_sha256 = digest_serializable(&manifest).unwrap();
    std::fs::write(manifest_path, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
    let target = root.path().join("missing-cover.sqlite");
    let error = restore_generation(
        &policy.backup_root,
        &manifest.generation_id,
        &target,
        policy.rto_seconds,
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("missing the advertised temporal work-item coverage")
    );
    assert!(!target.exists());
    let receipts =
        std::fs::read_to_string(policy.backup_root.join("receipts/restore-receipts.jsonl"))
            .unwrap();
    let receipt: BackupRestoreReceipt =
        serde_json::from_str(receipts.lines().last().unwrap()).unwrap();
    assert_eq!(receipt.status, "failed");
    assert_eq!(receipt.rto_status, "unproven");
    assert_eq!(
        receipt.temporal_work_item_coverage,
        TemporalWorkItemRestoreCoverage::Unverified
    );
}

#[test]
fn native_generations_reject_invalid_temporal_work_item_records() {
    use super::temporal_work_items::migrate;

    let (_root, db, policy) = fixture();
    let mut conn = Connection::open(&db).unwrap();
    migrate(&mut conn, db.parent().unwrap(), true).unwrap();
    conn.execute(
        "INSERT INTO temporal_work_item_scopes (project_root, continuity_id, version, items_json)
         VALUES (?1, ?2, 1, ?3)",
        rusqlite::params!["/fixture", "fixture-continuity", "[{}]"],
    )
    .unwrap();
    drop(conn);

    for result in [
        create_full_generation(&db, &policy, "invalid-full", "test"),
        create_incremental_generation(&db, &policy, "invalid-incremental", "test"),
    ] {
        let error = result.unwrap_err();
        assert!(
            format!("{error:#}").contains("missing field `item_id`"),
            "{error:#}"
        );
    }
    assert_eq!(
        std::fs::read_dir(policy.backup_root.join("generations"))
            .unwrap()
            .count(),
        0
    );
}
