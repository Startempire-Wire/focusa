//! Daemon runtime — single-writer event loop.
//!
//! Source: G1-detail-03-runtime-daemon.md
//!
//! Startup sequence:
//!   1. Load config
//!   2. Ensure directories (persistence)
//!   3. Load state snapshot (or create fresh)
//!   4. Open event log
//!   5. Enter event loop
//!
//! Event loop (per action):
//!   1. Receive Action from mpsc channel
//!   2. Translate Action → FocusaEvent(s)
//!   3. For each event: call reducer(state, event)
//!   4. Persist: save state snapshot + append event log
//!   5. Run intuition engine observers
//!   6. Drain intuition signals → IngestSignal actions
//!
//! Shutdown:
//!   - Flush persistence
//!   - Close event log cleanly

use crate::intuition::engine::IntuitionEngine;
use anyhow::Context;

const ACTIVE_TURN_TTL_SECS: i64 = 1800;
// `bd ready` is a subprocess-backed graph query; keep selection bounded while
// allowing normal loaded-host latency instead of false-degrading at 750 ms.
const WORK_ITEM_PROVIDER_SELECTION_TIMEOUT_MS: u64 = 3_000;
const LARGE_STATE_STACK_BYTES: usize = 32 * 1024 * 1024;

fn run_on_large_state_stack<T, F>(label: &str, operation: F) -> anyhow::Result<T>
where
    T: Send,
    F: FnOnce() -> T + Send,
{
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name(format!("focusa-state-{label}"))
            .stack_size(LARGE_STATE_STACK_BYTES)
            .spawn_scoped(scope, operation)
            .map_err(|error| anyhow::anyhow!("start {label} state worker: {error}"))?
            .join()
            .map_err(|_| anyhow::anyhow!("{label} state worker panicked"))
    })
}

fn clone_state_on_large_stack(state: &FocusaState) -> anyhow::Result<FocusaState> {
    run_on_large_state_stack("clone", || state.clone())
}

fn intuition_signal_event(signal: Signal) -> FocusaEvent {
    FocusaEvent::IntuitionSignalObserved {
        signal_id: signal.id,
        signal_type: signal.kind,
        severity: "info".into(),
        summary: signal.summary,
        related_frame_id: signal.frame_context,
    }
}

fn replay_durable_tail(
    persistence: &Persistence,
    machine_id: &str,
    mut state: FocusaState,
    mut event_sequence: u64,
) -> anyhow::Result<(FocusaState, u64, usize)> {
    let mut replayed = 0usize;
    loop {
        let records = persistence.durable_events_after(event_sequence, 1_000)?;
        if records.is_empty() {
            break;
        }
        for record in records {
            if record.sequence != event_sequence + 1 {
                anyhow::bail!(
                    "durable replay gap: expected sequence {}, found {}",
                    event_sequence + 1,
                    record.sequence
                );
            }
            let entry: EventLogEntry = serde_json::from_value(record.payload)
                .context("decode durable event during checkpoint replay")?;
            let historical_machine = entry.machine_id.as_deref().or(Some(machine_id));
            let reduction = run_on_large_state_stack("replay", || {
                reducer::reduce_recorded(
                    state.clone(),
                    &entry,
                    historical_machine,
                    record.thread_id,
                )
            })?
            .context("reduce durable event during checkpoint replay")?;
            state = reduction.new_state;
            event_sequence = record.sequence;
            replayed += 1;
        }
    }
    Ok((state, event_sequence, replayed))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SecondaryClosureAuditVerdict {
    Approved,
    Rejected { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SecondaryClosureProvider {
    label: &'static str,
    endpoint: &'static str,
    api_key: String,
    model: String,
}

#[derive(Debug, Clone, Default)]
struct SecondaryLoopClosureReplayEvidence {
    replay_events_scanned: u64,
    secondary_loop_outcome_events: u64,
    comparative_improvement_pairs: u64,
    task_pair_observed: bool,
    task_pair_correlation_id: Option<String>,
}

use crate::reducer::{self, ReducerError};
use crate::reference::store::ReferenceStore;
use crate::runtime::events::create_entry;
use crate::runtime::persistence_actor::PersistenceActor;
use crate::runtime::persistence_sqlite::SqlitePersistence as Persistence;
use crate::semantic_migration::SemanticStoreState;
use crate::types::*;
use crate::work_item::{
    BdAdapter, ClaimStorage, ClosureAuditLog, ClosureAuthorityContext, ClosureBlock, ClosureClaim,
    ClosureKind, EvidenceCitation, EvidenceKind, Lifecycle, LifecycleStage, NoneAdapter,
    ProviderAdapter, ProviderSweeper, WorkItem, WorkItemProvider, WorkItemQuery, WorkItemRef,
    evaluate_readiness,
};
use crate::workers::{executor, priority_queue};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;
use tokio::sync::{Mutex, RwLock, mpsc};
use uuid::Uuid;

fn safe_beads_project_root(project_root: &str) -> bool {
    let root = project_root.trim().trim_end_matches('/');
    !root.is_empty()
        && !matches!(
            root,
            "/" | "/root" | "/home" | "/tmp" | "/var" | "/usr" | "/opt"
        )
        && root
            .strip_prefix("/home/")
            .is_none_or(|rest| rest.contains('/'))
}

fn beads_issue_exists(project_root: &str, beads_issue_id: &str) -> bool {
    let issue_id = beads_issue_id.trim();
    if issue_id.is_empty() || !safe_beads_project_root(project_root) {
        return false;
    }
    let issue_paths = [
        Path::new(project_root).join(".beads/issues.jsonl"),
        Path::new(project_root).join(".git/beads-worktrees/beads-sync/.beads/issues.jsonl"),
    ];
    issue_paths.iter().any(|path| {
        let Ok(contents) = std::fs::read_to_string(path) else {
            return false;
        };
        contents.lines().any(|line| {
            serde_json::from_str::<Value>(line)
                .ok()
                .and_then(|value| {
                    value
                        .get("id")
                        .and_then(|id| id.as_str())
                        .map(str::to_string)
                })
                .as_deref()
                == Some(issue_id)
        })
    })
}

/// Operator-visible semantic persistence health. `Ready` is reported only
/// after version and replay integrity checks succeed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SemanticPersistenceHealth {
    Ready,
    Degraded(String),
    MigrationRequired { found: u32, supported: u32 },
    QuarantinedFutureVersion { found: u32, supported: u32 },
}

impl From<SemanticStoreState> for SemanticPersistenceHealth {
    fn from(state: SemanticStoreState) -> Self {
        match state {
            SemanticStoreState::Ready => Self::Ready,
            SemanticStoreState::Degraded { reason } => Self::Degraded(reason),
            SemanticStoreState::MigrationRequired { found, supported } => {
                Self::MigrationRequired { found, supported }
            }
            SemanticStoreState::QuarantinedFutureVersion { found, supported } => {
                Self::QuarantinedFutureVersion { found, supported }
            }
        }
    }
}

/// The main daemon handle.
pub struct Daemon {
    config: FocusaConfig,
    state: FocusaState,
    /// This daemon's machine ID (for ownership enforcement).
    machine_id: String,
    current_instance_id: Option<Uuid>,
    current_thread_id: Option<Uuid>,
    /// Shared state handle — written after every successful reduction so the API
    /// server (and any other reader) always sees current state.
    shared_state: Arc<RwLock<FocusaState>>,
    /// Serializes canonical state writers across daemon actions and sync API routes.
    write_serial_lock: Arc<Mutex<()>>,
    /// Monotonic signal for API routes that mutate shared state outside the daemon reducer.
    external_mutation_epoch: Arc<AtomicU64>,
    observed_external_mutation_epoch: u64,
    persistence: Persistence,
    /// Shared bounded single-writer used by daemon and API routes.
    persistence_actor: Option<PersistenceActor>,
    ecs: ReferenceStore,
    intuition: IntuitionEngine,
    /// ASCC checkpoints per frame (G1-07-ascc).
    /// Persisted via state snapshot; keyed by frame_id.
    checkpoints: std::collections::HashMap<Uuid, crate::types::CheckpointRecord>,
    /// Cache store (docs/18-19).
    cache: crate::cache::CacheStore,
    /// Receive signals from the intuition engine.
    signal_rx: mpsc::Receiver<Signal>,
    command_tx: mpsc::Sender<Action>,
    command_rx: mpsc::Receiver<Action>,
    worker_tx: priority_queue::PrioritySender,
    worker_rx: priority_queue::PriorityReceiver,
    event_bus: Option<crate::runtime::event_bus::EventBus>,
    /// Monotonic timestamp of the last committed full Focus Gate projection
    /// checkpoint. Between checkpoints the gate state stays in hot state and is
    /// re-derived by pipeline runs; only surfacing commits bypass the throttle.
    last_gate_checkpoint: Option<std::time::Instant>,
}

impl Daemon {
    /// Create a new daemon, initializing persistence and loading saved state.
    ///
    /// `shared_state` is the read handle that the API server uses. The daemon
    /// writes to it after every successful reduction.
    pub fn new(
        config: FocusaConfig,
        shared_state: Arc<RwLock<FocusaState>>,
        write_serial_lock: Arc<Mutex<()>>,
        external_mutation_epoch: Arc<AtomicU64>,
    ) -> anyhow::Result<Self> {
        let persistence = Persistence::new(&config)?;
        // Privacy: purge expired, unpaired connect_sessions at startup so
        // partial MAC keys (mac_nonce/mac_pubkey/mac_callback) don't accumulate
        // across daemon runs.
        match persistence.cleanup_expired_connect_sessions() {
            Ok(n) if n > 0 => tracing::info!(
                removed = n,
                "startup: purged expired unpaired connect_sessions"
            ),
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "startup: connect_sessions cleanup failed"),
        }
        let ecs_root = persistence.data_dir.join("ecs");
        let ecs = ReferenceStore::new(ecs_root)?;

        // Load the latest bounded checkpoint, then deterministically replay the
        // append-only durable tail. Existing databases receive a migration
        // baseline at their current ledger tail, so no pre-upgrade event is
        // applied twice.
        let machine_id = persistence.machine_id()?;
        let (state, event_sequence) = match persistence.load_state_with_event_sequence()? {
            Some(loaded) => loaded,
            None => (
                FocusaState::default(),
                persistence.latest_durable_event_sequence()?,
            ),
        };
        let (state, _, replayed) =
            replay_durable_tail(&persistence, &machine_id, state, event_sequence)?;
        if replayed > 0 {
            tracing::info!(replayed, "replayed durable events after state checkpoint");
        }

        // Sync loaded state immediately so the API sees it before run() is called.
        {
            let mut shared = shared_state.try_write().map_err(|_| {
                anyhow::anyhow!(
                    "shared Focusa state write lock unavailable during daemon construction"
                )
            })?;
            *shared = state.clone();
        }

        // Intuition engine signal channel (bounded, non-blocking sender).
        let (signal_tx, signal_rx) = mpsc::channel(64);
        let intuition = IntuitionEngine::new(signal_tx);

        let (command_tx, command_rx) = mpsc::channel(256);
        let (worker_tx, worker_rx) = priority_queue::priority_channel(config.worker_queue_size);

        Ok(Self {
            config,
            state,
            machine_id,
            current_instance_id: None,
            current_thread_id: None,
            shared_state,
            write_serial_lock,
            observed_external_mutation_epoch: external_mutation_epoch.load(Ordering::Acquire),
            external_mutation_epoch,
            persistence,
            persistence_actor: None,
            ecs,
            intuition,
            signal_rx,
            command_tx,
            command_rx,
            worker_tx,
            worker_rx,
            checkpoints: std::collections::HashMap::new(),
            cache: crate::cache::CacheStore::new(),
            event_bus: None,
            last_gate_checkpoint: None,
        })
    }

    /// Get a clone of the command sender (for API server, CLI, etc.).
    pub fn command_sender(&self) -> mpsc::Sender<Action> {
        self.command_tx.clone()
    }

    /// Get a clone of the persistence handle (for API server sync routes).
    pub fn persistence(&self) -> Persistence {
        self.persistence.clone()
    }

    /// Attach the process-wide bounded persistence actor before the event loop starts.
    pub fn attach_persistence_actor(&mut self, actor: PersistenceActor) {
        self.persistence_actor = Some(actor);
    }

    /// Attach an in-process event bus (used for SSE).
    pub fn attach_event_bus(&mut self, bus: crate::runtime::event_bus::EventBus) {
        self.event_bus = Some(bus);
    }

    async fn persist_reducer_batch(
        &self,
        entries: Vec<EventLogEntry>,
        checkpoint: bool,
    ) -> anyhow::Result<()> {
        let state = clone_state_on_large_stack(&self.state)?;
        if let Some(actor) = &self.persistence_actor {
            // A state-only mutation has no event tail to replay and therefore
            // is always a durable checkpoint even on the ordinary path.
            if checkpoint || entries.is_empty() {
                actor.persist_checkpoint(entries, state).await
            } else {
                actor.persist_ordinary(entries, state).await
            }
        } else {
            // Test/embedded fallback preserves ordering while staying off Tokio workers.
            let persistence = self.persistence.clone();
            tokio::task::spawn_blocking(move || {
                persistence.persist_event_batch_and_state(&entries, &state)
            })
            .await
            .map_err(|error| anyhow::anyhow!("persistence worker join failed: {error}"))?
        }
    }

    /// Run the main event loop. Blocks until the command channel is closed.
    pub async fn run(&mut self) -> anyhow::Result<()> {
        self.run_with_shutdown_signal(std::future::pending()).await
    }

    /// Run until either the command channel closes or the exact daemon
    /// lifecycle requests shutdown. Both paths execute the same final durable
    /// persistence flush before returning.
    pub async fn run_until_shutdown(
        &mut self,
        mut shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> anyhow::Result<()> {
        self.run_with_shutdown_signal(async move {
            let already_requested = *shutdown.borrow();
            if !already_requested {
                let _ = shutdown.wait_for(|requested| *requested).await;
            }
        })
        .await
    }

    /// Processes actions from the command channel and runs a periodic
    /// decay tick every 30 seconds (pressure decay + rule weight decay).
    async fn run_with_shutdown_signal<F>(&mut self, shutdown: F) -> anyhow::Result<()>
    where
        F: std::future::Future<Output = ()>,
    {
        tokio::pin!(shutdown);
        tracing::info!("Focusa daemon starting (version {})", self.state.version);

        // Seed default constitution on first start (docs/16 §2-§6).
        crate::constitution::seed_default(&mut self.state.constitution);

        // Ensure confidence calibration table exists (§10B.3 Gap 6).
        if let Err(e) = self.persistence.ensure_calibration_table() {
            tracing::warn!("Failed to create calibration table: {}", e);
        }

        // Startup seeding: Mem0 memories + wiki skills into semantic memory.
        // Runs on every daemon start (not just SessionStarted) so restarts re-seed.
        {
            let cmd_tx = self.command_tx.clone();
            tokio::spawn(async move {
                // Mem0 seeding
                let client = reqwest::Client::new();
                if let Ok(Ok(resp)) = tokio::time::timeout(
                    std::time::Duration::from_secs(15),
                    client.post("http://127.0.0.1:8200/v1/search")
                        .json(&serde_json::json!({"query": "wirebot context", "namespace": "wirebot_verious", "limit": 5}))
                        .send(),
                ).await
                    && let Ok(data) = resp.json::<serde_json::Value>().await
                        && let Some(results) = data.get("results").and_then(|v| v.as_array()) {
                            for (i, mem) in results.iter().enumerate().take(5) {
                                if let Some(text) = mem.get("memory").and_then(|v| v.as_str()) {
                                    let _ = cmd_tx.send(crate::types::Action::UpsertSemantic {
                                        key: format!("mem0.startup.{}", i),
                                        value: text.to_string(),
                                        source: crate::types::MemorySource::Mem0,
                                    }).await;
                                }
                            }
                            tracing::info!(count = results.len().min(5), "Startup: Mem0 memories seeded");
                        }

                // Wiki skill seeding via GraphQL
                let wiki_api_key = std::env::var("WIKI_API_KEY").unwrap_or_default();
                if !wiki_api_key.is_empty() {
                    let gql = serde_json::json!({
                        "query": "{ pages { list(limit: 10, tags: [\"skill\"]) { id title path } } }"
                    });
                    if let Ok(Ok(resp)) = tokio::time::timeout(
                        std::time::Duration::from_secs(3),
                        client
                            .post("http://127.0.0.1:7325/graphql")
                            .header("Authorization", format!("Bearer {}", wiki_api_key))
                            .json(&gql)
                            .send(),
                    )
                    .await
                        && let Ok(data) = resp.json::<serde_json::Value>().await
                        && let Some(pages) =
                            data.pointer("/data/pages/list").and_then(|v| v.as_array())
                    {
                        for page in pages.iter().take(10) {
                            let title = page.get("title").and_then(|v| v.as_str()).unwrap_or("");
                            let path = page.get("path").and_then(|v| v.as_str()).unwrap_or("");
                            if !title.is_empty() {
                                let _ = cmd_tx
                                    .send(crate::types::Action::UpsertSemantic {
                                        key: format!(
                                            "wiki.skill.{}",
                                            title.to_lowercase().replace(' ', "_")
                                        ),
                                        value: format!("Skill: {} (wiki:{})", title, path),
                                        source: crate::types::MemorySource::Worker,
                                    })
                                    .await;
                            }
                        }
                        tracing::info!(count = pages.len(), "Startup: wiki skills seeded");
                    }
                }

                // Graph relation seeding: query Mem0 /v1/graph for entity relations (§14 Phase 4.2)
                if let Ok(Ok(resp)) = tokio::time::timeout(
                    std::time::Duration::from_secs(5),
                    client.post("http://127.0.0.1:8200/v1/graph")
                        .json(&serde_json::json!({"query": "wirebot projects skills", "entity": "wirebot"}))
                        .send(),
                ).await
                    && let Ok(data) = resp.json::<serde_json::Value>().await
                        && let Some(relations) = data.get("relations").and_then(|v| v.as_array()) {
                            for (i, rel) in relations.iter().enumerate().take(5) {
                                let rel_str = serde_json::to_string(rel).unwrap_or_default();
                                if !rel_str.is_empty() && rel_str != "null" {
                                    let _ = cmd_tx.send(crate::types::Action::UpsertSemantic {
                                        key: format!("graph.relation.{}", i),
                                        value: rel_str,
                                        source: crate::types::MemorySource::Mem0,
                                    }).await;
                                }
                            }
                            if !relations.is_empty() {
                                tracing::info!(count = relations.len(), "Startup: graph relations seeded");
                            }
                        }
            });
        }

        let decay_enabled = std::env::var("FOCUSA_NO_DECAY_TICK")
            .ok()
            .map(|v| !matches!(v.as_str(), "1" | "true" | "yes"))
            .unwrap_or(true);
        if !decay_enabled {
            tracing::info!("focusa-daemon: FOCUSA_NO_DECAY_TICK set; memory decay tick disabled");
        }
        let mut decay_interval = tokio::time::interval(std::time::Duration::from_secs(30));
        // Don't fire immediately on startup — first tick is a no-op.
        decay_interval.tick().await;

        // Guardian health check interval (every 5 minutes).
        let mut guardian_interval = tokio::time::interval(std::time::Duration::from_secs(300));
        guardian_interval.tick().await;

        // Spec 176 §L4 provider closure sweeper (every 5 minutes).
        let mut sweep_interval = tokio::time::interval(std::time::Duration::from_secs(300));
        sweep_interval.tick().await;

        loop {
            tokio::select! {
                _ = &mut shutdown => {
                    tracing::info!("exact daemon shutdown requested");
                    break;
                }
                action = self.command_rx.recv() => {
                    match action {
                        Some(action) => {
                            if let Err(e) = self.process_action(action).await {
                                tracing::error!("Action processing failed: {}", e);
                            }
                            self.drain_intuition_signals().await;
                            self.run_gate_pipeline().await;
                        }
                        None => break, // Channel closed.
                    }
                }
                job = self.worker_rx.recv() => {
                    if let Some(job) = job {
                        if let Err(e) = self.handle_worker_job(job).await {
                            tracing::error!("Worker job failed: {}", e);
                        }
                        self.drain_intuition_signals().await;
                        self.run_gate_pipeline().await;
                    }
                }
                _ = decay_interval.tick() => {
                    // Periodic decay tick — reduces candidate pressure and rule weights.
                    // Gated by FOCUSA_NO_DECAY_TICK (set early in main loop so this matches).
                    if decay_enabled {
                        if let Err(e) = self.process_action(Action::DecayTick).await {
                            tracing::debug!("Decay tick failed: {}", e);
                        }
                    }

                    // Emit temporal signals per G1-detail-06 UPDATE §Time as First-Class Signal.
                    self.emit_temporal_signals().await;

                    // Run gate pipeline after decay to re-check surfacing thresholds.
                    self.run_gate_pipeline().await;
                }
                _ = guardian_interval.tick() => {
                    // Guardian health check — emit signals for degraded services (§9.11 JARVIS Domain 5).
                    self.check_guardian_health().await;
                }
                _ = sweep_interval.tick() => {
                    // Spec 176 §L4 — no provider lie persists past one sweep interval.
                    self.run_provider_closure_sweep().await;
                }
            }
        }

        // Channel closed — flush final state.
        tracing::info!("Focusa daemon shutting down");
        self.persist_shutdown_checkpoint().await?;
        tracing::info!("Focusa daemon shutdown persistence flush complete");
        Ok(())
    }

    /// Final persistence uses the same serialization boundary as API writes.
    /// Otherwise a stale daemon snapshot can overwrite acknowledged API state.
    async fn persist_shutdown_checkpoint(&mut self) -> anyhow::Result<()> {
        let write_serial_lock = Arc::clone(&self.write_serial_lock);
        let _write_guard = write_serial_lock.lock().await;
        self.reconcile_external_state().await;
        anyhow::ensure!(
            self.observed_external_mutation_epoch
                == self.external_mutation_epoch.load(Ordering::Acquire),
            "shutdown checkpoint could not adopt external state; refusing stale persistence"
        );
        self.persist_reducer_batch(Vec::new(), true).await
    }

    /// Translate an Action to event(s), reduce, persist, observe.
    async fn process_action(&mut self, action: Action) -> anyhow::Result<()> {
        let write_serial_lock = Arc::clone(&self.write_serial_lock);
        {
            let _reconcile_guard = write_serial_lock.lock().await;
            self.reconcile_external_state().await;
        }

        // Translation can perform bounded provider/tool I/O. Never hold the
        // canonical write lock across that I/O: direct API writers such as
        // Workpoint checkpoint and Work Loop context must remain responsive.
        // Intuition/Guardian signals are the daemon's hottest periodic path.
        // Translate them directly so a small signal does not instantiate the
        // very large general Action translator future on Tokio's core stack.
        let events = match &action {
            Action::IngestSignal { signal } => vec![intuition_signal_event(signal.clone())],
            _ => self.translate_action(action.clone()).await?,
        };

        let _write_guard = write_serial_lock.lock().await;
        // Direct API writes may have landed while translation was in flight.
        // Reconcile again so reducer application uses the latest canonical state.
        self.reconcile_external_state().await;

        // Recovery/checkpoint boundaries acknowledge durable persistence; ordinary
        // events enqueue and may coalesce while preserving event-log ordering.
        let persistence_checkpoint = matches!(
            &action,
            Action::CloseSession { .. }
                | Action::CheckpointFrame { .. }
                | Action::CompactContext { .. }
                | Action::CheckpointContinuousLoop { .. }
                | Action::StopContinuousWork { .. }
                | Action::StoreArtifact { .. }
                | Action::UpdateCheckpointDelta { .. }
        );

        // Track whether this action touches the focus stack (for observe_stack).
        let is_stack_action = matches!(
            action,
            Action::PushFrame { .. } | Action::PopFrame { .. } | Action::SetActiveFrame { .. }
        );

        for event in events {
            let is_intuition_signal = matches!(&event, FocusaEvent::IntuitionSignalObserved { .. });
            // Determine thread_id for ownership enforcement.
            // current_thread_id is set during ThreadAttach actions.
            let thread_id = self.current_thread_id;

            // Capture once: reduction and replay use the same existing event clock/identity.
            let recorded_entry = create_entry(event.clone(), SignalOrigin::Daemon, None);
            let reduction = run_on_large_state_stack("reduce", || {
                reducer::reduce_recorded(
                    self.state.clone(),
                    &recorded_entry,
                    Some(&self.machine_id),
                    thread_id,
                )
            })?;
            match reduction {
                Ok(result) => {
                    self.state = result.new_state;

                    let mut persistence_entries = result
                        .emitted_events
                        .iter()
                        .enumerate()
                        .map(|(index, emitted)| {
                            let mut entry = if index == 0 {
                                recorded_entry.clone()
                            } else {
                                EventLogEntry::with_temporal(
                                    emitted.clone(),
                                    SignalOrigin::Daemon,
                                    None,
                                    recorded_entry.temporal.clone(),
                                )
                            };
                            entry.event = emitted.clone();
                            entry.instance_id = self.current_instance_id;
                            entry.thread_id = self.current_thread_id;
                            entry.session_id = self.state.session.as_ref().map(|s| s.session_id);
                            entry
                        })
                        .collect::<Vec<_>>();

                    // Intuition: observe turn completions for signals.
                    let secondary_boundary_reason = Self::secondary_loop_boundary_reason(
                        &self.state.work_loop.decision_context,
                        &self.state.work_loop.pause_flags,
                    );
                    let secondary_loop_allowed = secondary_boundary_reason.is_none();

                    if let FocusaEvent::TurnCompleted {
                        ref turn_id,
                        ref assistant_output,
                        ref raw_user_input,
                        ref errors,
                        ref prompt_tokens,
                        ref completion_tokens,
                        ..
                    } = event
                    {
                        let frame_id = self.state.focus_stack.active_id;
                        if let Some(output) = assistant_output.as_deref()
                            && !output.is_empty()
                        {
                            self.intuition.observe_turn(frame_id, output);
                        }
                        for err in errors {
                            self.intuition.observe_turn(frame_id, err);
                        }

                        // Background workers: enqueue jobs per G1-10-workers.
                        // Workers are advisory — results flow through
                        // apply_worker_result → FocusStateDelta / gate signals.
                        self.enqueue_turn_workers(
                            turn_id,
                            frame_id,
                            assistant_output.as_deref(),
                            raw_user_input.as_deref(),
                            errors,
                        )
                        .await;

                        if let Some(reason) = secondary_boundary_reason {
                            self.append_trace_event(
                                "scope_verified",
                                serde_json::json!({
                                    "turn_id": turn_id,
                                    "secondary_loop_allowed": false,
                                    "reason": reason,
                                }),
                            );
                            self.append_trace_event(
                                "scope_failure_recorded",
                                serde_json::json!({
                                    "turn_id": turn_id,
                                    "failure_kind": "secondary_loop_boundary",
                                    "reason": reason,
                                }),
                            );
                        }

                        // POST-TURN EVALUATION: async LLM quality assessment (§11.8).
                        // At R0: sample every 3rd turn. At R1+: every turn.
                        {
                            let rfm_level = self.state.rfm.level;
                            let should_evaluate = rfm_level >= crate::types::RfmLevel::R1
                                || self.state.telemetry.total_events.is_multiple_of(3);

                            if should_evaluate && secondary_loop_allowed {
                                let eval_user = raw_user_input.clone().unwrap_or_default();
                                let eval_assist = assistant_output.clone().unwrap_or_default();
                                let eval_errors = errors.clone();
                                let eval_cmd_tx = self.command_tx.clone();
                                let eval_frame_id = frame_id;
                                // Collect active constraints for violation check
                                let active_constraints: Vec<String> = frame_id
                                    .and_then(|fid| {
                                        self.state.focus_stack.frames.iter().find(|f| f.id == fid)
                                    })
                                    .map(|f| f.focus_state.constraints.clone())
                                    .unwrap_or_default();
                                let active_decisions: Vec<String> = frame_id
                                    .and_then(|fid| {
                                        self.state.focus_stack.frames.iter().find(|f| f.id == fid)
                                    })
                                    .map(|f| f.focus_state.decisions.clone())
                                    .unwrap_or_default();
                                tokio::spawn(async move {
                                    let api_key =
                                        std::env::var("MINIMAX_API_KEY").unwrap_or_default();
                                    if api_key.is_empty() || eval_assist.is_empty() {
                                        return;
                                    }

                                    let prompt = format!(
                                        r#"Evaluate this AI assistant turn for quality. Return ONLY valid JSON.

USER: {}
ASSISTANT: {}
ERRORS: {:?}
ACTIVE CONSTRAINTS: {:?}
PRIOR DECISIONS: {:?}

Return:
{{
  "answers_question": true/false,
  "consistent": true/false,
  "violates_constraints": ["constraint text if violated"],
  "confidence": 0.0-1.0,
  "quality_notes": "brief assessment",
  "overall": 0.0-1.0
}}"#,
                                        &eval_user[..eval_user.len().min(500)],
                                        &eval_assist[..eval_assist.len().min(1000)],
                                        eval_errors,
                                        active_constraints,
                                        active_decisions,
                                    );

                                    let client = reqwest::Client::new();
                                    if let Ok(Ok(resp)) = tokio::time::timeout(
                                        std::time::Duration::from_secs(8),
                                        client
                                            .post("https://api.minimax.io/v1/chat/completions")
                                            .header("Authorization", format!("Bearer {}", api_key))
                                            .json(&serde_json::json!({
                                                "model": "MiniMax-M2.7",
                                                "messages": [{"role": "user", "content": prompt}],
                                                "max_tokens": 300,
                                                "temperature": 0.1,
                                            }))
                                            .send(),
                                    )
                                    .await
                                        && let Ok(data) = resp.json::<serde_json::Value>().await
                                        && let Some(text) = data
                                            .pointer("/choices/0/message/content")
                                            .and_then(|v| v.as_str())
                                    {
                                        let start = text.find('{').unwrap_or(0);
                                        let end =
                                            text.rfind('}').map(|i| i + 1).unwrap_or(text.len());
                                        if let Ok(eval) = serde_json::from_str::<serde_json::Value>(
                                            &text[start..end],
                                        ) {
                                            let overall = eval
                                                .get("overall")
                                                .and_then(|v| v.as_f64())
                                                .unwrap_or(0.8);
                                            let answers = eval
                                                .get("answers_question")
                                                .and_then(|v| v.as_bool())
                                                .unwrap_or(true);
                                            let consistent = eval
                                                .get("consistent")
                                                .and_then(|v| v.as_bool())
                                                .unwrap_or(true);
                                            let violations: Vec<String> = eval
                                                .get("violates_constraints")
                                                .and_then(|v| v.as_array())
                                                .map(|arr| {
                                                    arr.iter()
                                                        .filter_map(|v| {
                                                            v.as_str().map(String::from)
                                                        })
                                                        .collect()
                                                })
                                                .unwrap_or_default();
                                            let quality_notes = eval
                                                .get("quality_notes")
                                                .and_then(|v| v.as_str())
                                                .unwrap_or("");

                                            tracing::info!(
                                                overall = overall,
                                                answers_question = answers,
                                                consistent = consistent,
                                                violations = violations.len(),
                                                "Post-turn evaluation complete"
                                            );

                                            // Store evaluation as semantic memory
                                            let _ = eval_cmd_tx.send(crate::types::Action::UpsertSemantic {
                                                    key: "eval.last_turn".to_string(),
                                                    value: format!("quality={:.2} answers={} consistent={} notes={}", overall, answers, consistent, quality_notes),
                                                    source: crate::types::MemorySource::Worker,
                                                }).await;

                                            // Log confidence for calibration (§10B.3 Gap 6)
                                            let _ = eval_cmd_tx
                                                .send(crate::types::Action::LogConfidence {
                                                    prediction_type: "post_turn_eval".to_string(),
                                                    confidence: overall,
                                                    context: format!(
                                                        "answers={} consistent={}",
                                                        answers, consistent
                                                    ),
                                                })
                                                .await;

                                            // Constraint violations → add to Focus State failures for next turn
                                            if !violations.is_empty()
                                                && let Some(fid) = eval_frame_id
                                            {
                                                let failure_text = violations
                                                    .iter()
                                                    .map(|v| format!("Constraint violated: {}", v))
                                                    .collect::<Vec<_>>();
                                                let _ = eval_cmd_tx.send(crate::types::Action::UpdateCheckpointDelta {
                                                            frame_id: fid,
                                                            turn_id: String::new(),
                                                            delta: crate::types::FocusStateDelta {
                                                                failures: Some(failure_text),
                                                                ..Default::default()
                                                            },
                                                        }).await;
                                            }

                                            // Low quality → add note to Focus State
                                            if overall < 0.5 || !answers {
                                                let note = format!(
                                                    "Previous response quality: {:.2}. {}",
                                                    overall, quality_notes
                                                );
                                                let signal = crate::types::Signal {
                                                    id: uuid::Uuid::now_v7(),
                                                    ts: chrono::Utc::now(),
                                                    kind: crate::types::SignalKind::Warning,
                                                    summary: note,
                                                    origin: crate::types::SignalOrigin::Worker,
                                                    frame_context: eval_frame_id,
                                                    payload_ref: None,
                                                    tags: vec!["post-turn-eval".into()],
                                                };
                                                let _ = eval_cmd_tx
                                                    .send(crate::types::Action::IngestSignal {
                                                        signal,
                                                    })
                                                    .await;
                                            }
                                        }
                                    }
                                });
                            } // should_evaluate
                        }

                        // Autonomy: record observation from turn (docs/12, docs/37).
                        let had_errors = !errors.is_empty();
                        let focus_populated = frame_id
                            .and_then(|fid| {
                                self.state.focus_stack.frames.iter().find(|f| f.id == fid)
                            })
                            .map(|f| {
                                !f.focus_state.intent.is_empty()
                                    || !f.focus_state.decisions.is_empty()
                            })
                            .unwrap_or(false);
                        let stack_depth = self.state.focus_stack.stack_path_cache.len();
                        let pt = prompt_tokens.unwrap_or(0);
                        let ct = completion_tokens.unwrap_or(0);
                        crate::autonomy::observe_turn(
                            &mut self.state.autonomy,
                            had_errors,
                            focus_populated,
                            stack_depth,
                            pt,
                            ct,
                        );

                        // RFM: run validators on assistant output (docs/36 §6).
                        if let Some(output) = assistant_output.as_deref()
                            && !output.is_empty()
                        {
                            let frame_constraints: Vec<String> = frame_id
                                .and_then(|fid| {
                                    self.state.focus_stack.frames.iter().find(|f| f.id == fid)
                                })
                                .map(|f| f.constraints.clone())
                                .unwrap_or_default();
                            let results = crate::rfm::validate(output, &frame_constraints);
                            let level_changed =
                                crate::rfm::update_rfm(&mut self.state.rfm, results);
                            if level_changed {
                                tracing::info!(
                                    level = ?self.state.rfm.level,
                                    ais = self.state.rfm.ais_score,
                                    "RFM level changed"
                                );
                            }
                            // R1+: spawn LLM deep validation in background
                            if self.state.rfm.level >= crate::types::RfmLevel::R1 {
                                let llm_output = output.to_string();
                                let llm_constraints = frame_constraints.clone();
                                let cmd_tx = self.command_tx.clone();
                                tokio::spawn(async move {
                                    let (c_ok, g_ok, detail) =
                                        crate::rfm::validate_llm(&llm_output, &llm_constraints)
                                            .await;
                                    if !c_ok || !g_ok {
                                        tracing::warn!(
                                            consistency = c_ok, grounding = g_ok,
                                            detail = %detail,
                                            "RFM LLM validation found issues"
                                        );
                                        // Could emit an event or escalate RFM further
                                        let _ = cmd_tx
                                            .send(crate::types::Action::EmitEvent {
                                                event: FocusaEvent::InvariantViolation {
                                                    invariant: format!(
                                                        "RFM-LLM: consistency={}, grounding={}",
                                                        c_ok, g_ok
                                                    ),
                                                    details: detail,
                                                },
                                            })
                                            .await;
                                    } else {
                                        tracing::debug!(detail = %detail, "RFM LLM validation passed");
                                    }
                                });
                            }

                            // Trigger regeneration if needed (R2+).
                            if crate::rfm::needs_regeneration(&self.state.rfm) {
                                let level_num = match self.state.rfm.level {
                                    crate::types::RfmLevel::R0 => 0,
                                    crate::types::RfmLevel::R1 => 1,
                                    crate::types::RfmLevel::R2 => 2,
                                    crate::types::RfmLevel::R3 => 3,
                                };
                                // Emit event directly via persistence.
                                let event = FocusaEvent::RfmRegenerationTriggered {
                                    frame_id,
                                    ais_score: self.state.rfm.ais_score,
                                    rfm_level: level_num,
                                    reason: format!(
                                        "AIS {:.2} below threshold, RFM level R{}",
                                        self.state.rfm.ais_score, level_num
                                    ),
                                };
                                let entry = crate::runtime::events::create_entry(
                                    event,
                                    crate::types::SignalOrigin::Daemon,
                                    None,
                                );
                                persistence_entries.push(entry);
                                tracing::warn!(
                                    ais = self.state.rfm.ais_score,
                                    level = ?self.state.rfm.level,
                                    "RFM regeneration triggered - output quality insufficient"
                                );
                                // NOTE: Full regeneration loop requires proxy layer integration.
                                // The event signals that regeneration is needed.
                                // The proxy/adapter layer should re-prompt with RFM context.
                            }
                        }

                        // UFI/UXP: detect friction signals from user input (docs/14).
                        if let Some(input) = raw_user_input.as_deref()
                            && !input.is_empty()
                        {
                            let ufi_signals = crate::workers::executor::detect_ufi_signals(input);
                            let session_id = self.state.session.as_ref().map(|s| s.session_id);
                            for sig_type in &ufi_signals {
                                crate::uxp::record_ufi_signal(
                                    &mut self.state.ufi,
                                    *sig_type,
                                    session_id,
                                );
                            }
                            // Bridge UFI → UXP if signals detected.
                            if !ufi_signals.is_empty() {
                                let ufi_agg = self.state.ufi.aggregate;
                                // Update interruption_sensitivity dimension
                                // (most directly affected by user friction).
                                crate::uxp::bridge_ufi_to_uxp(
                                    &mut self.state.uxp.interruption_sensitivity,
                                    ufi_agg,
                                );
                            }
                        }
                    }

                    // Thread Thesis refinement: every 3rd turn, call LLM to update thesis.
                    // Per docs/38-thread-thesis-spec.md, UNIFIED_ORGANISM_SPEC §11.5.
                    if let FocusaEvent::TurnCompleted {
                        ref assistant_output,
                        ref raw_user_input,
                        ..
                    } = event
                        && self.state.telemetry.total_events.is_multiple_of(3)
                        && secondary_loop_allowed
                    {
                        // Get thesis from active thread, focus state from active frame
                        let thread_thesis = self
                            .state
                            .threads
                            .iter()
                            .find(|t| t.status == crate::types::ThreadStatus::Active)
                            .or_else(|| self.state.threads.first())
                            .map(|t| t.thesis.clone())
                            .unwrap_or_default();
                        let (intent, decisions, constraints) = self
                            .state
                            .focus_stack
                            .active_id
                            .and_then(|fid| {
                                self.state.focus_stack.frames.iter().find(|f| f.id == fid)
                            })
                            .map(|f| {
                                (
                                    f.focus_state.intent.clone(),
                                    f.focus_state.decisions.clone(),
                                    f.focus_state.constraints.clone(),
                                )
                            })
                            .unwrap_or_default();
                        let active_frame_id = self.state.focus_stack.active_id.unwrap_or_default();
                        {
                            let current_thesis = thread_thesis;
                            let user_input = raw_user_input.clone().unwrap_or_default();
                            let assist_out = assistant_output.clone().unwrap_or_default();
                            let frame_id = active_frame_id;
                            let cmd_tx = self.command_tx.clone();

                            tokio::spawn(async move {
                                let api_key = std::env::var("MINIMAX_API_KEY").unwrap_or_default();
                                if api_key.is_empty() {
                                    return;
                                }

                                let prompt = format!(
                                    r#"You are a thesis refinement engine. Given the conversation state, update the thread thesis.

CURRENT THESIS:
  primary_intent: {}
  secondary_goals: {:?}
  constraints: explicit={:?}, implicit={:?}
  open_questions: {:?}
  assumptions: {:?}

FRAME STATE:
  intent: {}
  decisions: {:?}
  constraints: {:?}

LATEST TURN:
  user: {}
  assistant: {}

Return ONLY valid JSON:
{{
  "primary_intent": "updated intent string",
  "secondary_goals": ["goal1", "goal2"],
  "open_questions": ["q1", "q2"],
  "assumptions": ["a1"],
  "confidence": 0.0-1.0
}}"#,
                                    current_thesis.primary_intent,
                                    current_thesis.secondary_goals,
                                    current_thesis.constraints.explicit,
                                    current_thesis.constraints.implicit,
                                    current_thesis.open_questions,
                                    current_thesis.assumptions,
                                    intent,
                                    decisions,
                                    constraints,
                                    &user_input[..user_input.len().min(500)],
                                    &assist_out[..assist_out.len().min(500)],
                                );

                                let client = reqwest::Client::new();
                                if let Ok(Ok(resp)) = tokio::time::timeout(
                                    std::time::Duration::from_secs(2),
                                    client
                                        .post("https://api.minimax.io/v1/chat/completions")
                                        .header("Authorization", format!("Bearer {}", api_key))
                                        .json(&serde_json::json!({
                                            "model": "MiniMax-M2.7",
                                            "messages": [{"role": "user", "content": prompt}],
                                            "max_tokens": 400,
                                            "temperature": 0.2,
                                        }))
                                        .send(),
                                )
                                .await
                                    && let Ok(data) = resp.json::<serde_json::Value>().await
                                    && let Some(text) = data
                                        .pointer("/choices/0/message/content")
                                        .and_then(|v| v.as_str())
                                {
                                    let start = text.find('{').unwrap_or(0);
                                    let end = text.rfind('}').map(|i| i + 1).unwrap_or(text.len());
                                    if let Ok(parsed) =
                                        serde_json::from_str::<serde_json::Value>(&text[start..end])
                                    {
                                        let mut updated = current_thesis;
                                        if let Some(pi) =
                                            parsed.get("primary_intent").and_then(|v| v.as_str())
                                        {
                                            updated.primary_intent = pi.to_string();
                                        }
                                        if let Some(sg) =
                                            parsed.get("secondary_goals").and_then(|v| v.as_array())
                                        {
                                            updated.secondary_goals = sg
                                                .iter()
                                                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                                                .collect();
                                        }
                                        if let Some(oq) =
                                            parsed.get("open_questions").and_then(|v| v.as_array())
                                        {
                                            updated.open_questions = oq
                                                .iter()
                                                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                                                .collect();
                                        }
                                        if let Some(a) =
                                            parsed.get("assumptions").and_then(|v| v.as_array())
                                        {
                                            updated.assumptions = a
                                                .iter()
                                                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                                                .collect();
                                        }
                                        if let Some(c) =
                                            parsed.get("confidence").and_then(|v| v.as_f64())
                                        {
                                            updated.confidence.score = c.clamp(0.0, 1.0);
                                        }
                                        updated.updated_at = Some(chrono::Utc::now());

                                        // Capture before move
                                        let conf_score = updated.confidence.score;
                                        let conf_intent = updated.primary_intent.clone();
                                        // Send thesis update via command channel
                                        let _ = cmd_tx
                                            .send(crate::types::Action::UpdateThesis {
                                                frame_id,
                                                thesis: updated,
                                            })
                                            .await;
                                        tracing::info!(frame_id = %frame_id, "Thread thesis refined via LLM");
                                        // Log thesis confidence for calibration
                                        let _ = cmd_tx
                                            .send(crate::types::Action::LogConfidence {
                                                prediction_type: "thesis_refinement".to_string(),
                                                confidence: conf_score,
                                                context: format!("intent={}", conf_intent),
                                            })
                                            .await;
                                    }
                                }
                            });
                        }
                    }

                    // DEEP PATH: anticipatory queries for next turn (§11.7).
                    // After turn completes, predict what user will ask next,
                    // pre-fetch wiki/Mem0 results, cache in anticipated_context.
                    if let FocusaEvent::TurnCompleted {
                        ref assistant_output,
                        ref raw_user_input,
                        ..
                    } = event
                        && secondary_loop_allowed
                    {
                        let deep_user = raw_user_input.clone().unwrap_or_default();
                        let deep_assist = assistant_output.clone().unwrap_or_default();
                        let deep_cmd_tx = self.command_tx.clone();
                        tokio::spawn(async move {
                            let api_key = std::env::var("MINIMAX_API_KEY").unwrap_or_default();
                            if api_key.is_empty() || deep_assist.is_empty() {
                                return;
                            }

                            let prompt = format!(
                                "Based on this conversation turn, predict the user's likely next question or topic.\n\nUSER: {}\nASSISTANT: {}\n\nReturn ONLY a JSON array of 3 search queries for pre-fetching relevant context:\n[\"query1\", \"query2\", \"query3\"]",
                                &deep_user[..deep_user.len().min(300)],
                                &deep_assist[..deep_assist.len().min(300)],
                            );

                            let client = reqwest::Client::new();
                            if let Ok(Ok(resp)) = tokio::time::timeout(
                                std::time::Duration::from_secs(3),
                                client
                                    .post("https://api.minimax.io/v1/chat/completions")
                                    .header("Authorization", format!("Bearer {}", api_key))
                                    .json(&serde_json::json!({
                                        "model": "MiniMax-M2.7",
                                        "messages": [{"role": "user", "content": prompt}],
                                        "max_tokens": 100,
                                        "temperature": 0.3,
                                    }))
                                    .send(),
                            )
                            .await
                                && let Ok(data) = resp.json::<serde_json::Value>().await
                                && let Some(text) = data
                                    .pointer("/choices/0/message/content")
                                    .and_then(|v| v.as_str())
                            {
                                let start = text.find('[').unwrap_or(0);
                                let end = text.rfind(']').map(|i| i + 1).unwrap_or(text.len());
                                if let Ok(queries) =
                                    serde_json::from_str::<Vec<String>>(&text[start..end])
                                {
                                    // Pre-fetch Mem0 results for each anticipated query
                                    let mut context = Vec::new();
                                    for q in queries.iter().take(3) {
                                        if let Ok(Ok(resp)) = tokio::time::timeout(
                                                    std::time::Duration::from_millis(500),
                                                    client.post("http://127.0.0.1:8200/v1/search")
                                                        .json(&serde_json::json!({"query": q, "namespace": "wirebot_verious", "limit": 2}))
                                                        .send(),
                                                ).await
                                                    && let Ok(data) = resp.json::<serde_json::Value>().await
                                                        && let Some(results) = data.get("results").and_then(|v| v.as_array()) {
                                                            for mem in results.iter().take(2) {
                                                                if let Some(text) = mem.get("memory").and_then(|v| v.as_str()) {
                                                                    context.push(text.to_string());
                                                                }
                                                            }
                                                        }
                                    }
                                    if !context.is_empty() {
                                        // Store anticipated context for next turn
                                        for (i, ctx) in context.iter().enumerate().take(5) {
                                            let _ = deep_cmd_tx
                                                .send(crate::types::Action::UpsertSemantic {
                                                    key: format!("anticipated.{}", i),
                                                    value: ctx.clone(),
                                                    source: crate::types::MemorySource::Worker,
                                                })
                                                .await;
                                        }
                                        tracing::debug!(
                                            count = context.len(),
                                            "DEEP PATH: anticipated context cached"
                                        );
                                    }
                                }
                            }
                        });
                    }

                    // ECS: auto-externalize large turn content (G1-detail-08 §Threshold Policy).
                    // "ecs.externalize_bytes_threshold default 8KB,
                    //  ecs.externalize_token_estimate_threshold default 800 tokens.
                    //  If either exceeded, externalize."
                    if let FocusaEvent::TurnCompleted {
                        ref turn_id,
                        ref assistant_output,
                        ..
                    } = event
                        && let Some(output) = assistant_output.as_deref()
                    {
                        let bytes = output.len() as u64;
                        let est_tokens = (bytes / 4) as u32;
                        if bytes > self.config.ecs_externalize_bytes_threshold
                            || est_tokens > self.config.ecs_externalize_token_threshold
                        {
                            let label = format!("turn-output-{}", turn_id);
                            let session = self.state.session.as_ref();
                            match self.ecs.store(
                                HandleKind::Text,
                                label.clone(),
                                output.as_bytes(),
                                session.map(|s| s.session_id),
                                None,
                                session.and_then(|s| s.project_root.clone()),
                                session.and_then(|s| s.continuity_id.clone()),
                            ) {
                                Ok(mut handle) => {
                                    handle.trajectory =
                                        self.state.trajectory_ladder_context_for_scope(
                                            handle.project_root.as_deref(),
                                            handle.continuity_id.as_deref(),
                                        );
                                    if let Err(error) = self.ecs.persist_metadata(&handle) {
                                        tracing::warn!(
                                            handle_id = %handle.id,
                                            "ECS trajectory metadata binding failed: {error}"
                                        );
                                    } else {
                                        tracing::info!(
                                            turn_id = %turn_id,
                                            bytes,
                                            handle_id = %handle.id,
                                            "Auto-externalized large turn output to ECS"
                                        );
                                        // Register handle in state via reducer.
                                        let reg_event = FocusaEvent::ArtifactRegistered {
                                            handle: handle.clone(),
                                            storage_uri: format!("ecs://{}", handle.sha256),
                                        };
                                        if let Ok(result) =
                                            reducer::reduce(self.state.clone(), reg_event.clone())
                                        {
                                            self.state = result.new_state;
                                            let entry =
                                                create_entry(reg_event, SignalOrigin::Daemon, None);
                                            persistence_entries.push(entry);
                                        }
                                    }
                                }
                                Err(e) => {
                                    tracing::warn!("ECS auto-externalize failed: {}", e);
                                }
                            }
                        }
                    }

                    // ASCC: update checkpoint after FocusState changes (G1-07).
                    if let FocusaEvent::FocusStateUpdated { frame_id, .. } = &event {
                        self.update_checkpoint(*frame_id);
                        // docs/18 §6: Focus State revision changed → bust C1/C2.
                        self.cache.bust(CacheBustCategory::FreshEvidence);
                    }

                    // CLT: track interaction nodes for each event.
                    self.track_clt_event(&event);

                    // CLT compaction: when >1000 interaction nodes, summarize oldest batch (§17).
                    if self.state.clt.nodes.len() > 1000 && self.state.clt.nodes.len() % 100 == 1 {
                        let session_id = self.state.session.as_ref().map(|s| s.session_id);
                        crate::clt::compact_if_needed(&mut self.state.clt, session_id, 1000, 50)
                            .await;
                    }

                    // Session-start: resolve contradictions in existing memory (§7)
                    if let FocusaEvent::SessionStarted { .. } = &event {
                        crate::memory::semantic::resolve_contradictions(&mut self.state.memory);
                    }

                    // Session-start seeding: Mem0 → Focusa semantic memory (§9.3, §14 Phase 2.1)
                    if let FocusaEvent::SessionStarted { .. } = &event {
                        let seed_state = self.state.clone();
                        let seed_tx = self.command_tx.clone();
                        tokio::spawn(async move {
                            // Query Mem0 for relevant memories
                            let intent = seed_state
                                .focus_stack
                                .frames
                                .iter()
                                .find(|f| Some(f.id) == seed_state.focus_stack.active_id)
                                .map(|f| f.focus_state.intent.clone())
                                .unwrap_or_else(|| "general".to_string());
                            let query = if intent.is_empty() {
                                "wirebot context".to_string()
                            } else {
                                intent
                            };

                            let client = reqwest::Client::new();
                            if let Ok(Ok(resp)) = tokio::time::timeout(
                                std::time::Duration::from_secs(3),
                                client.post("http://127.0.0.1:8200/v1/search")
                                    .json(&serde_json::json!({"query": query, "namespace": "wirebot_verious", "limit": 10}))
                                    .send(),
                            ).await
                                && let Ok(data) = resp.json::<serde_json::Value>().await
                                    && let Some(results) = data.get("results").and_then(|v| v.as_array()) {
                                        for (i, mem) in results.iter().enumerate().take(5) {
                                            if let Some(text) = mem.get("memory").and_then(|v| v.as_str()) {
                                                let key = format!("mem0.seed.{}", i);
                                                let _ = seed_tx.send(crate::types::Action::UpsertSemantic {
                                                    key,
                                                    value: text.to_string(),
                                                    source: crate::types::MemorySource::Worker,
                                                }).await;
                                            }
                                        }
                                        tracing::info!(count = results.len().min(5), "Session-start: Mem0 memories seeded");
                                    }

                            // Wiki skill seeding: query wiki GraphQL for skill-tagged pages,
                            // seed as semantic memory entries (§14 Phase 2.4)
                            let wiki_client = reqwest::Client::new();
                            let wiki_api_key = std::env::var("WIKI_API_KEY").unwrap_or_default();
                            if !wiki_api_key.is_empty() {
                                let gql = serde_json::json!({
                                    "query": "{ pages { list(limit: 5, tags: [\"skill\"]) { id title path } } }"
                                });
                                if let Ok(Ok(resp)) = tokio::time::timeout(
                                    std::time::Duration::from_secs(3),
                                    wiki_client
                                        .post("http://127.0.0.1:7325/graphql")
                                        .header("Authorization", format!("Bearer {}", wiki_api_key))
                                        .json(&gql)
                                        .send(),
                                )
                                .await
                                    && let Ok(data) = resp.json::<serde_json::Value>().await
                                    && let Some(pages) =
                                        data.pointer("/data/pages/list").and_then(|v| v.as_array())
                                {
                                    for page in pages.iter().take(5) {
                                        let title = page
                                            .get("title")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("");
                                        let path =
                                            page.get("path").and_then(|v| v.as_str()).unwrap_or("");
                                        if !title.is_empty() {
                                            let _ = seed_tx
                                                .send(crate::types::Action::UpsertSemantic {
                                                    key: format!(
                                                        "wiki.skill.{}",
                                                        title.to_lowercase().replace(' ', "_")
                                                    ),
                                                    value: format!(
                                                        "Skill: {} (wiki:{})",
                                                        title, path
                                                    ),
                                                    source: crate::types::MemorySource::Worker,
                                                })
                                                .await;
                                        }
                                    }
                                    if !pages.is_empty() {
                                        tracing::info!(
                                            count = pages.len(),
                                            "Session-start: wiki skills seeded"
                                        );
                                    }
                                }
                            }
                        });
                    }

                    // Session-end writeback: decisions → Mem0 + Wiki (§9.3, §14 Phase 2.2-2.3)
                    if let FocusaEvent::SessionClosed { .. } = &event {
                        let decisions: Vec<String> = self
                            .state
                            .focus_stack
                            .frames
                            .iter()
                            .flat_map(|f| f.focus_state.decisions.clone())
                            .collect();
                        if !decisions.is_empty() {
                            // Mem0 writeback (3s timeout, fire-and-forget)
                            let client = reqwest::Client::new();
                            for decision in &decisions {
                                let body = serde_json::json!({
                                    "text": decision,
                                    "namespace": "wirebot_verious",
                                    "category": "decision",
                                });
                                let c = client.clone();
                                let b = body.clone();
                                tokio::spawn(async move {
                                    let _ = tokio::time::timeout(
                                        std::time::Duration::from_secs(3),
                                        c.post("http://127.0.0.1:8200/v1/store").json(&b).send(),
                                    )
                                    .await;
                                });
                            }
                            tracing::info!(
                                count = decisions.len(),
                                "Session-end: decisions written to Mem0"
                            );

                            // Wiki writeback (fire-and-forget via temp file)
                            let session_id = self
                                .state
                                .session
                                .as_ref()
                                .map(|s| s.session_id.to_string())
                                .unwrap_or_default();
                            let date = chrono::Utc::now().format("%Y-%m-%d").to_string();
                            let decision_text = decisions
                                .iter()
                                .map(|d| format!("- {}", d))
                                .collect::<Vec<_>>()
                                .join("\n");
                            let wiki_content =
                                format!("# Session Decisions — {}\n\n{}\n", date, decision_text);
                            let short_id = if session_id.len() >= 8 {
                                session_id[..8].to_string()
                            } else {
                                session_id.clone()
                            };
                            let wiki_path = format!("ops/sessions/{}-{}", date, short_id);
                            let wiki_title = format!("Session Decisions {}", date);
                            tokio::spawn(async move {
                                // Write content to temp file, then pass via stdin
                                let tmp = format!("/tmp/focusa-wiki-{}.md", short_id);
                                if let Ok(()) = tokio::fs::write(&tmp, &wiki_content).await {
                                    let _ = tokio::time::timeout(
                                        std::time::Duration::from_secs(5),
                                        tokio::process::Command::new("bash")
                                            .args(["-c", &format!(
                                                "cat '{}' | wb wiki create --title '{}' --path '{}' --tags 'session,focusa,decisions'",
                                                tmp, wiki_title, wiki_path
                                            )])
                                            .output(),
                                    ).await;
                                    let _ = tokio::fs::remove_file(&tmp).await;
                                }
                            });
                            tracing::info!(
                                count = decisions.len(),
                                "Session-end: decisions written to Wiki"
                            );
                        }
                    }

                    // Telemetry: record each event.
                    self.state.telemetry.total_events += 1;

                    // Commit the derived Focus Gate projection as a second event in
                    // this same persistence request. Replay receives signal then
                    // projection in exact order without a second whole-state write.
                    let newly_surfaced = if is_intuition_signal {
                        let (gate_after, newly_surfaced, changed) =
                            self.pending_focus_gate_projection();
                        if changed {
                            if newly_surfaced > 0 || self.gate_checkpoint_due() {
                                persistence_entries.push(
                                    self.commit_focus_gate_projection(gate_after),
                                );
                            } else {
                                // Throttled checkpoint: fold into hot state only.
                                self.state.focus_gate = gate_after;
                            }
                        }
                        newly_surfaced
                    } else {
                        0
                    };

                    // Save after all mutations so CLT + telemetry are captured.
                    // SQLite serialization/write runs only in the bounded persistence actor.
                    if let Err(error) = self
                        .persist_reducer_batch(persistence_entries.clone(), persistence_checkpoint)
                        .await
                    {
                        tracing::error!(%error, "persistence actor rejected reducer batch");
                        if persistence_checkpoint {
                            return Err(error);
                        }
                    } else if let Some(bus) = &self.event_bus {
                        for entry in &persistence_entries {
                            if let Ok(json) = serde_json::to_string(entry) {
                                bus.publish(json);
                            }
                        }
                    }

                    if newly_surfaced > 0 {
                        tracing::info!(
                            newly_surfaced,
                            total_candidates = self.state.focus_gate.candidates.len(),
                            "Focus Gate: candidates surfaced"
                        );
                    }

                    // Sync to shared handle so the API sees all updates.
                    self.sync_shared_state().await;
                }
                Err(e) => {
                    tracing::error!("Reducer error: {}", e);
                    self.handle_reducer_error(e).await?;
                }
            }
        }

        // Post-action: run intuition observers.
        if is_stack_action {
            self.intuition.observe_stack(&self.state.focus_stack);
            // docs/18 §6: Focus Stack push/pop → bust C1/C2 caches.
            self.cache.bust(CacheBustCategory::AuthorityChange);
        }

        Ok(())
    }

    /// Drain signals from the intuition engine and ingest them as events.
    ///
    /// Uses try_recv to avoid blocking — drains all available signals in one pass.
    async fn drain_intuition_signals(&mut self) {
        while let Ok(signal) = self.signal_rx.try_recv() {
            let event = FocusaEvent::IntuitionSignalObserved {
                signal_id: signal.id,
                signal_type: signal.kind,
                severity: "info".into(),
                summary: signal.summary.clone(),
                related_frame_id: signal.frame_context,
            };
            // Use reduce_with_meta for ownership enforcement.
            match reducer::reduce_with_meta(
                self.state.clone(),
                event.clone(),
                Some(&self.machine_id),
                self.current_thread_id,
                false,
            ) {
                Ok(result) => {
                    self.state = result.new_state;
                    let mut entries = result
                        .emitted_events
                        .iter()
                        .map(|emitted| {
                            let mut entry =
                                create_entry(emitted.clone(), SignalOrigin::Daemon, None);
                            entry.instance_id = self.current_instance_id;
                            entry.thread_id = self.current_thread_id;
                            entry.session_id = self.state.session.as_ref().map(|s| s.session_id);
                            entry
                        })
                        .collect::<Vec<_>>();

                    // Same post-reduction bookkeeping as process_action. Persist the
                    // signal and its derived projection together; the projection remains
                    // an explicit event rather than snapshot-only inferred state.
                    self.track_clt_event(&event);
                    self.state.telemetry.total_events += 1;
                    let (gate_after, newly_surfaced, changed) =
                        self.pending_focus_gate_projection();
                    if changed {
                        if newly_surfaced > 0 || self.gate_checkpoint_due() {
                            entries.push(self.commit_focus_gate_projection(gate_after));
                        } else {
                            // Throttled checkpoint: fold into hot state only.
                            self.state.focus_gate = gate_after;
                        }
                    }

                    if let Err(error) = self.persist_reducer_batch(entries.clone(), false).await {
                        tracing::error!(%error, "persistence actor rejected intuition signal");
                    } else if let Some(bus) = &self.event_bus {
                        for entry in entries {
                            if let Ok(json) = serde_json::to_string(&entry) {
                                bus.publish(json);
                            }
                        }
                    }
                    if newly_surfaced > 0 {
                        tracing::info!(
                            newly_surfaced,
                            total_candidates = self.state.focus_gate.candidates.len(),
                            "Focus Gate: candidates surfaced"
                        );
                    }
                    self.sync_shared_state().await;
                }
                Err(e) => {
                    tracing::warn!("Intuition signal rejected by reducer: {}", e);
                }
            }
        }
    }

    fn pending_focus_gate_projection(&self) -> (FocusGateState, usize, bool) {
        let gate_before = &self.state.focus_gate;
        let mut gate_after = gate_before.clone();
        let newly_surfaced = crate::gate::focus_gate::run_gate_pipeline(
            &mut gate_after,
            self.state.focus_stack.active_id,
            &self.state.focus_stack.stack_path_cache,
            self.config.gate_surface_threshold,
        );
        let changed = gate_before.signals.len() != gate_after.signals.len()
            || gate_before.candidates.len() != gate_after.candidates.len()
            || gate_before.processed_signal_ids != gate_after.processed_signal_ids
            || gate_before.inactivity_signal_frames != gate_after.inactivity_signal_frames
            || gate_before.inactivity_signal_without_frame
                != gate_after.inactivity_signal_without_frame
            || gate_before.long_running_signal_frames != gate_after.long_running_signal_frames
            || newly_surfaced > 0;
        (gate_after, newly_surfaced, changed)
    }

    /// Focus Gate projection commit throttle: a full-state projection event is
    /// committed when candidates surfaced (downstream-relevant) or at most once
    /// per hour as a checkpoint. Pure signal/candidate accumulation stays in hot
    /// state; the pipeline re-derives it from ingested signal events at runtime.
    /// This bounds the event ledger: full-state dumps per state change were the
    /// dominant ledger-growth driver (~360KB per commit, up to 1,200/day).
    fn gate_checkpoint_due(&self) -> bool {
        match self.last_gate_checkpoint {
            Some(last) => last.elapsed() >= std::time::Duration::from_secs(3600),
            None => true,
        }
    }

    fn commit_focus_gate_projection(&mut self, focus_gate: FocusGateState) -> EventLogEntry {
        let event = FocusaEvent::FocusGatePipelineCommitted {
            focus_gate: focus_gate.clone(),
        };
        let mut entry = create_entry(event, SignalOrigin::Daemon, None);
        entry.instance_id = self.current_instance_id;
        entry.thread_id = self.current_thread_id;
        entry.session_id = self.state.session.as_ref().map(|s| s.session_id);
        self.last_gate_checkpoint = Some(std::time::Instant::now());
        self.state.focus_gate = focus_gate;
        self.state.version += 1;
        self.state.telemetry.total_events += 1;
        entry
    }

    /// Run the Focus Gate 5-step pipeline (G1-detail-06).
    ///
    /// Aggregates signals into candidates, applies pressure modifiers,
    /// surfaces candidates above threshold. Called after signal ingestion
    /// and on periodic decay tick.
    async fn run_gate_pipeline(&mut self) {
        let write_serial_lock = Arc::clone(&self.write_serial_lock);
        let _write_guard = write_serial_lock.lock().await;
        self.reconcile_external_state().await;

        let gate_before = self.state.focus_gate.clone();
        let version_before = self.state.version;
        let telemetry_events_before = self.state.telemetry.total_events;
        let (gate_after, newly_surfaced, changed) = self.pending_focus_gate_projection();
        if !changed {
            return;
        }
        // Throttle: only surfaced candidates or the hourly checkpoint become
        // durable full-state projection events. Throttled changes stay in hot
        // state and are re-derived from ingested signals on the next run.
        if !(newly_surfaced > 0 || self.gate_checkpoint_due()) {
            self.state.focus_gate = gate_after;
            return;
        }
        let entry = self.commit_focus_gate_projection(gate_after);
        if let Err(error) = self.persist_reducer_batch(vec![entry.clone()], false).await {
            // Keep the durable cursor authoritative. Reverting makes the next
            // pipeline call retry instead of silently treating an unpersisted
            // signal as consumed.
            self.state.focus_gate = gate_before;
            self.state.version = version_before;
            self.state.telemetry.total_events = telemetry_events_before;
            tracing::error!(%error, "persistence actor rejected Focus Gate projection event");
            return;
        }
        if let Some(bus) = &self.event_bus
            && let Ok(json) = serde_json::to_string(&entry)
        {
            bus.publish(json);
        }
        self.sync_shared_state().await;
        if newly_surfaced > 0 {
            tracing::info!(
                newly_surfaced,
                total_candidates = self.state.focus_gate.candidates.len(),
                "Focus Gate: candidates surfaced"
            );
        }
    }

    /// Create or update the ASCC checkpoint for a frame after FocusState changes.
    ///
    /// Per G1-07: "revision += 1, anchor_turn_id = turn_id, updated_at = now.
    /// Emit event: ascc.delta_applied."
    ///
    /// Checkpoint is derived from the frame's live FocusState.
    fn update_checkpoint(&mut self, frame_id: FrameId) {
        let frame_index = match self
            .state
            .focus_stack
            .frames
            .iter()
            .position(|f| f.id == frame_id)
        {
            Some(idx) => idx,
            None => return,
        };

        // Skip if FocusState is completely empty (no content to checkpoint).
        let sections = AsccSections::from(&self.state.focus_stack.frames[frame_index].focus_state);
        if sections.is_empty() {
            return;
        }

        let turn_id = self
            .state
            .active_turn
            .as_ref()
            .map(|t| t.turn_id.clone())
            .unwrap_or_else(|| format!("daemon-{}", self.state.version));

        let checkpoint_id = format!("ascc:{}", frame_id);
        self.state.focus_stack.frames[frame_index].ascc_checkpoint_id = Some(checkpoint_id);
        let frame = self.state.focus_stack.frames[frame_index].clone();

        match self.checkpoints.get_mut(&frame_id) {
            Some(cp) => {
                cp.update_from_frame(&frame, &turn_id);
                tracing::debug!(
                    frame_id = %frame_id,
                    revision = cp.revision,
                    anchor = %cp.anchor_turn_id,
                    "ASCC checkpoint updated"
                );
                // Persist to file (G1-07 §Persistence).
                if let Err(e) = crate::ascc::save_checkpoint(&self.config.data_dir, cp) {
                    tracing::warn!("Failed to persist ASCC checkpoint: {}", e);
                }
            }
            None => {
                let cp = CheckpointRecord::from_frame(&frame, &turn_id);
                tracing::info!(
                    frame_id = %frame_id,
                    revision = cp.revision,
                    "ASCC checkpoint created"
                );
                // Persist to file (G1-07 §Persistence).
                if let Err(e) = crate::ascc::save_checkpoint(&self.config.data_dir, &cp) {
                    tracing::warn!("Failed to persist ASCC checkpoint: {}", e);
                }
                self.checkpoints.insert(frame_id, cp);
            }
        }
    }

    /// Get the ASCC checkpoint for a frame (if it exists).
    pub fn checkpoint_for_frame(&self, frame_id: FrameId) -> Option<&CheckpointRecord> {
        self.checkpoints.get(&frame_id)
    }

    /// Emit temporal signals per G1-detail-06 UPDATE §Time as First-Class Signal.
    ///
    /// Checks for:
    ///   - Inactivity: no user input for threshold period (default 5 min)
    ///   - Long-running frames: frame open > threshold (default 30 min)
    ///
    /// These signals accumulate slowly and can surface candidates for
    /// frame review or session management.
    async fn emit_temporal_signals(&mut self) {
        const MAX_TEMPORAL_SIGNALS_PER_TICK: usize = 1;

        let now = Utc::now();
        let inactivity_threshold =
            chrono::Duration::seconds(self.config.inactivity_threshold_secs.unwrap_or(300));
        let long_running_threshold =
            chrono::Duration::seconds(self.config.long_running_frame_secs.unwrap_or(1800));
        let active_id = self.state.focus_stack.active_id;
        let mut emitted = 0usize;

        // Emit once for a stuck active-turn episode. TurnStarted clears this
        // frame marker; the reducer records it atomically with the signal event.
        if let Some(ref turn) = self.state.active_turn {
            let inactive_for = now - turn.started_at;
            let already_emitted = match active_id {
                Some(frame_id) => self
                    .state
                    .focus_gate
                    .inactivity_signal_frames
                    .contains(&frame_id),
                None => self.state.focus_gate.inactivity_signal_without_frame,
            };
            if inactive_for > inactivity_threshold && !already_emitted {
                match self
                    .process_action(Action::EmitEvent {
                        event: FocusaEvent::IntuitionSignalObserved {
                            signal_id: Uuid::now_v7(),
                            signal_type: SignalKind::InactivityTick,
                            severity: "0.3".to_string(),
                            summary: "Frame inactive".to_string(),
                            related_frame_id: active_id,
                        },
                    })
                    .await
                {
                    Ok(()) => emitted += 1,
                    Err(error) => tracing::warn!(%error, "inactivity signal emission failed"),
                }
            }
        }

        // A frame emits LongRunningFrame once in its lifetime. Bound the first
        // migration tick so a legacy stack cannot trigger hundreds of writes.
        let mut long_running: Vec<(FrameId, String, chrono::DateTime<Utc>)> = self
            .state
            .focus_stack
            .frames
            .iter()
            .filter(|frame| frame.status == FrameStatus::Active)
            .filter(|frame| now - frame.created_at > long_running_threshold)
            .filter(|frame| {
                !self
                    .state
                    .focus_gate
                    .long_running_signal_frames
                    .contains(&frame.id)
            })
            .map(|frame| (frame.id, frame.title.clone(), frame.created_at))
            .collect();
        long_running.sort_by_key(|(_, _, created_at)| *created_at);

        for (frame_id, title, _) in long_running
            .into_iter()
            .take(MAX_TEMPORAL_SIGNALS_PER_TICK.saturating_sub(emitted))
        {
            if let Err(error) = self
                .process_action(Action::EmitEvent {
                    event: FocusaEvent::IntuitionSignalObserved {
                        signal_id: Uuid::now_v7(),
                        signal_type: SignalKind::LongRunningFrame,
                        severity: "0.4".to_string(),
                        summary: format!("Frame '{}' long-running", title),
                        related_frame_id: Some(frame_id),
                    },
                })
                .await
            {
                tracing::warn!(%error, %frame_id, "long-running signal emission failed");
            }
        }
    }

    /// Enqueue background worker jobs after a turn completes.
    ///
    /// Per G1-10-workers: workers are advisory, async, non-blocking.
    /// Job kinds per spec: extract_ascc_delta, scan_for_errors,
    /// detect_repetition, classify_turn, suggest_memory.
    ///
    /// Content is passed via correlation_id (MVP inline transport).
    /// Worker results flow through handle_worker_job → apply_worker_result.
    ///
    /// Jobs are queued by priority (High > Normal > Low) per G1-10 §Scheduling.
    async fn enqueue_turn_workers(
        &self,
        turn_id: &str,
        frame_id: Option<FrameId>,
        assistant_output: Option<&str>,
        raw_user_input: Option<&str>,
        _errors: &[String],
    ) {
        let now = Utc::now();
        let timeout = self.config.worker_job_timeout_ms;

        // extract_ascc_delta: extract decisions/constraints/failures/next_steps
        // from assistant output into structured FocusStateDelta.
        if let Some(output) = assistant_output
            && !output.is_empty()
        {
            let job = WorkerJob {
                id: Uuid::now_v7(),
                kind: WorkerJobKind::ExtractAsccDelta,
                created_at: now,
                priority: JobPriority::High,
                payload_ref: None,
                frame_context: frame_id,
                correlation_id: Some(output.chars().take(4000).collect()),
                timeout_ms: timeout,
            };
            if !self.worker_tx.try_send(job).await {
                tracing::warn!(turn_id, "Worker queue full: dropped ExtractAsccDelta job");
            }
        }

        // scan_for_errors: detect error patterns in assistant output.
        if let Some(output) = assistant_output
            && !output.is_empty()
        {
            let job = WorkerJob {
                id: Uuid::now_v7(),
                kind: WorkerJobKind::ScanForErrors,
                created_at: now,
                priority: JobPriority::Normal,
                payload_ref: None,
                frame_context: frame_id,
                correlation_id: Some(output.chars().take(4000).collect()),
                timeout_ms: timeout,
            };
            if !self.worker_tx.try_send(job).await {
                tracing::warn!(turn_id, "Worker queue full: dropped ScanForErrors job");
            }
        }

        // detect_repetition: check for repeated content patterns.
        if let Some(output) = assistant_output
            && !output.is_empty()
        {
            let job = WorkerJob {
                id: Uuid::now_v7(),
                kind: WorkerJobKind::DetectRepetition,
                created_at: now,
                priority: JobPriority::Low,
                payload_ref: None,
                frame_context: frame_id,
                correlation_id: Some(output.chars().take(4000).collect()),
                timeout_ms: timeout,
            };
            if !self.worker_tx.try_send(job).await {
                tracing::debug!(turn_id, "Worker queue full: dropped DetectRepetition job");
            }
        }

        // classify_turn: classify user input as task/question/correction/meta.
        if let Some(input) = raw_user_input
            && !input.is_empty()
        {
            let job = WorkerJob {
                id: Uuid::now_v7(),
                kind: WorkerJobKind::ClassifyTurn,
                created_at: now,
                priority: JobPriority::Low,
                payload_ref: None,
                frame_context: frame_id,
                correlation_id: Some(input.chars().take(2000).collect()),
                timeout_ms: timeout,
            };
            if !self.worker_tx.try_send(job).await {
                tracing::debug!(turn_id, "Worker queue full: dropped ClassifyTurn job");
            }
        }

        // suggest_memory: look for stable patterns worth remembering.
        // Only run if there's substantial output.
        if let Some(output) = assistant_output
            && output.len() > 200
        {
            let job = WorkerJob {
                id: Uuid::now_v7(),
                kind: WorkerJobKind::SuggestMemory,
                created_at: now,
                priority: JobPriority::Low,
                payload_ref: None,
                frame_context: frame_id,
                correlation_id: Some(output.chars().take(4000).collect()),
                timeout_ms: timeout,
            };
            if !self.worker_tx.try_send(job).await {
                tracing::debug!(turn_id, "Worker queue full: dropped SuggestMemory job");
            }
        }
    }

    fn infer_task_class(title: &str) -> TaskClass {
        let lower = title.to_ascii_lowercase();
        if lower.contains("refactor") {
            TaskClass::Refactor
        } else if lower.contains("doc")
            || lower.contains("spec")
            || (lower.contains("freeze")
                && (lower.contains("schema")
                    || lower.contains("contract")
                    || lower.contains("call stack")
                    || lower.contains("state machine")))
        {
            TaskClass::DocSpec
        } else if lower.contains("architecture")
            || lower.contains("authority")
            || lower.contains("policy")
        {
            TaskClass::Architecture
        } else if lower.contains("api")
            || lower.contains("transport")
            || lower.contains("integration")
        {
            TaskClass::Integration
        } else if lower.contains("implement")
            || lower.contains("daemon")
            || lower.contains("route")
            || lower.contains("kernel")
        {
            TaskClass::Code
        } else {
            TaskClass::Unknown
        }
    }

    fn verification_tier_for_task_class(task_class: TaskClass) -> &'static str {
        match task_class {
            TaskClass::Code | TaskClass::Refactor => "code-task-verification",
            TaskClass::DocSpec => "doc-spec-verification",
            TaskClass::Architecture | TaskClass::Integration => {
                "architecture-integration-verification"
            }
            TaskClass::Unknown => "generic-verification",
        }
    }

    fn task_requires_migration_conformance_checks(task: &SpecLinkedTaskPacket) -> bool {
        let joined = format!(
            "{} {} {} {}",
            task.title,
            task.linked_spec_refs.join(" "),
            task.acceptance_criteria.join(" "),
            task.allowed_scope.join(" ")
        )
        .to_ascii_lowercase();
        let doc77_linked = task.linked_spec_refs.iter().any(|spec| {
            let spec = spec.to_ascii_lowercase();
            spec.contains("77-ontology-governance-versioning-and-migration")
                || spec.contains("doc 77")
        });
        let migration_signal = joined.contains("migration") || joined.contains("migrat");
        let conformance_signal = joined.contains("conformance")
            || joined.contains("compatibility")
            || joined.contains("compatible")
            || joined.contains("deprecation");

        doc77_linked
            || (joined.contains("ontology") && migration_signal && conformance_signal)
            || (joined.contains("doc 77") && (migration_signal || conformance_signal))
    }

    fn migration_conformance_execution_evidenced(
        summary: &str,
        continue_reason: Option<&str>,
    ) -> bool {
        let evidence =
            format!("{} {}", summary, continue_reason.unwrap_or_default()).to_ascii_lowercase();
        let migration_signal = evidence.contains("migration") || evidence.contains("migrat");
        let conformance_signal = evidence.contains("conformance")
            || evidence.contains("compatibility")
            || evidence.contains("compatible");
        let execution_signal = evidence.contains("execut")
            || evidence.contains("verified")
            || evidence.contains("validated")
            || evidence.contains("check");

        migration_signal && conformance_signal && execution_signal
    }

    fn linked_spec_implementation_evidenced(
        task: &SpecLinkedTaskPacket,
        summary: &str,
        continue_reason: Option<&str>,
    ) -> bool {
        let evidence =
            format!("{} {}", summary, continue_reason.unwrap_or_default()).to_ascii_lowercase();
        if evidence.trim().is_empty() {
            return false;
        }

        let non_implementation_markers = [
            "without implementation",
            "not implemented",
            "implementation pending",
            "plan only",
            "analysis only",
            "next steps",
            "todo",
            "blocked",
            "cannot implement",
            "can't implement",
            "unable to implement",
        ];
        if non_implementation_markers
            .iter()
            .any(|marker| evidence.contains(marker))
        {
            return false;
        }

        let implementation_markers = [
            "implemented",
            "implementation",
            "patched",
            "updated",
            "modified",
            "changed",
            "refactored",
            "added",
            "committed",
            "verification passed",
            "removed",
            "renamed",
            "created",
            "wired",
            "integrated",
            "validated",
            "verified",
            "tests passed",
            "build passed",
            "lint passed",
            "cargo test",
            "npm test",
            "go test",
        ];
        let has_implementation_signal = implementation_markers
            .iter()
            .any(|marker| evidence.contains(marker));
        if !has_implementation_signal {
            return false;
        }

        let artifact_markers = [
            "src/", "crates/", "tests/", "docs/", ".rs", ".ts", ".js", ".json", ".md", ".toml",
            ".yaml", ".yml", ".sh",
        ];
        let has_artifact_anchor = artifact_markers
            .iter()
            .any(|marker| evidence.contains(marker));

        let has_spec_anchor = evidence.contains("spec")
            || task.linked_spec_refs.iter().any(|spec_ref| {
                let spec_ref = spec_ref.to_ascii_lowercase();
                evidence.contains(&spec_ref)
                    || spec_ref
                        .rsplit('/')
                        .next()
                        .map(|tail| !tail.is_empty() && evidence.contains(tail))
                        .unwrap_or(false)
            });

        let has_acceptance_anchor = task.acceptance_criteria.iter().any(|criterion| {
            criterion
                .to_ascii_lowercase()
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|token| token.len() >= 6)
                .any(|token| evidence.contains(token))
        });

        has_artifact_anchor || has_spec_anchor || has_acceptance_anchor
    }

    fn secondary_loop_boundary_reason(
        decision_context: &WorkLoopDecisionContext,
        pause_flags: &WorkLoopPauseFlags,
    ) -> Option<&'static str> {
        if decision_context.operator_steering_detected {
            return Some("operator steering detected");
        }
        if pause_flags.governance_decision_pending {
            return Some("governance decision pending");
        }
        None
    }

    fn continuation_boundary_events(
        boundary_reason: &str,
        work_item_id: Option<String>,
        pause_checkpoint: &str,
        block_checkpoint: &str,
    ) -> Vec<FocusaEvent> {
        if boundary_reason == "operator steering detected" {
            return vec![
                FocusaEvent::ContinuousTurnPaused {
                    reason: boundary_reason.to_string(),
                },
                FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                    checkpoint_id: Uuid::now_v7(),
                    summary: pause_checkpoint.to_string(),
                },
            ];
        }

        vec![
            FocusaEvent::ContinuousTurnBlocked {
                blocker_class: BlockerClass::Governance,
                reason: boundary_reason.to_string(),
                work_item_id,
            },
            FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                checkpoint_id: Uuid::now_v7(),
                summary: block_checkpoint.to_string(),
            },
        ]
    }

    fn continuation_boundary_trace_payloads(
        path: &str,
        work_item_id: Option<&str>,
        boundary_reason: &str,
    ) -> [(&'static str, Value); 2] {
        [
            (
                "scope_verified",
                serde_json::json!({
                    "path": path,
                    "work_item_id": work_item_id,
                    "secondary_loop_allowed": false,
                    "reason": boundary_reason,
                }),
            ),
            (
                "scope_failure_recorded",
                serde_json::json!({
                    "path": path,
                    "work_item_id": work_item_id,
                    "failure_kind": "secondary_loop_boundary",
                    "reason": boundary_reason,
                }),
            ),
        ]
    }

    fn secondary_loop_quality_grade(
        summary: &str,
        continue_reason: Option<&str>,
        verification_satisfied: bool,
        spec_conformant: bool,
    ) -> &'static str {
        let has_summary = !summary.trim().is_empty();
        let has_continue_reason = continue_reason
            .map(str::trim)
            .map(|reason| !reason.is_empty())
            .unwrap_or(false);

        if verification_satisfied && spec_conformant && has_summary && has_continue_reason {
            "useful"
        } else {
            "low_quality"
        }
    }

    fn secondary_loop_quality_trace_payload(
        work_item_id: Option<&str>,
        summary: &str,
        continue_reason: Option<&str>,
        verification_satisfied: bool,
        spec_conformant: bool,
    ) -> Value {
        let loop_quality = Self::secondary_loop_quality_grade(
            summary,
            continue_reason,
            verification_satisfied,
            spec_conformant,
        );
        let verification_status = if loop_quality == "useful" {
            "sufficient"
        } else {
            "weak"
        };
        let summary_excerpt = summary.chars().take(240).collect::<String>();
        let continue_reason_excerpt =
            continue_reason.map(|reason| reason.chars().take(180).collect::<String>());

        serde_json::json!({
            "verification_kind": "secondary_loop_quality",
            "verification_status": verification_status,
            "loop_quality": loop_quality,
            "work_item_id": work_item_id,
            "verification_satisfied": verification_satisfied,
            "spec_conformant": spec_conformant,
            "summary_excerpt": summary_excerpt,
            "continue_reason_present": continue_reason
                .map(str::trim)
                .map(|reason| !reason.is_empty())
                .unwrap_or(false),
            "continue_reason_excerpt": continue_reason_excerpt,
        })
    }

    fn secondary_loop_quality_confidence(loop_quality: &str) -> f64 {
        if loop_quality == "useful" { 0.80 } else { 0.35 }
    }

    fn secondary_loop_promotion_status(
        verification_satisfied: bool,
        spec_conformant: bool,
    ) -> &'static str {
        match (verification_satisfied, spec_conformant) {
            (true, true) => "promoted",
            (true, false) => "deferred_for_review",
            (false, true) => "archived_failed_attempt",
            (false, false) => "rejected",
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn secondary_loop_ledger_entry_for_outcome(
        &self,
        task_run_id: Option<TaskRunId>,
        work_item_id: Option<&str>,
        summary: &str,
        continue_reason: Option<&str>,
        verification_satisfied: bool,
        spec_conformant: bool,
        trace_id: &str,
    ) -> SecondaryLoopLedgerEntry {
        let loop_quality = Self::secondary_loop_quality_grade(
            summary,
            continue_reason,
            verification_satisfied,
            spec_conformant,
        );
        let confidence = Self::secondary_loop_quality_confidence(loop_quality);
        let verification_status = if verification_satisfied {
            "verified"
        } else {
            "unverified"
        };
        let promotion_status =
            Self::secondary_loop_promotion_status(verification_satisfied, spec_conformant);
        let summary_excerpt = summary.chars().take(240).collect::<String>();
        let continue_reason_present = continue_reason
            .map(str::trim)
            .map(|reason| !reason.is_empty())
            .unwrap_or(false);

        let mut evidence_refs = self
            .state
            .work_loop
            .current_task
            .as_ref()
            .map(|task| task.linked_spec_refs.clone())
            .unwrap_or_default();
        evidence_refs.push(format!("trace://{}", trace_id));
        let task_run_id_str = task_run_id.map(|id| id.to_string());
        let created_at = Utc::now();
        let latency_ms_since_turn_request = self
            .state
            .work_loop
            .last_turn_requested_at
            .map(|ts| (created_at - ts).num_milliseconds().max(0))
            .unwrap_or(0);

        SecondaryLoopLedgerEntry {
            proposal_id: Uuid::now_v7().to_string(),
            source_function: "Action::ObserveContinuousTurnOutcome".to_string(),
            actor_instance_id: self.current_instance_id.map(|id| id.to_string()),
            role_profile_id: "daemon.work_loop.secondary_cognition".to_string(),
            current_ask_id: self.state.work_loop.decision_context.current_ask.clone(),
            query_scope_id: self.state.work_loop.decision_context.scope_kind.clone(),
            input_window_ref: self
                .state
                .work_loop
                .decision_context
                .source_turn_id
                .clone()
                .or_else(|| task_run_id_str.clone()),
            evidence_refs,
            proposed_delta: summary_excerpt.clone(),
            verification_status: verification_status.to_string(),
            promotion_status: promotion_status.to_string(),
            confidence,
            impact_metrics: serde_json::json!({
                "loop_quality": loop_quality,
                "verification_satisfied": verification_satisfied,
                "spec_conformant": spec_conformant,
                "continue_reason_present": continue_reason_present,
                "consecutive_low_productivity_turns": self.state.work_loop.consecutive_low_productivity_turns,
                "consecutive_same_subproblem_retries": self.state.work_loop.consecutive_same_work_item_retries,
                "verification_result_events": self.state.telemetry.verification_result_events,
                "scope_contamination_events": self.state.telemetry.scope_contamination_events,
                "latency_ms_since_turn_request": latency_ms_since_turn_request,
                "token_totals": {
                    "prompt": self.state.telemetry.total_prompt_tokens,
                    "completion": self.state.telemetry.total_completion_tokens,
                },
                "runtime_config": {
                    "rfm_level": format!("{:?}", self.state.rfm.level),
                    "autonomy_level": format!("{:?}", self.state.autonomy.level),
                    "work_loop_status": format!("{:?}", self.state.work_loop.status),
                },
                "final_task_outcome": {
                    "task_run_id": task_run_id_str.clone(),
                    "work_item_id": work_item_id,
                    "promotion_status": promotion_status,
                }
            }),
            failure_class: if !verification_satisfied {
                Some("verification".to_string())
            } else if !spec_conformant {
                Some("spec_gap".to_string())
            } else {
                None
            },
            description: format!(
                "continuous outcome graded {} for {}",
                loop_quality,
                work_item_id.unwrap_or("unknown-work-item")
            ),
            trace_id: trace_id.to_string(),
            correlation_id: task_run_id_str.or_else(|| work_item_id.map(str::to_string)),
            created_at,
        }
    }

    fn secondary_eval_trace_payload(
        prediction_type: &str,
        confidence: f64,
        context: &str,
    ) -> Option<Value> {
        if prediction_type != "post_turn_eval" && prediction_type != "thesis_refinement" {
            return None;
        }

        let verification_status = if confidence >= 0.75 {
            "strong"
        } else if confidence >= 0.50 {
            "sufficient"
        } else {
            "weak"
        };

        Some(serde_json::json!({
            "verification_kind": prediction_type,
            "verification_status": verification_status,
            "confidence": confidence.clamp(0.0, 1.0),
            "context": context,
        }))
    }

    fn post_turn_eval_trace_flags(context: &str) -> (bool, bool) {
        let normalized = context.to_ascii_lowercase();
        let answers_missing = normalized.contains("answers=false");
        let consistency_regression = normalized.contains("consistent=false");
        (answers_missing, consistency_regression)
    }

    fn parse_secondary_closure_json_payload(text: &str) -> Option<Value> {
        let start = text.find('{')?;
        let end = text.rfind('}').map(|idx| idx + 1)?;
        if start >= end {
            return None;
        }
        serde_json::from_str::<Value>(&text[start..end]).ok()
    }

    fn evaluate_secondary_closure_audit_payload(payload: &Value) -> Result<(), String> {
        let closure_supported = payload
            .get("closure_supported")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let evidence_sufficiency = payload
            .get("evidence_sufficiency")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_ascii_lowercase();

        let critical_objections = payload
            .get("critical_objections")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|entry| entry.as_str().map(str::trim))
                    .filter(|entry| !entry.is_empty())
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        if !critical_objections.is_empty() {
            return Err(format!(
                "secondary adversarial verifier raised critical objections: {}",
                critical_objections.join("; ")
            ));
        }

        if !closure_supported {
            let reason = payload
                .get("adversarial_summary")
                .and_then(Value::as_str)
                .unwrap_or("secondary adversarial verifier did not support closure");
            return Err(reason.to_string());
        }

        if !matches!(
            evidence_sufficiency.as_str(),
            "sufficient" | "strong" | "adequate"
        ) {
            return Err(format!(
                "secondary adversarial verifier marked evidence as {evidence_sufficiency}"
            ));
        }

        Ok(())
    }

    fn secondary_closure_providers(
        minimax_api_key: String,
        openrouter_api_key: String,
        fallback_model: String,
    ) -> Vec<SecondaryClosureProvider> {
        let mut providers = Vec::with_capacity(2);
        if !minimax_api_key.trim().is_empty() {
            providers.push(SecondaryClosureProvider {
                label: "minimax",
                endpoint: "https://api.minimax.io/v1/chat/completions",
                api_key: minimax_api_key,
                model: "MiniMax-M2.7".to_string(),
            });
        }
        if !openrouter_api_key.trim().is_empty() {
            providers.push(SecondaryClosureProvider {
                label: "openrouter",
                endpoint: "https://openrouter.ai/api/v1/chat/completions",
                api_key: openrouter_api_key,
                model: fallback_model,
            });
        }
        providers
    }

    async fn request_secondary_closure_payload(
        client: &reqwest::Client,
        provider: &SecondaryClosureProvider,
        prompt: &str,
    ) -> Result<Value, String> {
        let mut request_body = serde_json::json!({
            "model": &provider.model,
            "messages": [{"role": "user", "content": prompt}],
            "max_tokens": 700,
            "temperature": 0.0,
        });
        if provider.label == "openrouter" {
            request_body["response_format"] = serde_json::json!({"type": "json_object"});
        }
        let response = tokio::time::timeout(
            std::time::Duration::from_secs(8),
            client
                .post(provider.endpoint)
                .header("Authorization", format!("Bearer {}", provider.api_key))
                .json(&request_body)
                .send(),
        )
        .await
        .map_err(|_| "timeout".to_string())?
        .map_err(|_| "transport error".to_string())?;

        if !response.status().is_success() {
            return Err(format!("HTTP {}", response.status().as_u16()));
        }
        let data = response
            .json::<Value>()
            .await
            .map_err(|_| "unparseable API response".to_string())?;
        let text = data
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .ok_or_else(|| "missing completion payload".to_string())?;
        Self::parse_secondary_closure_json_payload(text)
            .ok_or_else(|| "non-JSON verdict".to_string())
    }

    async fn run_secondary_adversarial_closure_audit(
        task: &SpecLinkedTaskPacket,
        summary: &str,
        continue_reason: Option<&str>,
    ) -> SecondaryClosureAuditVerdict {
        let prompt = format!(
            r#"You are an adversarial closure verifier.
Attempt to disprove the closure claim.
Return ONLY valid JSON.

TASK:
- work_item_id: {}
- title: {}
- task_class: {:?}
- linked_spec_refs: {:?}
- acceptance_criteria: {:?}

CLOSURE_EVIDENCE:
- summary: {}
- continue_reason: {}

Decide whether evidence proves implementation completeness and spec conformance for BD closure.
If evidence is weak, missing, contradictory, or implementation is unproven, reject closure.

Return:
{{
  "closure_supported": true/false,
  "evidence_sufficiency": "sufficient|insufficient|unknown",
  "critical_objections": ["..."] ,
  "major_objections": ["..."],
  "adversarial_summary": "one-sentence verdict",
  "confidence": 0.0
}}"#,
            task.work_item_id,
            task.title,
            task.task_class,
            task.linked_spec_refs,
            task.acceptance_criteria,
            &summary[..summary.len().min(1200)],
            continue_reason
                .map(|value| &value[..value.len().min(1200)])
                .unwrap_or(""),
        );

        let fallback_model = std::env::var("FOCUSA_SECONDARY_CLOSURE_FALLBACK_MODEL")
            .unwrap_or_else(|_| "google/gemini-2.5-flash-lite".to_string());
        let providers = Self::secondary_closure_providers(
            std::env::var("MINIMAX_API_KEY").unwrap_or_default(),
            std::env::var("OPENROUTER_API_KEY").unwrap_or_default(),
            fallback_model,
        );
        if providers.is_empty() {
            return SecondaryClosureAuditVerdict::Rejected {
                reason: "secondary closure verifier unavailable: no configured provider"
                    .to_string(),
            };
        }

        let client = reqwest::Client::new();
        let mut unavailable = Vec::new();
        for provider in providers {
            match Self::request_secondary_closure_payload(&client, &provider, &prompt).await {
                Ok(payload) => {
                    return match Self::evaluate_secondary_closure_audit_payload(&payload) {
                        Ok(()) => SecondaryClosureAuditVerdict::Approved,
                        Err(reason) => SecondaryClosureAuditVerdict::Rejected { reason },
                    };
                }
                Err(reason) => unavailable.push(format!("{}: {}", provider.label, reason)),
            }
        }

        SecondaryClosureAuditVerdict::Rejected {
            reason: format!(
                "secondary closure verifier unavailable: {}",
                unavailable.join("; ")
            ),
        }
    }

    fn secondary_loop_closure_replay_evidence(
        &self,
        task_run_id: Option<TaskRunId>,
        work_item_id: Option<&str>,
    ) -> Option<SecondaryLoopClosureReplayEvidence> {
        let replay_summary = crate::replay::secondary_loop_comparative_summary_from_replay(
            &self.persistence,
            &crate::replay::ReplayConfig {
                from: None,
                until: None,
                session_id: self
                    .state
                    .session
                    .as_ref()
                    .map(|session| session.session_id),
                frame_id: None,
            },
        )
        .ok()?;

        let task_run_correlation = task_run_id.map(|id| id.to_string());
        let work_item_correlation = work_item_id.map(|id| id.to_string());
        let task_pair = replay_summary.task_pairs.iter().find(|pair| {
            task_run_correlation.as_deref() == Some(pair.correlation_id.as_str())
                || work_item_correlation.as_deref() == Some(pair.correlation_id.as_str())
        });

        Some(SecondaryLoopClosureReplayEvidence {
            replay_events_scanned: replay_summary.replay_events_scanned,
            secondary_loop_outcome_events: replay_summary.secondary_loop_outcome_events,
            comparative_improvement_pairs: replay_summary.comparative_improvement_pairs,
            task_pair_observed: task_pair
                .map(|pair| pair.comparative_improvement_observed)
                .unwrap_or(false),
            task_pair_correlation_id: task_pair.map(|pair| pair.correlation_id.clone()),
        })
    }

    fn build_bd_closure_certificate(
        task: &SpecLinkedTaskPacket,
        summary: &str,
        continue_reason: Option<&str>,
        verification_satisfied: bool,
        spec_conformant: bool,
        replay_evidence: Option<&SecondaryLoopClosureReplayEvidence>,
    ) -> (String, String) {
        let certificate_id = format!("clcert-{}", Uuid::now_v7());
        let summarized_evidence = format!(
            "{} {}",
            summary.chars().take(320).collect::<String>(),
            continue_reason
                .unwrap_or_default()
                .chars()
                .take(320)
                .collect::<String>()
        );

        let mut hasher = DefaultHasher::new();
        task.work_item_id.hash(&mut hasher);
        task.title.hash(&mut hasher);
        task.linked_spec_refs.hash(&mut hasher);
        task.acceptance_criteria.hash(&mut hasher);
        summarized_evidence.hash(&mut hasher);
        verification_satisfied.hash(&mut hasher);
        spec_conformant.hash(&mut hasher);
        if let Some(replay_evidence) = replay_evidence {
            replay_evidence.replay_events_scanned.hash(&mut hasher);
            replay_evidence
                .secondary_loop_outcome_events
                .hash(&mut hasher);
            replay_evidence
                .comparative_improvement_pairs
                .hash(&mut hasher);
            replay_evidence.task_pair_observed.hash(&mut hasher);
            replay_evidence.task_pair_correlation_id.hash(&mut hasher);
        }
        let evidence_hash = format!("{:016x}", hasher.finish());

        let spec_refs = if task.linked_spec_refs.is_empty() {
            "none".to_string()
        } else {
            task.linked_spec_refs.join("; ")
        };

        let acceptance_refs = if task.acceptance_criteria.is_empty() {
            "none".to_string()
        } else {
            task.acceptance_criteria
                .iter()
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
                .join(" | ")
        };

        let replay_summary = if let Some(replay_evidence) = replay_evidence {
            format!(
                "events_scanned={} outcomes={} comparative_pairs={} current_task_pair_observed={} current_task_pair_id={}",
                replay_evidence.replay_events_scanned,
                replay_evidence.secondary_loop_outcome_events,
                replay_evidence.comparative_improvement_pairs,
                replay_evidence.task_pair_observed,
                replay_evidence
                    .task_pair_correlation_id
                    .as_deref()
                    .unwrap_or("none")
            )
        } else {
            "events_scanned=unknown outcomes=unknown comparative_pairs=unknown current_task_pair_observed=unknown current_task_pair_id=none".to_string()
        };

        let note = format!(
            "Closure certificate {certificate_id}: verifier=secondary_adversarial_minimax verdict=approved verification_satisfied={verification_satisfied} spec_conformant={spec_conformant} evidence_hash={evidence_hash} spec_refs=[{spec_refs}] acceptance=[{acceptance_refs}] policy_refs=[doc79§13.2b,doc79§13.2c,doc78§5.1a] replay_comparative=[{replay_summary}] evidence={}",
            summarized_evidence.chars().take(380).collect::<String>()
        );

        (certificate_id, note)
    }

    fn subject_hijack_trace_flags(
        operator_subject: &str,
        active_subject_after_routing: &str,
    ) -> (bool, bool) {
        let normalize = |value: &str| {
            value
                .to_ascii_lowercase()
                .chars()
                .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { ' ' })
                .collect::<String>()
        };

        let normalized_operator = normalize(operator_subject);
        let normalized_active = normalize(active_subject_after_routing);

        let operator_tokens: Vec<&str> = normalized_operator
            .split_whitespace()
            .filter(|token| token.len() >= 4)
            .collect();
        let active_tokens: Vec<&str> = normalized_active
            .split_whitespace()
            .filter(|token| token.len() >= 4)
            .collect();

        let has_token_overlap = if !operator_tokens.is_empty() && !active_tokens.is_empty() {
            operator_tokens
                .iter()
                .any(|token| active_tokens.iter().any(|candidate| candidate == token))
        } else {
            normalized_operator
                .split_whitespace()
                .all(|token| normalized_active.contains(token))
                || normalized_active
                    .split_whitespace()
                    .all(|token| normalized_operator.contains(token))
        };

        let subject_hijack_occurred = !normalized_operator.trim().is_empty()
            && !normalized_active.trim().is_empty()
            && normalized_operator.trim() != normalized_active.trim()
            && !has_token_overlap;
        let subject_hijack_prevented = !subject_hijack_occurred;

        (subject_hijack_prevented, subject_hijack_occurred)
    }

    #[allow(clippy::too_many_arguments)]
    fn secondary_closure_trace_payloads(
        task: &SpecLinkedTaskPacket,
        decision_context: &WorkLoopDecisionContext,
        consulted_constraints: &[String],
        consulted_decisions: &[String],
        verdict: &str,
        reason: Option<&str>,
        evidence_summary: &str,
        certificate_id: Option<&str>,
        replay_evidence: Option<&SecondaryLoopClosureReplayEvidence>,
    ) -> Vec<(&'static str, Value)> {
        let operator_subject = decision_context
            .current_ask
            .as_ref()
            .filter(|value| !value.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| task.title.clone());
        let active_subject_after_routing = task.title.clone();
        let prior_mission_reused = matches!(
            decision_context.scope_kind.as_deref(),
            Some("mission_carryover")
        );
        let focus_slice_size = consulted_constraints.len()
            + consulted_decisions.len()
            + decision_context.excluded_context_labels.len();
        let focus_slice_relevance_score = match decision_context.carryover_policy.as_deref() {
            Some("allow_if_relevant") => 0.90,
            Some("always") => 0.75,
            Some("never") => 0.25,
            _ => 0.60,
        };
        let (subject_hijack_prevented, subject_hijack_occurred) =
            Self::subject_hijack_trace_flags(&operator_subject, &active_subject_after_routing);

        vec![
            (
                "operator_subject",
                serde_json::json!({
                    "operator_subject": operator_subject.clone(),
                    "current_ask": decision_context.current_ask,
                    "scope_kind": decision_context.scope_kind,
                    "ask_kind": decision_context.ask_kind,
                }),
            ),
            (
                "active_subject_after_routing",
                serde_json::json!({
                    "active_subject_after_routing": active_subject_after_routing.clone(),
                    "work_item_id": task.work_item_id,
                }),
            ),
            (
                "subject_hijack_prevented",
                serde_json::json!({
                    "subject_hijack_prevented": subject_hijack_prevented,
                    "operator_subject": operator_subject,
                    "active_subject_after_routing": active_subject_after_routing.clone(),
                }),
            ),
            (
                "subject_hijack_occurred",
                serde_json::json!({
                    "subject_hijack_occurred": subject_hijack_occurred,
                    "active_subject_after_routing": active_subject_after_routing,
                }),
            ),
            (
                "steering_detected",
                serde_json::json!({
                    "steering_detected": decision_context.operator_steering_detected,
                    "source_turn_id": decision_context.source_turn_id,
                }),
            ),
            (
                "prior_mission_reused",
                serde_json::json!({
                    "prior_mission_reused": prior_mission_reused,
                    "carryover_policy": decision_context.carryover_policy,
                }),
            ),
            (
                "focus_slice_size",
                serde_json::json!({
                    "focus_slice_size": focus_slice_size,
                    "excluded_context_labels": decision_context.excluded_context_labels,
                }),
            ),
            (
                "focus_slice_relevance_score",
                serde_json::json!({
                    "focus_slice_relevance_score": focus_slice_relevance_score,
                    "excluded_context_reason": decision_context.excluded_context_reason,
                }),
            ),
            (
                "verification_result",
                serde_json::json!({
                    "verification_kind": "secondary_adversarial_closure",
                    "verification_status": verdict,
                    "stop_reason": reason,
                    "verification_refs": task.linked_spec_refs,
                    "acceptance_criteria": task.acceptance_criteria,
                    "constraints_consulted": consulted_constraints,
                    "decisions_consulted": consulted_decisions,
                    "certificate_id": certificate_id,
                    "evidence_summary": evidence_summary,
                    "replay_events_scanned": replay_evidence.map(|e| e.replay_events_scanned),
                    "replay_secondary_loop_outcome_events": replay_evidence.map(|e| e.secondary_loop_outcome_events),
                    "replay_comparative_improvement_pairs": replay_evidence.map(|e| e.comparative_improvement_pairs),
                    "replay_current_task_pair_observed": replay_evidence.map(|e| e.task_pair_observed),
                    "replay_current_task_pair_id": replay_evidence.and_then(|e| e.task_pair_correlation_id.as_deref()),
                }),
            ),
            (
                if verdict == "approved" {
                    "final_state_transition"
                } else {
                    "blockers_failures_emitted"
                },
                serde_json::json!({
                    "transition": if verdict == "approved" { "close_committed" } else { "close_blocked" },
                    "work_item_id": task.work_item_id,
                    "reason": reason,
                }),
            ),
        ]
    }

    fn append_trace_event_with_id(&mut self, event_type: &str, payload: Value) -> String {
        self.state.telemetry.total_events += 1;
        if event_type == "verification_result" {
            self.state.telemetry.verification_result_events += 1;
            let has_decision_consult = payload
                .get("decisions_consulted")
                .and_then(Value::as_array)
                .map(|entries| !entries.is_empty())
                .unwrap_or(false);
            if has_decision_consult {
                self.state.telemetry.decision_consult_events += 1;
            }
            if payload
                .get("subject_hijack_prevented")
                .and_then(Value::as_bool)
                == Some(true)
            {
                self.state.telemetry.subject_hijack_prevented_events += 1;
            }
            if payload
                .get("subject_hijack_occurred")
                .and_then(Value::as_bool)
                == Some(true)
            {
                self.state.telemetry.subject_hijack_occurred_events += 1;
            }
            if payload.get("verification_kind").and_then(Value::as_str)
                == Some("secondary_loop_quality")
            {
                match payload.get("loop_quality").and_then(Value::as_str) {
                    Some("useful") => self.state.telemetry.secondary_loop_useful_events += 1,
                    Some("low_quality") => {
                        self.state.telemetry.secondary_loop_low_quality_events += 1
                    }
                    _ => {}
                }
            }
        }
        if event_type == "scope_contamination_detected" {
            self.state.telemetry.scope_contamination_events += 1;
        }
        if event_type == "subject_hijack_prevented" {
            self.state.telemetry.subject_hijack_prevented_events += 1;
        }
        if event_type == "subject_hijack_occurred" {
            self.state.telemetry.subject_hijack_occurred_events += 1;
        }

        let event_id = Uuid::now_v7().to_string();
        self.state.telemetry.trace_events.push(serde_json::json!({
            "event_id": event_id,
            "event_type": event_type,
            "timestamp": Utc::now().to_rfc3339(),
            "payload": payload,
        }));
        if self.state.telemetry.trace_events.len() > 5000 {
            let overflow = self.state.telemetry.trace_events.len() - 5000;
            self.state.telemetry.trace_events.drain(0..overflow);
        }
        event_id
    }

    fn append_trace_event(&mut self, event_type: &str, payload: Value) {
        let _ = self.append_trace_event_with_id(event_type, payload);
    }

    fn append_secondary_loop_ledger_entry(&mut self, entry: SecondaryLoopLedgerEntry) {
        self.state.telemetry.secondary_loop_ledger.push(entry);
        if self.state.telemetry.secondary_loop_ledger.len() > 2000 {
            let overflow = self.state.telemetry.secondary_loop_ledger.len() - 2000;
            self.state.telemetry.secondary_loop_archived_events += overflow as u64;
            self.state
                .telemetry
                .secondary_loop_ledger
                .drain(0..overflow);
        }
    }

    fn trace_continuation_boundary(
        &mut self,
        path: &str,
        work_item_id: Option<&str>,
        boundary_reason: &str,
    ) {
        for (event_type, payload) in
            Self::continuation_boundary_trace_payloads(path, work_item_id, boundary_reason)
        {
            self.append_trace_event(event_type, payload);
        }
    }

    fn current_focus_consults(&self) -> (Vec<String>, Vec<String>) {
        self.state
            .focus_stack
            .active_id
            .and_then(|frame_id| {
                self.state
                    .focus_stack
                    .frames
                    .iter()
                    .find(|frame| frame.id == frame_id)
            })
            .map(|frame| {
                (
                    frame.focus_state.constraints.clone(),
                    frame.focus_state.decisions.clone(),
                )
            })
            .unwrap_or_else(|| (Vec::new(), Vec::new()))
    }

    fn record_secondary_loop_quality_trace(
        &mut self,
        work_item_id: Option<&str>,
        summary: &str,
        continue_reason: Option<&str>,
        verification_satisfied: bool,
        spec_conformant: bool,
    ) -> String {
        let (consulted_constraints, consulted_decisions) = self.current_focus_consults();
        let decision_context = &self.state.work_loop.decision_context;

        let operator_subject = decision_context
            .current_ask
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| {
                self.state
                    .work_loop
                    .current_task
                    .as_ref()
                    .map(|task| task.title.clone())
            })
            .or_else(|| work_item_id.map(str::to_string))
            .unwrap_or_else(|| "unknown-work-item".to_string());
        let active_subject_after_routing = self
            .state
            .work_loop
            .current_task
            .as_ref()
            .map(|task| task.title.clone())
            .or_else(|| work_item_id.map(str::to_string))
            .unwrap_or_else(|| "unknown-work-item".to_string());
        let (subject_hijack_prevented, subject_hijack_occurred) =
            Self::subject_hijack_trace_flags(&operator_subject, &active_subject_after_routing);

        let prior_mission_reused = matches!(
            decision_context.scope_kind.as_deref(),
            Some("mission_carryover")
        );
        let focus_slice_size = consulted_constraints.len()
            + consulted_decisions.len()
            + decision_context.excluded_context_labels.len();
        let focus_slice_relevance_score = match decision_context.carryover_policy.as_deref() {
            Some("allow_if_relevant") => 0.90,
            Some("always") => 0.75,
            Some("never") => 0.25,
            _ => 0.60,
        };
        let evidence_refs = self
            .state
            .work_loop
            .current_task
            .as_ref()
            .map(|task| task.linked_spec_refs.clone())
            .unwrap_or_default();

        let promotion_status =
            Self::secondary_loop_promotion_status(verification_satisfied, spec_conformant);
        let continuation_decision = if subject_hijack_occurred {
            "suppress"
        } else if verification_satisfied && spec_conformant {
            "continue"
        } else {
            "block"
        };
        let stop_reason = if subject_hijack_occurred {
            Some("subject_hijack_occurred")
        } else if !verification_satisfied && !spec_conformant {
            Some("verification_and_spec_gap")
        } else if !verification_satisfied {
            Some("verification_unsatisfied")
        } else if !spec_conformant {
            Some("spec_non_conformant")
        } else {
            None
        };
        let loop_objective = continue_reason
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| decision_context.current_ask.clone())
            .unwrap_or_else(|| "continuous_turn_outcome_quality".to_string());

        let mut payload = Self::secondary_loop_quality_trace_payload(
            work_item_id,
            summary,
            continue_reason,
            verification_satisfied,
            spec_conformant,
        );
        if let Some(map) = payload.as_object_mut() {
            map.insert(
                "loop_objective".to_string(),
                serde_json::json!(loop_objective),
            );
            map.insert(
                "operator_subject".to_string(),
                serde_json::json!(operator_subject),
            );
            map.insert(
                "active_subject_after_routing".to_string(),
                serde_json::json!(active_subject_after_routing),
            );
            map.insert(
                "current_ask".to_string(),
                serde_json::json!(decision_context.current_ask),
            );
            map.insert(
                "scope_used".to_string(),
                serde_json::json!(decision_context.scope_kind),
            );
            map.insert(
                "ask_kind".to_string(),
                serde_json::json!(decision_context.ask_kind),
            );
            map.insert(
                "excluded_context_reason".to_string(),
                serde_json::json!(decision_context.excluded_context_reason),
            );
            map.insert(
                "excluded_context_labels".to_string(),
                serde_json::json!(decision_context.excluded_context_labels),
            );
            map.insert(
                "constraints_consulted".to_string(),
                serde_json::json!(consulted_constraints),
            );
            map.insert(
                "decisions_consulted".to_string(),
                serde_json::json!(consulted_decisions),
            );
            map.insert(
                "evidence_refs".to_string(),
                serde_json::json!(evidence_refs),
            );
            map.insert(
                "prior_mission_reused".to_string(),
                serde_json::json!(prior_mission_reused),
            );
            map.insert(
                "focus_slice_size".to_string(),
                serde_json::json!(focus_slice_size),
            );
            map.insert(
                "focus_slice_relevance_score".to_string(),
                serde_json::json!(focus_slice_relevance_score),
            );
            map.insert(
                "subject_hijack_prevented".to_string(),
                serde_json::json!(subject_hijack_prevented),
            );
            map.insert(
                "subject_hijack_occurred".to_string(),
                serde_json::json!(subject_hijack_occurred),
            );
            map.insert(
                "continuation_decision".to_string(),
                serde_json::json!(continuation_decision),
            );
            map.insert(
                "promotion_status".to_string(),
                serde_json::json!(promotion_status),
            );
            map.insert("stop_reason".to_string(), serde_json::json!(stop_reason));
        }
        self.append_trace_event_with_id("verification_result", payload)
    }

    fn record_secondary_closure_trace(
        &mut self,
        task: &SpecLinkedTaskPacket,
        verdict: &str,
        reason: Option<&str>,
        evidence_summary: &str,
        certificate_id: Option<&str>,
        replay_evidence: Option<&SecondaryLoopClosureReplayEvidence>,
    ) {
        let (consulted_constraints, consulted_decisions) = self.current_focus_consults();

        let payloads = Self::secondary_closure_trace_payloads(
            task,
            &self.state.work_loop.decision_context,
            &consulted_constraints,
            &consulted_decisions,
            verdict,
            reason,
            evidence_summary,
            certificate_id,
            replay_evidence,
        );
        for (event_type, payload) in payloads {
            self.append_trace_event(event_type, payload);
        }
    }

    fn work_item_provider_and_root(
        &self,
    ) -> anyhow::Result<(WorkItemProvider, std::path::PathBuf)> {
        let root = self
            .state
            .work_loop
            .execution_scope
            .as_ref()
            .map(|scope| scope.root_scope.root_path.clone())
            .context("Work Loop execution scope is not bound to a project root")?;
        let configured = self.state.work_loop.policy.work_item_provider;
        let provider = if configured == WorkItemProvider::None && root.join(".beads").exists() {
            WorkItemProvider::Bd
        } else {
            configured
        };
        Ok((provider, root))
    }

    fn work_item_adapter(provider: WorkItemProvider) -> anyhow::Result<Arc<dyn ProviderAdapter>> {
        match provider {
            WorkItemProvider::Bd => Ok(Arc::new(BdAdapter::new())),
            WorkItemProvider::None => Ok(Arc::new(NoneAdapter::new())),
            unsupported => anyhow::bail!(
                "work item provider {unsupported} has no registered traversal adapter"
            ),
        }
    }

    fn closure_kind_for_task(task: &SpecLinkedTaskPacket) -> ClosureKind {
        match task.task_class {
            TaskClass::DocSpec => ClosureKind::Docs,
            TaskClass::Architecture => ClosureKind::Investigation,
            TaskClass::Integration => ClosureKind::Deploy,
            TaskClass::Code | TaskClass::Refactor | TaskClass::Unknown => ClosureKind::Code,
        }
    }

    #[allow(clippy::result_large_err)]
    async fn complete_work_item_via_lifecycle(
        &self,
        task: &SpecLinkedTaskPacket,
        summary: &str,
        mut citations: Vec<EvidenceCitation>,
    ) -> Result<ClosureClaim, ClosureBlock> {
        let scope = self
            .state
            .work_loop
            .execution_scope
            .as_ref()
            .ok_or_else(|| {
                ClosureBlock::new(
                    "authority_scope_invalid",
                    "execution_scope_required",
                    "Work Loop closure requires a reducer-owned execution scope",
                    "bind the Work Loop to a verified project and continuity before retrying",
                    LifecycleStage::Prepare,
                )
            })?;
        let workpoint_id = self.state.work_loop.execution_workpoint_id.ok_or_else(|| {
            ClosureBlock::new(
                "authority_scope_invalid",
                "canonical_workpoint_required",
                "Work Loop closure requires an active canonical Workpoint",
                "checkpoint and bind the active Workpoint before retrying closure",
                LifecycleStage::Prepare,
            )
        })?;
        let workpoint = self
            .state
            .workpoint
            .records
            .iter()
            .find(|record| record.workpoint_id == workpoint_id && record.canonical)
            .ok_or_else(|| {
                ClosureBlock::new(
                    "authority_scope_invalid",
                    "canonical_workpoint_not_found",
                    "the active Workpoint is missing or non-canonical",
                    "resume or checkpoint a canonical Workpoint in this workstream",
                    LifecycleStage::Prepare,
                )
            })?;
        let root = scope.root_scope.root_path.clone();
        if workpoint.project_root.as_deref() != Some(root.to_string_lossy().as_ref())
            || workpoint.continuity_id.as_deref() != Some(scope.continuity_id.as_str())
        {
            return Err(ClosureBlock::new(
                "scope_mismatch",
                "workpoint_workstream_mismatch",
                "active Workpoint does not belong to the Work Loop execution workstream",
                "checkpoint a Workpoint with the exact project_root and continuity_id",
                LifecycleStage::Prepare,
            ));
        }
        citations.push(EvidenceCitation {
            kind: EvidenceKind::Workpoint,
            ref_: workpoint_id.to_string(),
            line: None,
            line_end: None,
            required: true,
            result: None,
            verified: false,
        });
        let (provider, project_root) = self.work_item_provider_and_root().map_err(|error| {
            ClosureBlock::new(
                "provider_resolution_failed",
                "work_item_provider_unavailable",
                error.to_string(),
                "configure an operational WorkItem provider for this project",
                LifecycleStage::Prepare,
            )
        })?;
        let closure_kind = Self::closure_kind_for_task(task);
        Lifecycle::open_for_kind(closure_kind)
            .run_scoped(
                "focusa-work-loop",
                WorkItemRef {
                    provider,
                    provider_item_id: task.work_item_id.clone(),
                    project_root,
                    external_url: None,
                },
                summary,
                closure_kind,
                citations,
                ClosureAuthorityContext {
                    continuity_id: scope.continuity_id.clone(),
                    workpoint_id: workpoint_id.to_string(),
                    agent_session_id: self.state.work_loop.transport_session_id.clone(),
                },
            )
            .await
    }

    fn work_item_is_deferred(&self, work_item_id: &str) -> bool {
        self.state
            .work_loop
            .deferred_items
            .iter()
            .any(|item| item.work_item_id == work_item_id)
    }

    fn task_packet_from_work_item(item: WorkItem) -> SpecLinkedTaskPacket {
        let title = item.title;
        SpecLinkedTaskPacket {
            work_item_id: item.provider_item_id,
            task_class: Self::infer_task_class(&title),
            title,
            linked_spec_refs: item.spec_refs,
            acceptance_criteria: item.acceptance_criteria,
            required_verification_tier: Some("task-class".to_string()),
            allowed_scope: vec![],
            dependencies: item
                .dependencies
                .into_iter()
                .map(|dependency| dependency.provider_item_id)
                .collect(),
            tranche_id: None,
            blocker_class: item.blocked_reason.map(|_| BlockerClass::Dependency),
            checkpoint_summary: None,
        }
    }

    async fn next_ready_packet_global(
        &self,
        skip_work_item_id: Option<&str>,
    ) -> anyhow::Result<Option<SpecLinkedTaskPacket>> {
        let (provider, project_root) = self.work_item_provider_and_root()?;
        let adapter = Self::work_item_adapter(provider)?;
        if !adapter.detect().await {
            anyhow::bail!("work item provider {provider} is not operational");
        }
        let query = WorkItemQuery {
            project_root,
            parent: None,
            limit: 1_000,
        };
        let items = adapter.list(&query).await?;
        let readiness = evaluate_readiness(&items, &query);
        Ok(readiness
            .ready
            .into_iter()
            .find(|item| {
                skip_work_item_id != Some(item.provider_item_id.as_str())
                    && !self.work_item_is_deferred(&item.provider_item_id)
            })
            .map(Self::task_packet_from_work_item)
            .map(|packet| self.adapt_packet_for_current_loop_state(packet)))
    }

    async fn next_ready_packet_for_parent(
        &self,
        parent_work_item_id: &str,
    ) -> anyhow::Result<Option<SpecLinkedTaskPacket>> {
        let (provider, project_root) = self.work_item_provider_and_root()?;
        let adapter = Self::work_item_adapter(provider)?;
        if !adapter.detect().await {
            anyhow::bail!("work item provider {provider} is not operational");
        }
        let query = WorkItemQuery {
            parent: Some(WorkItemRef {
                provider,
                provider_item_id: parent_work_item_id.to_string(),
                project_root: project_root.clone(),
                external_url: None,
            }),
            project_root,
            limit: 1_000,
        };
        let items = adapter.list(&query).await?;
        let readiness = evaluate_readiness(&items, &query);
        if let Some(item) = readiness
            .ready
            .into_iter()
            .find(|item| !self.work_item_is_deferred(&item.provider_item_id))
        {
            return Ok(Some(self.adapt_packet_for_current_loop_state(
                Self::task_packet_from_work_item(item),
            )));
        }
        Ok(None)
    }

    async fn tranche_has_remaining_ready_work(
        &self,
        tranche_id: &str,
        current_work_item_id: Option<&str>,
    ) -> anyhow::Result<bool> {
        let (provider, project_root) = self.work_item_provider_and_root()?;
        let adapter = Self::work_item_adapter(provider)?;
        if !adapter.detect().await {
            anyhow::bail!("work item provider {provider} is not operational");
        }
        let query = WorkItemQuery {
            parent: Some(WorkItemRef {
                provider,
                provider_item_id: tranche_id.to_string(),
                project_root: project_root.clone(),
                external_url: None,
            }),
            project_root,
            limit: 1_000,
        };
        let items = adapter.list(&query).await?;
        Ok(evaluate_readiness(&items, &query).ready.iter().any(|item| {
            current_work_item_id != Some(item.provider_item_id.as_str())
                && !self.work_item_is_deferred(&item.provider_item_id)
        }))
    }

    fn adapt_packet_for_current_loop_state(
        &self,
        mut packet: SpecLinkedTaskPacket,
    ) -> SpecLinkedTaskPacket {
        if packet.acceptance_criteria.is_empty() {
            packet.acceptance_criteria = vec![
                format!("implement linked spec for {}", packet.title),
                "record verified BD transition before close".to_string(),
            ];
        }
        if packet.required_verification_tier.as_deref() == Some("task-class")
            || packet.required_verification_tier.is_none()
        {
            packet.required_verification_tier =
                Some(Self::verification_tier_for_task_class(packet.task_class).to_string());
        }
        if self.state.work_loop.status == WorkLoopStatus::TransportDegraded {
            packet.allowed_scope = vec![
                "narrow-scope-only".to_string(),
                "checkpoint-before-broadening".to_string(),
            ];
            packet.required_verification_tier = Some("heightened-degraded".to_string());
            packet.checkpoint_summary = Some(
                "transport degraded: narrow scope and checkpoint/verify aggressively".to_string(),
            );
        }
        if let Some(delegation) = self.state.work_loop.delegated_authorship.as_ref() {
            packet
                .allowed_scope
                .push(format!("delegated-scope:{}", delegation.scope));
            let cascade_note = format!(
                "authoritative amendment by {} within scope {}{}",
                delegation.delegate_id,
                delegation.scope,
                delegation
                    .amendment_summary
                    .as_ref()
                    .map(|s| format!(": {s}"))
                    .unwrap_or_default()
            );
            packet.checkpoint_summary = Some(match packet.checkpoint_summary.take() {
                Some(existing) => format!("{} | {}", existing, cascade_note),
                None => cascade_note,
            });
        }
        packet
    }

    fn work_item_is_risky_under_degradation(title: &str) -> bool {
        let lower = title.to_ascii_lowercase();
        [
            "delete",
            "drop",
            "remove",
            "rename",
            "migrate",
            "rewrite",
            "destructive",
            "governance",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
    }

    /// Translate Action → FocusaEvent(s).
    ///
    /// This is where IDs are generated and command parameters become event data.
    /// The resulting events are deterministic inputs to the reducer.
    async fn translate_action(&mut self, action: Action) -> anyhow::Result<Vec<FocusaEvent>> {
        match action {
            // ─── Session ─────────────────────────────────────────────────
            Action::InstanceConnect { kind } => {
                let instance_id = Uuid::now_v7();
                self.current_instance_id = Some(instance_id);
                Ok(vec![FocusaEvent::InstanceConnected { instance_id, kind }])
            }

            Action::InstanceDisconnect {
                instance_id,
                reason,
            } => {
                if self.current_instance_id == Some(instance_id) {
                    self.current_instance_id = None;
                }
                Ok(vec![FocusaEvent::InstanceDisconnected {
                    instance_id,
                    reason,
                }])
            }

            Action::StartSession {
                adapter_id,
                workspace_id,
                project_root,
                continuity_id,
                instance_id,
            } => {
                if instance_id.is_some() {
                    self.current_instance_id = instance_id;
                }
                Ok(vec![FocusaEvent::SessionStarted {
                    session_id: Uuid::now_v7(),
                    adapter_id,
                    workspace_id,
                    project_root,
                    continuity_id,
                }])
            }

            // §36.4: Session resume — emit SessionRestored event
            // Daemon pre-loads state from disk at startup; this signals completion.
            Action::ResumeSession { session_id } => {
                tracing::info!(session_id = %session_id, "Session resume requested");
                Ok(vec![FocusaEvent::SessionRestored { session_id }])
            }

            Action::CloseSession {
                reason,
                instance_id: _,
            } => Ok(vec![FocusaEvent::SessionClosed { reason }]),

            Action::CheckpointFrame { frame_id, reason } => {
                let target_frame =
                    frame_id
                        .or(self.state.focus_stack.active_id)
                        .ok_or_else(|| {
                            anyhow::anyhow!("no active frame available for checkpoint ({})", reason)
                        })?;
                self.update_checkpoint(target_frame);
                self.persist_reducer_batch(Vec::new(), true).await?;
                self.sync_shared_state().await;
                Ok(vec![])
            }

            Action::CompactContext {
                force,
                tier,
                turn_count: _,
                surface: _,
            } => {
                if let Some(frame_id) = self.state.focus_stack.active_id {
                    self.update_checkpoint(frame_id);
                }
                if let Some(session_id) = self.state.session.as_ref().map(|s| s.session_id) {
                    let threshold = if force || tier == "micro" { 1 } else { 1000 };
                    crate::clt::compact_if_needed(
                        &mut self.state.clt,
                        Some(session_id),
                        threshold,
                        50,
                    )
                    .await;
                }
                self.persist_reducer_batch(Vec::new(), true).await?;
                self.sync_shared_state().await;
                Ok(vec![])
            }

            Action::ThreadAttach {
                instance_id,
                session_id,
                thread_id,
                role,
            } => {
                self.current_instance_id = Some(instance_id);
                self.current_thread_id = Some(thread_id);
                Ok(vec![FocusaEvent::ThreadAttached {
                    instance_id,
                    session_id,
                    thread_id,
                    role,
                }])
            }

            Action::ThreadDetach {
                instance_id,
                session_id,
                thread_id,
                reason,
            } => Ok(vec![FocusaEvent::ThreadDetached {
                instance_id,
                session_id,
                thread_id,
                reason,
            }]),

            Action::SubmitProposal {
                workstream,
                kind,
                source,
                payload,
                deadline_ms,
                score,
            } => Ok(vec![FocusaEvent::ProposalSubmitted {
                workstream,
                proposal_id: Uuid::now_v7(),
                kind,
                source,
                payload,
                deadline_ms,
                score,
            }]),

            Action::LogConfidence {
                prediction_type,
                confidence,
                context,
            } => {
                if let Err(e) =
                    self.persistence
                        .log_confidence(&prediction_type, confidence, &context)
                {
                    tracing::warn!("Calibration log failed: {}", e);
                }
                if let Some(payload) =
                    Self::secondary_eval_trace_payload(&prediction_type, confidence, &context)
                {
                    self.append_trace_event("verification_result", payload);
                }
                if prediction_type == "post_turn_eval" {
                    let (answers_missing, consistency_regression) =
                        Self::post_turn_eval_trace_flags(&context);
                    if answers_missing {
                        self.append_trace_event(
                            "wrong_question_detected",
                            serde_json::json!({
                                "source": "post_turn_eval",
                                "reason": "answers=false",
                                "context": context,
                            }),
                        );
                    }
                    if consistency_regression {
                        self.append_trace_event(
                            "scope_contamination_detected",
                            serde_json::json!({
                                "source": "post_turn_eval",
                                "reason": "consistent=false",
                                "context": context,
                            }),
                        );
                    }
                }
                Ok(vec![])
            }

            Action::UpdateThesis {
                frame_id: _,
                thesis,
            } => {
                let thread_id = self
                    .state
                    .threads
                    .iter()
                    .find(|t| t.status == crate::types::ThreadStatus::Active)
                    .or_else(|| self.state.threads.first())
                    .map(|t| t.id);
                if let Some(thread_id) = thread_id {
                    tracing::info!(thread_id = %thread_id, "Thread thesis update queued via reducer event");
                    Ok(vec![FocusaEvent::ThreadThesisUpdated { thread_id, thesis }])
                } else {
                    tracing::warn!("No threads available for thesis update");
                    Ok(vec![])
                }
            }

            // ─── Continuous Work Loop ─────────────────────────────────
            Action::EnableContinuousWork {
                project_run_id,
                policy,
                scope,
                work_item_id,
                workpoint_id,
            } => {
                let workpoint = self
                    .state
                    .workpoint
                    .records
                    .iter()
                    .find(|record| record.workpoint_id == workpoint_id && record.canonical)
                    .ok_or_else(|| {
                        anyhow::anyhow!("canonical Workpoint {workpoint_id} not found")
                    })?;
                if workpoint.project_root.as_deref()
                    != Some(scope.root_scope.root_path.to_string_lossy().as_ref())
                    || workpoint.continuity_id.as_deref() != Some(scope.continuity_id.as_str())
                    || workpoint.work_item_id.as_deref() != Some(work_item_id.as_str())
                {
                    return Err(anyhow::anyhow!(
                        "Workpoint {workpoint_id} does not match execution scope and root WorkItem"
                    ));
                }
                Ok(vec![
                    FocusaEvent::ContinuousWorkModeEnabled {
                        project_run_id,
                        policy,
                        scope: Some(scope),
                        work_item_id: Some(work_item_id),
                        workpoint_id: Some(workpoint_id),
                    },
                    FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                        checkpoint_id: Uuid::now_v7(),
                        summary: "checkpoint: continuous work enabled".to_string(),
                    },
                ])
            }

            Action::SetContinuousWorkItem {
                task_run_id,
                packet,
            } => {
                let packet = self.adapt_packet_for_current_loop_state(packet);
                if !packet.has_authoritative_grounding() {
                    return Err(anyhow::anyhow!(
                        "continuous work item {} missing linked_spec_refs",
                        packet.work_item_id
                    ));
                }
                Ok(vec![
                    FocusaEvent::ContinuousWorkItemSelected {
                        task_run_id,
                        packet: packet.clone(),
                    },
                    FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                        checkpoint_id: Uuid::now_v7(),
                        summary: format!(
                            "checkpoint: switched to work item {}",
                            packet.work_item_id
                        ),
                    },
                ])
            }

            Action::SetDelegatedContinuousAuthorship {
                delegate_id,
                scope,
                amendment_summary,
            } => {
                let delegate_id = delegate_id.unwrap_or_default();
                if delegate_id.is_empty() {
                    let reason = amendment_summary
                        .unwrap_or_else(|| "delegated authorship cleared".to_string());
                    Ok(vec![FocusaEvent::ContinuousAuthorshipDelegationCleared {
                        reason,
                    }])
                } else {
                    Ok(vec![FocusaEvent::ContinuousAuthorshipDelegated {
                        delegate_id,
                        scope: scope.unwrap_or_else(|| "bounded".to_string()),
                        amendment_summary,
                    }])
                }
            }

            Action::SetContinuousPauseFlags {
                destructive_confirmation_required,
                governance_decision_pending,
                operator_override_active,
                reason,
            } => Ok(vec![FocusaEvent::ContinuousPauseFlagsUpdated {
                destructive_confirmation_required,
                governance_decision_pending,
                operator_override_active,
                reason,
            }]),

            Action::SetContinuousDecisionContext {
                current_ask,
                ask_kind,
                scope_kind,
                carryover_policy,
                excluded_context_reason,
                excluded_context_labels,
                source_turn_id,
                operator_steering_detected,
            } => Ok(vec![FocusaEvent::ContinuousDecisionContextUpdated {
                current_ask,
                ask_kind,
                scope_kind,
                carryover_policy,
                excluded_context_reason,
                excluded_context_labels,
                source_turn_id,
                operator_steering_detected,
            }]),

            Action::AttachContinuousTransportSession {
                adapter,
                session_id,
                scope,
                work_item_id,
                workpoint_id,
            } => {
                if self.state.work_loop.execution_scope.as_ref() != Some(&scope)
                    || self.state.work_loop.execution_work_item_id.as_deref()
                        != Some(work_item_id.as_str())
                    || self.state.work_loop.execution_workpoint_id != Some(workpoint_id)
                {
                    return Err(anyhow::anyhow!(
                        "transport session partition does not match the active Work Loop execution partition"
                    ));
                }
                Ok(vec![FocusaEvent::ContinuousTransportSessionAttached {
                    adapter,
                    session_id,
                    scope,
                    work_item_id,
                    workpoint_id,
                }])
            }

            Action::AbortContinuousTransportSession { reason } => {
                Ok(vec![FocusaEvent::ContinuousTransportAbortForwarded {
                    reason,
                }])
            }

            Action::IngestContinuousTransportEvent {
                sequence,
                kind,
                session_id,
                turn_id,
                summary,
            } => {
                if session_id.as_deref() != self.state.work_loop.transport_session_id.as_deref()
                    || self.state.work_loop.transport_scope != self.state.work_loop.execution_scope
                    || self.state.work_loop.transport_work_item_id
                        != self.state.work_loop.execution_work_item_id
                    || self.state.work_loop.transport_workpoint_id
                        != self.state.work_loop.execution_workpoint_id
                {
                    return Err(anyhow::anyhow!(
                        "transport event rejected: session or execution partition mismatch"
                    ));
                }
                let stream_closed = kind == "stream_closed";
                if stream_closed && session_id.is_none() {
                    anyhow::bail!("transport close requires the attached session id");
                }
                let mut events = vec![FocusaEvent::ContinuousTransportEventIngested {
                    sequence,
                    kind,
                    session_id,
                    turn_id,
                    summary,
                }];
                if stream_closed {
                    // Same admission as the close event: a superseded reader
                    // can neither detach nor degrade its replacement.
                    events.push(FocusaEvent::ContinuousLoopTransportDegraded {
                        reason: "Pi RPC stdout stream closed; restart required".to_string(),
                    });
                }
                Ok(events)
            }

            Action::DeferContinuousWorkItem {
                work_item_id,
                reason,
            } => {
                if self
                    .state
                    .work_loop
                    .current_task
                    .as_ref()
                    .map(|task| task.work_item_id.as_str())
                    != Some(work_item_id.as_str())
                {
                    return Err(anyhow::anyhow!(
                        "cannot defer a WorkItem that is not the active selected task"
                    ));
                }
                Ok(vec![FocusaEvent::ContinuousWorkItemDeferred {
                    work_item_id,
                    reason,
                }])
            }

            Action::SelectNextContinuousSubtask {
                parent_work_item_id,
            } => {
                if let Some(boundary_reason) = Self::secondary_loop_boundary_reason(
                    &self.state.work_loop.decision_context,
                    &self.state.work_loop.pause_flags,
                ) {
                    self.trace_continuation_boundary(
                        "select_next_continuous_subtask",
                        Some(parent_work_item_id.as_str()),
                        boundary_reason,
                    );
                    if boundary_reason != "operator steering detected" {
                        let parent_id = parent_work_item_id.trim();
                        if !parent_id.is_empty() {}
                    }
                    return Ok(Self::continuation_boundary_events(
                        boundary_reason,
                        Some(parent_work_item_id),
                        "checkpoint: paused select-next for operator-priority boundary",
                        "checkpoint: blocked select-next on continuation boundary",
                    ));
                }

                let packet = tokio::time::timeout(
                    std::time::Duration::from_millis(WORK_ITEM_PROVIDER_SELECTION_TIMEOUT_MS),
                    self.next_ready_packet_for_parent(&parent_work_item_id),
                )
                .await
                .map_err(|_| {
                    anyhow::anyhow!(
                        "work-item provider selection exceeded {}ms; defer selection and keep the daemon command loop responsive",
                        WORK_ITEM_PROVIDER_SELECTION_TIMEOUT_MS
                    )
                })??
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "no safe open or in_progress dependents under {}",
                            parent_work_item_id
                        )
                    })?;
                Ok(vec![
                    FocusaEvent::ContinuousWorkItemSelected {
                        task_run_id: Some(Uuid::now_v7()),
                        packet: packet.clone(),
                    },
                    FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                        checkpoint_id: Uuid::now_v7(),
                        summary: format!(
                            "checkpoint: switched to work item {}",
                            packet.work_item_id
                        ),
                    },
                ])
            }

            Action::PauseContinuousWork { reason } => Ok(vec![
                FocusaEvent::ContinuousTurnPaused {
                    reason: reason.clone(),
                },
                FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                    checkpoint_id: Uuid::now_v7(),
                    summary: format!("checkpoint: paused continuous work ({reason})"),
                },
            ]),

            Action::ResumeContinuousWork {
                reason,
                renew_budget,
                policy,
            } => {
                if self.state.work_loop.budget_exhaustion.is_some() && !renew_budget {
                    return Err(anyhow::anyhow!(
                        "budget is exhausted; resume requires explicit renew_budget=true"
                    ));
                }
                Ok(vec![FocusaEvent::ContinuousLoopResumed {
                    reason,
                    budget_renewed: renew_budget,
                    policy,
                }])
            }

            Action::StopContinuousWork { reason } => Ok(vec![
                FocusaEvent::ContinuousTurnPaused {
                    reason: reason.clone(),
                },
                FocusaEvent::ContinuousWorkModeDisabled { reason },
            ]),

            Action::UpdateActiveTurnRuntime {
                turn_id,
                raw_user_input,
                assembled_prompt,
                append_prompt,
            } => {
                if let Some(turn) = self.state.active_turn.as_mut()
                    && turn.turn_id == turn_id
                {
                    if raw_user_input.is_some() {
                        turn.raw_user_input = raw_user_input;
                    }
                    if assembled_prompt.is_some() {
                        turn.assembled_prompt = assembled_prompt;
                    }
                    if let Some(chunk) = append_prompt {
                        let existing = turn.assembled_prompt.take().unwrap_or_default();
                        turn.assembled_prompt = Some(format!("{}{}", existing, chunk));
                    }
                    self.sync_shared_state().await;
                }
                Ok(vec![])
            }

            Action::RequestNextContinuousTurn {
                task_run_id,
                work_item_id,
                reason,
            } => {
                if let Some(boundary_reason) = Self::secondary_loop_boundary_reason(
                    &self.state.work_loop.decision_context,
                    &self.state.work_loop.pause_flags,
                ) {
                    self.trace_continuation_boundary(
                        "request_next_continuous_turn",
                        work_item_id.as_deref(),
                        boundary_reason,
                    );
                    if boundary_reason != "operator steering detected"
                        && let Some(id) = work_item_id
                            .as_deref()
                            .map(str::trim)
                            .filter(|id| !id.is_empty())
                    {}
                    return Ok(Self::continuation_boundary_events(
                        boundary_reason,
                        work_item_id,
                        "checkpoint: paused for operator-priority boundary",
                        "checkpoint: blocked on continuation boundary",
                    ));
                }

                let wl = &self.state.work_loop;
                let current_task = wl.current_task.as_ref();
                let scope_change_requested = matches!(
                    wl.decision_context.scope_kind.as_deref(),
                    Some("scope_change")
                );
                let governance_scoped = current_task
                    .map(|task| {
                        task.allowed_scope
                            .iter()
                            .any(|scope| scope.to_ascii_lowercase().contains("governance"))
                    })
                    .unwrap_or(false);
                let destructive_requested = wl.pause_flags.destructive_confirmation_required
                    || current_task
                        .map(|task| {
                            task.allowed_scope.iter().any(|scope| {
                                let lower = scope.to_ascii_lowercase();
                                lower.contains("destructive")
                                    || lower.contains("destructive_action")
                            })
                        })
                        .unwrap_or(false);
                let elapsed_ms = wl.elapsed_budget_ms(chrono::Utc::now());

                let since_last_turn_ms = wl
                    .last_turn_requested_at
                    .map(|ts| (chrono::Utc::now() - ts).num_milliseconds().max(0) as u64)
                    .unwrap_or(u64::MAX);
                if wl.policy.max_retries > 0
                    && wl.consecutive_failures_for_task_class >= wl.policy.max_retries
                {
                    return Ok(vec![
                        FocusaEvent::ContinuousLoopBudgetExhausted {
                            dimension: WorkLoopBudgetDimension::Retries,
                            reason: "max_retries budget exhausted".to_string(),
                        },
                        FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                            checkpoint_id: Uuid::now_v7(),
                            summary: "checkpoint: blocked on retry budget".to_string(),
                        },
                    ]);
                }
                if wl.policy.max_consecutive_failures > 0
                    && wl.consecutive_failures_for_task_class >= wl.policy.max_consecutive_failures
                {
                    return Ok(vec![
                        FocusaEvent::ContinuousLoopBudgetExhausted {
                            dimension: WorkLoopBudgetDimension::ConsecutiveFailures,
                            reason: "max_consecutive_failures budget exhausted".to_string(),
                        },
                        FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                            checkpoint_id: Uuid::now_v7(),
                            summary: "checkpoint: blocked on consecutive-failure budget"
                                .to_string(),
                        },
                    ]);
                }
                if since_last_turn_ms < wl.policy.cooldown_ms {
                    return Ok(vec![
                        FocusaEvent::ContinuousTurnPaused {
                            reason: format!(
                                "cooldown active: wait {} ms before next turn",
                                wl.policy.cooldown_ms.saturating_sub(since_last_turn_ms)
                            ),
                        },
                        FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                            checkpoint_id: Uuid::now_v7(),
                            summary: "checkpoint: paused for cooldown".to_string(),
                        },
                    ]);
                }
                if wl.policy.require_explainable_continue_reason && reason.trim().is_empty() {
                    return Ok(vec![
                        FocusaEvent::ContinuousTurnBlocked {
                            blocker_class: BlockerClass::Governance,
                            reason:
                                "continuation reason is required before requesting the next turn"
                                    .to_string(),
                            work_item_id,
                        },
                        FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                            checkpoint_id: Uuid::now_v7(),
                            summary: "checkpoint: blocked on missing continuation reason"
                                .to_string(),
                        },
                    ]);
                }
                if wl.policy.require_operator_for_scope_change && scope_change_requested {
                    return Ok(vec![
                        FocusaEvent::ContinuousTurnBlocked {
                            blocker_class: BlockerClass::Governance,
                            reason: "scope change requires operator approval before next turn"
                                .to_string(),
                            work_item_id,
                        },
                        FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                            checkpoint_id: Uuid::now_v7(),
                            summary: "checkpoint: blocked on scope change approval".to_string(),
                        },
                    ]);
                }
                if wl.policy.require_operator_for_governance && governance_scoped {
                    return Ok(vec![
                        FocusaEvent::ContinuousTurnBlocked {
                            blocker_class: BlockerClass::Governance,
                            reason: "governance-scoped continuation requires operator approval"
                                .to_string(),
                            work_item_id,
                        },
                        FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                            checkpoint_id: Uuid::now_v7(),
                            summary: "checkpoint: blocked on governance approval".to_string(),
                        },
                    ]);
                }
                if !wl.policy.allow_destructive_actions && destructive_requested {
                    return Ok(vec![
                        FocusaEvent::ContinuousTurnBlocked {
                            blocker_class: BlockerClass::Governance,
                            reason: "destructive or high-risk continuation is disabled by policy"
                                .to_string(),
                            work_item_id,
                        },
                        FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                            checkpoint_id: Uuid::now_v7(),
                            summary: "checkpoint: blocked on destructive-action policy".to_string(),
                        },
                    ]);
                }
                if wl
                    .policy
                    .max_turns
                    .map(|max| wl.turn_count >= max)
                    .unwrap_or(false)
                {
                    return Ok(vec![
                        FocusaEvent::ContinuousLoopBudgetExhausted {
                            dimension: WorkLoopBudgetDimension::Turns,
                            reason: "max_turns budget exhausted".to_string(),
                        },
                        FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                            checkpoint_id: Uuid::now_v7(),
                            summary: "checkpoint: blocked on max_turns budget".to_string(),
                        },
                    ]);
                }
                if wl
                    .policy
                    .max_wall_clock_ms
                    .map(|max| elapsed_ms >= max)
                    .unwrap_or(false)
                {
                    return Ok(vec![
                        FocusaEvent::ContinuousLoopBudgetExhausted {
                            dimension: WorkLoopBudgetDimension::WallClock,
                            reason: "max_wall_clock_ms budget exhausted".to_string(),
                        },
                        FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                            checkpoint_id: Uuid::now_v7(),
                            summary: "checkpoint: blocked on wall-clock budget".to_string(),
                        },
                    ]);
                }
                if !wl.has_bound_transport() {
                    return Ok(vec![
                        FocusaEvent::ContinuousLoopTransportDegraded {
                            reason: "No attached agent transport; attach a scoped harness session before executing work".to_string(),
                        },
                        FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                            checkpoint_id: Uuid::now_v7(),
                            summary: "checkpoint: waiting for an attached agent transport".to_string(),
                        },
                    ]);
                }
                if wl.current_task.is_none() {
                    return Ok(vec![
                        FocusaEvent::ContinuousTurnBlocked {
                            blocker_class: BlockerClass::SpecGap,
                            reason:
                                "no current task bound; select-next required before requesting turn"
                                    .to_string(),
                            work_item_id,
                        },
                        FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                            checkpoint_id: Uuid::now_v7(),
                            summary: "checkpoint: rejected turn request with no bound current task"
                                .to_string(),
                        },
                    ]);
                }

                Ok(vec![
                    FocusaEvent::ContinuousTurnRequested {
                        task_run_id,
                        work_item_id: work_item_id.clone(),
                        reason,
                    },
                    FocusaEvent::ContinuousTurnStarted {
                        task_run_id,
                        work_item_id,
                    },
                ])
            }

            Action::ObserveContinuousTurnOutcome {
                task_run_id,
                work_item_id,
                summary,
                continue_reason,
                verification_satisfied,
                spec_conformant,
                outcome_status,
                evidence_citations,
            } => {
                self.state.work_loop.pending_proposals_requiring_resolution =
                    crate::pre::pending_count(&self.state.pre);
                self.state.work_loop.current_autonomy_level = Some(self.state.autonomy.level);
                let quality_trace_id = self.record_secondary_loop_quality_trace(
                    work_item_id.as_deref(),
                    &summary,
                    continue_reason.as_deref(),
                    verification_satisfied,
                    spec_conformant,
                );
                let ledger_entry = self.secondary_loop_ledger_entry_for_outcome(
                    task_run_id,
                    work_item_id.as_deref(),
                    &summary,
                    continue_reason.as_deref(),
                    verification_satisfied,
                    spec_conformant,
                    &quality_trace_id,
                );
                self.append_secondary_loop_ledger_entry(ledger_entry);
                let promotion_status =
                    Self::secondary_loop_promotion_status(verification_satisfied, spec_conformant)
                        .to_string();
                self.persist_observability_event(
                    FocusaEvent::ContinuousSecondaryLoopOutcomeRecorded {
                        task_run_id,
                        work_item_id: work_item_id.clone(),
                        promotion_status,
                        verification_satisfied,
                        spec_conformant,
                        trace_id: quality_trace_id.clone(),
                    },
                )
                .await?;
                let replay_closure_evidence = self
                    .secondary_loop_closure_replay_evidence(task_run_id, work_item_id.as_deref());
                if let Some(current_task) = self.state.work_loop.current_task.as_ref() {
                    let title = current_task.title.to_ascii_lowercase();
                    let risk_class = if current_task
                        .allowed_scope
                        .iter()
                        .any(|scope| scope.to_ascii_lowercase().contains("governance"))
                        || [
                            "delete",
                            "drop",
                            "remove",
                            "rename",
                            "migrate",
                            "rewrite",
                            "destructive",
                            "governance",
                        ]
                        .iter()
                        .any(|needle| title.contains(needle))
                    {
                        "high"
                    } else if matches!(
                        current_task.task_class,
                        TaskClass::Architecture | TaskClass::Integration
                    ) {
                        "medium"
                    } else {
                        "low"
                    };
                    self.state.work_loop.next_work_risk_class = Some(risk_class.to_string());
                    let empty_reason = continue_reason
                        .as_deref()
                        .map(str::trim)
                        .unwrap_or("")
                        .is_empty();
                    let repeated_summary = self.state.work_loop.last_observed_summary.as_deref()
                        == Some(summary.as_str());
                    let predicted_low_productivity = outcome_status
                        == WorkLoopOutcomeStatus::Blocked
                        || empty_reason
                        || summary.trim().is_empty()
                        || repeated_summary;
                    let low_productivity_streak = if predicted_low_productivity {
                        self.state.work_loop.consecutive_low_productivity_turns + 1
                    } else {
                        0
                    };
                    let same_work_item_retry_count = if predicted_low_productivity
                        && work_item_id.is_some()
                        && self.state.work_loop.last_observed_work_item_id == work_item_id
                    {
                        self.state.work_loop.consecutive_same_work_item_retries + 1
                    } else if predicted_low_productivity && work_item_id.is_some() {
                        1
                    } else {
                        0
                    };
                    self.state.work_loop.consecutive_low_productivity_turns =
                        low_productivity_streak;
                    self.state.work_loop.consecutive_same_work_item_retries =
                        if predicted_low_productivity {
                            same_work_item_retry_count
                        } else {
                            0
                        };
                    self.state.work_loop.last_observed_work_item_id = work_item_id.clone();
                    if predicted_low_productivity
                        && low_productivity_streak
                            > self
                                .state
                                .work_loop
                                .policy
                                .max_consecutive_low_productivity_turns
                    {
                        return Ok(vec![
                            FocusaEvent::ContinuousTurnObserved {
                                task_run_id,
                                summary,
                            },
                            FocusaEvent::ContinuousTurnBlocked {
                                blocker_class: BlockerClass::ModelQuality,
                                reason: "low-productivity turn budget exhausted".to_string(),
                                work_item_id,
                            },
                            FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                                checkpoint_id: Uuid::now_v7(),
                                summary: "checkpoint: blocked on low-productivity loop".to_string(),
                            },
                        ]);
                    }
                    if !verification_satisfied
                        && same_work_item_retry_count
                            > self.state.work_loop.policy.max_same_subproblem_retries
                    {
                        return Ok(vec![
                            FocusaEvent::ContinuousTurnObserved {
                                task_run_id,
                                summary,
                            },
                            FocusaEvent::ContinuousTurnBlocked {
                                blocker_class: BlockerClass::ModelQuality,
                                reason: "same-subproblem retry budget exhausted".to_string(),
                                work_item_id,
                            },
                            FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                                checkpoint_id: Uuid::now_v7(),
                                summary: "checkpoint: blocked on repeated same-subproblem retries"
                                    .to_string(),
                            },
                        ]);
                    }
                    if self.state.work_loop.pending_proposals_requiring_resolution > 0
                        && self.state.work_loop.pause_flags.governance_decision_pending
                    {
                        return Ok(vec![
                            FocusaEvent::ContinuousTurnObserved {
                                task_run_id,
                                summary,
                            },
                            FocusaEvent::ContinuousTurnBlocked {
                                blocker_class: BlockerClass::Governance,
                                reason: "pending proposals require resolution before continuation"
                                    .to_string(),
                                work_item_id,
                            },
                            FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                                checkpoint_id: Uuid::now_v7(),
                                summary: "checkpoint: blocked pending proposal resolution"
                                    .to_string(),
                            },
                        ]);
                    }
                    if self
                        .state
                        .work_loop
                        .decision_context
                        .operator_steering_detected
                        && self.state.work_loop.policy.auto_pause_on_operator_message
                    {
                        return Ok(vec![
                            FocusaEvent::ContinuousTurnObserved {
                                task_run_id,
                                summary,
                            },
                            FocusaEvent::ContinuousTurnPaused {
                                reason: "operator steering detected".to_string(),
                            },
                            FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                                checkpoint_id: Uuid::now_v7(),
                                summary: "checkpoint: paused for operator steering".to_string(),
                            },
                        ]);
                    }
                    if !current_task.has_authoritative_grounding()
                        || !current_task.has_acceptance_criteria()
                    {
                        return Ok(vec![
                            FocusaEvent::ContinuousTurnObserved {
                                task_run_id,
                                summary,
                            },
                            FocusaEvent::ContinuousTurnBlocked {
                                blocker_class: BlockerClass::SpecGap,
                                reason: "selected work item is missing authoritative spec grounding or acceptance criteria".to_string(),
                                work_item_id,
                            },
                            FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                                checkpoint_id: Uuid::now_v7(),
                                summary: "checkpoint: blocked on stale or underspecified work item".to_string(),
                            },
                        ]);
                    }
                    if let Some(delegation) = self.state.work_loop.delegated_authorship.as_ref() {
                        let delegated_marker = format!("delegated-scope:{}", delegation.scope);
                        if !current_task
                            .allowed_scope
                            .iter()
                            .any(|scope| scope == &delegated_marker)
                        {
                            return Ok(vec![
                                FocusaEvent::ContinuousTurnObserved {
                                    task_run_id,
                                    summary,
                                },
                                FocusaEvent::ContinuousTurnBlocked {
                                    blocker_class: BlockerClass::SpecGap,
                                    reason: "authoritative spec amendment made the selected work item stale; replan required".to_string(),
                                    work_item_id,
                                },
                                FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                                    checkpoint_id: Uuid::now_v7(),
                                    summary: "checkpoint: stale bead/spec mismatch detected".to_string(),
                                },
                            ]);
                        }
                    }
                    if outcome_status == WorkLoopOutcomeStatus::Completed
                        && Self::task_requires_migration_conformance_checks(current_task)
                        && !Self::migration_conformance_execution_evidenced(
                            &summary,
                            continue_reason.as_deref(),
                        )
                    {
                        if let Some(id) = work_item_id.as_deref() {}
                        return Ok(vec![
                            FocusaEvent::ContinuousTurnObserved {
                                task_run_id,
                                summary,
                            },
                            FocusaEvent::ContinuousTurnBlocked {
                                blocker_class: BlockerClass::Verification,
                                reason: "migration/conformance execution checks not yet evidenced"
                                    .to_string(),
                                work_item_id,
                            },
                            FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                                checkpoint_id: Uuid::now_v7(),
                                summary:
                                    "checkpoint: blocked pending migration/conformance evidence"
                                        .to_string(),
                            },
                        ]);
                    }

                    if outcome_status == WorkLoopOutcomeStatus::Completed
                        && !Self::linked_spec_implementation_evidenced(
                            current_task,
                            &summary,
                            continue_reason.as_deref(),
                        )
                    {
                        if let Some(id) = work_item_id.as_deref() {}
                        return Ok(vec![
                            FocusaEvent::ContinuousTurnObserved {
                                task_run_id,
                                summary,
                            },
                            FocusaEvent::ContinuousTurnBlocked {
                                blocker_class: BlockerClass::Verification,
                                reason: "linked spec implementation evidence not yet satisfied"
                                    .to_string(),
                                work_item_id,
                            },
                            FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                                checkpoint_id: Uuid::now_v7(),
                                summary:
                                    "checkpoint: blocked pending linked-spec implementation evidence"
                                        .to_string(),
                            },
                        ]);
                    }
                }
                if outcome_status == WorkLoopOutcomeStatus::Completed
                    && self
                        .state
                        .work_loop
                        .policy
                        .require_verification_before_persist
                    && !verification_satisfied
                {
                    if let Some(id) = work_item_id.as_deref() {}
                    return Ok(vec![
                        FocusaEvent::ContinuousTurnObserved {
                            task_run_id,
                            summary,
                        },
                        FocusaEvent::ContinuousTurnBlocked {
                            blocker_class: BlockerClass::Verification,
                            reason: "required verification not yet satisfied".to_string(),
                            work_item_id,
                        },
                        FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                            checkpoint_id: Uuid::now_v7(),
                            summary: "checkpoint: blocked pending verification".to_string(),
                        },
                    ]);
                }

                if outcome_status == WorkLoopOutcomeStatus::Completed && !spec_conformant {
                    if let Some(id) = work_item_id.as_deref() {}
                    return Ok(vec![
                        FocusaEvent::ContinuousTurnObserved {
                            task_run_id,
                            summary,
                        },
                        FocusaEvent::ContinuousTurnBlocked {
                            blocker_class: BlockerClass::SpecGap,
                            reason: "implementation remains non-conformant with linked spec"
                                .to_string(),
                            work_item_id,
                        },
                        FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                            checkpoint_id: Uuid::now_v7(),
                            summary: "checkpoint: blocked on spec conformance".to_string(),
                        },
                    ]);
                }

                if outcome_status == WorkLoopOutcomeStatus::Completed
                    && let Some(selected_task) = self.state.work_loop.current_task.clone()
                {
                    match Self::run_secondary_adversarial_closure_audit(
                        &selected_task,
                        &summary,
                        continue_reason.as_deref(),
                    )
                    .await
                    {
                        SecondaryClosureAuditVerdict::Approved => {}
                        SecondaryClosureAuditVerdict::Rejected { reason } => {
                            self.record_secondary_closure_trace(
                                &selected_task,
                                "rejected",
                                Some(&reason),
                                &summary,
                                None,
                                replay_closure_evidence.as_ref(),
                            );
                            if let Some(id) = work_item_id.as_deref() {}
                            return Ok(vec![
                                FocusaEvent::ContinuousTurnObserved {
                                    task_run_id,
                                    summary,
                                },
                                FocusaEvent::ContinuousTurnBlocked {
                                    blocker_class: BlockerClass::Verification,
                                    reason,
                                    work_item_id,
                                },
                                FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                                    checkpoint_id: Uuid::now_v7(),
                                    summary: "checkpoint: blocked by secondary adversarial closure verifier"
                                        .to_string(),
                                },
                            ]);
                        }
                    }
                }

                let current_task = self.state.work_loop.current_task.clone();
                let summary_for_trace = summary.clone();
                let closure_certificate = current_task.as_ref().map(|task| {
                    Self::build_bd_closure_certificate(
                        task,
                        &summary_for_trace,
                        continue_reason.as_deref(),
                        verification_satisfied,
                        spec_conformant,
                        replay_closure_evidence.as_ref(),
                    )
                });
                let mut closure_block = None;
                let mut closure_claim = None;
                if outcome_status == WorkLoopOutcomeStatus::Completed {
                    if !verification_satisfied || !spec_conformant {
                        closure_block = Some(ClosureBlock::new(
                            "validation_rejected",
                            "completion_receipt_unverified",
                            "completion was claimed without verified, spec-conformant evidence",
                            "emit a typed completion receipt with stable evidence citations",
                            LifecycleStage::Validate,
                        ));
                    } else if let Some(task) = current_task.as_ref() {
                        if work_item_id.as_deref() != Some(task.work_item_id.as_str()) {
                            closure_block = Some(ClosureBlock::new(
                                "scope_mismatch",
                                "completion_work_item_mismatch",
                                "completion receipt does not match the selected WorkItem",
                                "retry with the selected WorkItem id",
                                LifecycleStage::Prepare,
                            ));
                        } else {
                            match self
                                .complete_work_item_via_lifecycle(
                                    task,
                                    &summary_for_trace,
                                    evidence_citations.clone(),
                                )
                                .await
                            {
                                Ok(claim) => closure_claim = Some(claim),
                                Err(block) => closure_block = Some(block),
                            }
                        }
                    } else {
                        closure_block = Some(ClosureBlock::new(
                            "authority_scope_invalid",
                            "selected_work_item_required",
                            "completion receipt arrived without a selected WorkItem",
                            "select a scoped WorkItem before reporting completion",
                            LifecycleStage::Prepare,
                        ));
                    }
                }

                let mut events = vec![FocusaEvent::ContinuousTurnObserved {
                    task_run_id,
                    summary,
                }];
                if let Some(block) = closure_block.as_ref() {
                    events.push(FocusaEvent::ContinuousTurnBlocked {
                        blocker_class: BlockerClass::Verification,
                        reason: format!("{}:{}: {}", block.failure_class, block.code, block.why),
                        work_item_id: work_item_id.clone(),
                    });
                } else {
                    events.push(FocusaEvent::ContinuousTurnCompleted {
                        task_run_id,
                        work_item_id: work_item_id.clone(),
                        continue_reason: continue_reason.clone(),
                        verification_satisfied,
                        spec_conformant,
                        outcome_status,
                        evidence_citations: evidence_citations.clone(),
                    });
                }
                if closure_block.is_none() && verification_satisfied {
                    events.push(FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                        checkpoint_id: Uuid::now_v7(),
                        summary: closure_claim
                            .as_ref()
                            .map(|claim| {
                                format!("checkpoint: closure reconciled {}", claim.claim_id)
                            })
                            .unwrap_or_else(|| "checkpoint: verification satisfied".to_string()),
                    });
                }
                if outcome_status == WorkLoopOutcomeStatus::Completed
                    && let Some(task) = current_task.as_ref()
                {
                    let certificate_id = closure_certificate.as_ref().map(|(id, _)| id.as_str());
                    let (verdict, reason) = closure_block
                        .as_ref()
                        .map(|block| ("rejected", Some(block.why.as_str())))
                        .unwrap_or(("approved", None));
                    self.record_secondary_closure_trace(
                        task,
                        verdict,
                        reason,
                        &summary_for_trace,
                        certificate_id,
                        replay_closure_evidence.as_ref(),
                    );
                }
                if closure_claim.is_some()
                    && let Some(parent_work_item_id) =
                        self.state.work_loop.execution_work_item_id.as_deref()
                {
                    if let Some(boundary_reason) = Self::secondary_loop_boundary_reason(
                        &self.state.work_loop.decision_context,
                        &self.state.work_loop.pause_flags,
                    ) {
                        self.trace_continuation_boundary(
                            "observe_outcome_auto_advance",
                            work_item_id.as_deref(),
                            boundary_reason,
                        );
                        events.extend(Self::continuation_boundary_events(
                            boundary_reason,
                            work_item_id.clone(),
                            "checkpoint: paused auto-advance for operator-priority boundary",
                            "checkpoint: blocked auto-advance on continuation boundary",
                        ));
                        return Ok(events);
                    }

                    if let Some(next_packet) = self
                        .next_ready_packet_for_parent(parent_work_item_id)
                        .await?
                        .filter(|packet| {
                            Some(packet.work_item_id.as_str()) != work_item_id.as_deref()
                        })
                    {
                        events.push(FocusaEvent::ContinuousWorkItemSelected {
                            task_run_id: Some(Uuid::now_v7()),
                            packet: next_packet.clone(),
                        });
                        events.push(FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                            checkpoint_id: Uuid::now_v7(),
                            summary: format!(
                                "checkpoint: auto-advanced to {}",
                                next_packet.work_item_id
                            ),
                        });
                    }
                    if let Some(tranche_id) = current_task
                        .as_ref()
                        .and_then(|task| task.tranche_id.as_deref())
                        && !self
                            .tranche_has_remaining_ready_work(tranche_id, work_item_id.as_deref())
                            .await?
                    {
                        events.push(FocusaEvent::ContinuousTrancheCompleted {
                            tranche_id: Some(tranche_id.to_string()),
                            reason: "verified completion exhausted ready work in tranche"
                                .to_string(),
                        });
                    }
                }
                Ok(events)
            }

            Action::CheckpointContinuousLoop {
                checkpoint_id,
                summary,
            } => Ok(vec![FocusaEvent::ContinuousLoopRecoveryCheckpointed {
                checkpoint_id,
                summary,
            }]),

            Action::MarkContinuousLoopTransportDegraded { reason } => {
                Ok(vec![FocusaEvent::ContinuousLoopTransportDegraded {
                    reason,
                }])
            }

            Action::EmitEvent { event } => {
                // Direct event emission from API routes.
                Ok(vec![event])
            }

            // ─── Focus Stack ─────────────────────────────────────────────
            Action::PushFrame {
                title,
                goal,
                beads_issue_id,
                project_root,
                continuity_id,
                constraints,
                mut tags,
            } => {
                let Some(ref root) = project_root else {
                    anyhow::bail!(
                        "canonical FocusFramePushed requires project_root for Beads validation"
                    );
                };
                if !beads_issue_exists(root, &beads_issue_id) {
                    anyhow::bail!(
                        "canonical FocusFramePushed rejected: Beads issue {} not found under {}",
                        beads_issue_id,
                        root
                    );
                }

                // Flow Mesh bridge (§9.6): check if a matching task exists.
                // Shell out to mesh CLI (best-effort, 3s timeout).
                if let Ok(output) = tokio::time::timeout(
                    std::time::Duration::from_secs(3),
                    tokio::process::Command::new("mesh")
                        .args(["task", "list", "--format", "json"])
                        .output(),
                )
                .await
                    && let Ok(output) = output
                    && let Ok(tasks_str) = std::str::from_utf8(&output.stdout)
                    && tasks_str.contains(&beads_issue_id)
                {
                    tags.push("flow-mesh:linked".to_string());
                    tracing::info!(beads_id = %beads_issue_id, "Focus frame linked to Flow Mesh task");
                }

                Ok(vec![FocusaEvent::FocusFramePushed {
                    frame_id: Uuid::now_v7(),
                    beads_issue_id,
                    title,
                    goal,
                    project_root,
                    continuity_id,
                    constraints,
                    tags,
                }])
            }

            Action::PopFrame { completion_reason } => {
                let frame_id = self
                    .state
                    .focus_stack
                    .active_id
                    .ok_or_else(|| anyhow::anyhow!("PopFrame but no active frame"))?;

                let active = self
                    .state
                    .focus_stack
                    .frames
                    .iter()
                    .find(|f| f.id == frame_id)
                    .ok_or_else(|| anyhow::anyhow!("PopFrame active frame {} missing", frame_id))?;
                let parent_id = active.parent_id.ok_or_else(|| {
                    anyhow::anyhow!("PopFrame cannot complete root frame {}", frame_id)
                })?;
                let parent = self
                    .state
                    .focus_stack
                    .frames
                    .iter()
                    .find(|f| f.id == parent_id)
                    .ok_or_else(|| {
                        anyhow::anyhow!("PopFrame parent frame {} missing", parent_id)
                    })?;
                if parent.status != crate::types::FrameStatus::Paused {
                    anyhow::bail!(
                        "PopFrame parent frame {} must be Paused, found {:?}",
                        parent_id,
                        parent.status
                    );
                }

                // Clean up intuition engine state for this frame.
                self.intuition.clear_frame(frame_id);
                Ok(vec![FocusaEvent::FocusFrameCompleted {
                    frame_id,
                    completion_reason,
                }])
            }

            Action::SetActiveFrame { frame_id } => {
                let active_id = self
                    .state
                    .focus_stack
                    .active_id
                    .ok_or_else(|| anyhow::anyhow!("SetActiveFrame but no active frame"))?;
                if active_id == frame_id {
                    return Ok(vec![]);
                }
                if !self.state.focus_stack.stack_path_cache.contains(&frame_id) {
                    anyhow::bail!(
                        "SetActiveFrame target {} is not in current stack path",
                        frame_id
                    );
                }
                let target = self
                    .state
                    .focus_stack
                    .frames
                    .iter()
                    .find(|f| f.id == frame_id)
                    .ok_or_else(|| {
                        anyhow::anyhow!("SetActiveFrame target {} not found", frame_id)
                    })?;
                if target.status != crate::types::FrameStatus::Paused {
                    anyhow::bail!(
                        "SetActiveFrame target {} must be Paused, found {:?}",
                        frame_id,
                        target.status
                    );
                }
                Ok(vec![FocusaEvent::FocusFrameResumed { frame_id }])
            }

            // ─── Gate ────────────────────────────────────────────────────
            Action::IngestSignal { signal } => Ok(vec![intuition_signal_event(signal)]),

            Action::SurfaceCandidate {
                candidate_id,
                boost,
            } => {
                // Find and boost candidate pressure.
                let candidate = self
                    .state
                    .focus_gate
                    .candidates
                    .iter_mut()
                    .find(|c| c.id == candidate_id)
                    .ok_or_else(|| anyhow::anyhow!("Candidate {} not found", candidate_id))?;
                candidate.pressure += boost;
                let event = FocusaEvent::CandidateSurfaced {
                    candidate_id,
                    kind: candidate.kind,
                    description: candidate.label.clone(),
                    pressure: candidate.pressure,
                    related_frame_id: candidate.related_frame_id,
                };
                Ok(vec![event])
            }

            Action::PinCandidate { candidate_id } => {
                Ok(vec![FocusaEvent::CandidatePinned { candidate_id }])
            }

            Action::SuppressCandidate {
                candidate_id,
                scope,
            } => {
                let suppressed_until = parse_suppression_scope(&scope);
                Ok(vec![FocusaEvent::CandidateSuppressed {
                    candidate_id,
                    scope,
                    suppressed_until,
                }])
            }

            // ─── ASCC / Focus State ──────────────────────────────────────
            Action::UpdateCheckpointDelta {
                frame_id,
                turn_id: _,
                delta,
            } => Ok(vec![FocusaEvent::FocusStateUpdated { frame_id, delta }]),

            // ─── ECS ─────────────────────────────────────────────────────
            Action::StoreArtifact {
                kind,
                label,
                content,
                handle_id,
                project_root,
                continuity_id,
            } => {
                let session = self.state.session.as_ref();
                let session_id = session.map(|s| s.session_id);
                let project_root =
                    project_root.or_else(|| session.and_then(|s| s.project_root.clone()));
                let continuity_id =
                    continuity_id.or_else(|| session.and_then(|s| s.continuity_id.clone()));
                let mut handle = self.ecs.store(
                    kind,
                    label,
                    &content,
                    session_id,
                    handle_id,
                    project_root,
                    continuity_id,
                )?;
                handle.trajectory = self.state.trajectory_ladder_context_for_scope(
                    handle.project_root.as_deref(),
                    handle.continuity_id.as_deref(),
                );
                self.ecs.persist_metadata(&handle)?;
                Ok(vec![FocusaEvent::ArtifactRegistered {
                    handle: handle.clone(),
                    storage_uri: format!("ecs://{}", handle.sha256),
                }])
            }

            Action::ResolveHandle { handle_id: _ } => {
                // Resolve is a read operation — no state mutation needed.
                Ok(vec![])
            }

            Action::CacheBust { category } => {
                self.cache.bust(category);
                Ok(vec![])
            }

            // ─── Memory ──────────────────────────────────────────────────
            // Semantic upserts now flow through reducer-backed events.
            Action::UpsertSemantic { key, value, source } => {
                Ok(vec![FocusaEvent::SemanticMemoryUpserted {
                    key,
                    value,
                    source: match source {
                        crate::types::MemorySource::User => "user".to_string(),
                        crate::types::MemorySource::Worker => "worker".to_string(),
                        crate::types::MemorySource::Manual => "manual".to_string(),
                        crate::types::MemorySource::Operator => "operator".to_string(),
                        crate::types::MemorySource::Constitution => "constitution".to_string(),
                        crate::types::MemorySource::FocusState => "focus_state".to_string(),
                        crate::types::MemorySource::ContextCore => "context_core".to_string(),
                        crate::types::MemorySource::Mem0 => "mem0".to_string(),
                    },
                }])
            }

            Action::ResolveSemanticContradictions { reason } => {
                Ok(vec![FocusaEvent::SemanticMemoryContradictionsResolved {
                    reason,
                }])
            }

            Action::ReinforceRule { rule_id } => {
                if let Some(event) =
                    crate::memory::procedural::reinforce(&mut self.state.memory, &rule_id)
                {
                    self.persist_reducer_batch(Vec::new(), true).await?;
                    self.sync_shared_state().await;
                    Ok(vec![event])
                } else {
                    Ok(vec![])
                }
            }

            Action::DecayTick => {
                let decay_event = crate::memory::procedural::decay_tick(
                    &mut self.state.memory,
                    self.config.gate_decay_factor,
                );
                // Enforce semantic memory TTLs (§10.4)
                crate::memory::semantic::enforce_ttls(&mut self.state.memory);
                // Resolve contradictions and forget superseded entries (§7, §10.7)
                crate::memory::semantic::resolve_contradictions(&mut self.state.memory);
                crate::gate::focus_gate::decay_candidates(
                    &mut self.state.focus_gate,
                    self.config.gate_decay_factor,
                );
                // process_action persists this mutation together with decay_event;
                // writing here as well serialized the full snapshot twice per tick.
                self.expire_stale_turn().await;
                Ok(vec![decay_event])
            }

            // ─── Workers ─────────────────────────────────────────────────
            Action::WorkerEnqueue { job } => {
                let enqueued = self.worker_tx.try_send(job.clone()).await;
                if enqueued {
                    Ok(vec![FocusaEvent::WorkerJobEnqueued {
                        job_id: job.id,
                        kind: job.kind,
                        correlation_id: job.correlation_id.clone(),
                    }])
                } else {
                    Ok(vec![FocusaEvent::WorkerJobFailed {
                        job_id: job.id,
                        kind: job.kind,
                        duration_ms: 0,
                        error: "worker queue full".to_string(),
                    }])
                }
            }

            Action::WorkerComplete { job_id: _ } => {
                // Completion is handled by the worker runner; no reducer mutation.
                Ok(vec![])
            }
        }
    }

    async fn expire_stale_turn(&mut self) {
        if let Some(turn) = &self.state.active_turn {
            let age = Utc::now() - turn.started_at;
            if age.num_seconds() > ACTIVE_TURN_TTL_SECS {
                tracing::warn!(turn_id = %turn.turn_id, age_secs = age.num_seconds(), "Expiring stale active_turn");
                self.state.active_turn = None;
                if let Err(error) = self.persist_reducer_batch(Vec::new(), false).await {
                    tracing::error!(%error, "persistence actor rejected stale-turn expiry");
                }
            }
        }
    }

    /// Check Guardian health and emit signals for degraded services.
    ///
    /// Runs every 5 minutes. Shells out to `guardian status --json`.
    /// Per UNIFIED_ORGANISM_SPEC §9.11 JARVIS Domain 5.
    /// Spec 176 §L4 — hash-memoized sweep of the beads projection against
    /// the claim ledger. Auto-reopens provider closes that have no
    /// reconciled closure claim and appends audit incidents. Memoization
    /// makes a clean tree O(hash-compare) per interval.
    async fn run_provider_closure_sweep(&mut self) {
        let (provider, root) = match self.work_item_provider_and_root() {
            Ok(pair) => pair,
            Err(_) => return, // no execution scope bound yet; nothing to sweep
        };
        if provider != WorkItemProvider::Bd {
            return;
        }
        let issues_jsonl = root.join(".beads/issues.jsonl");
        if !issues_jsonl.exists() {
            return;
        }
        let storage = ClaimStorage::open_default();
        let audit = ClosureAuditLog::open_default();
        let result = tokio::task::spawn_blocking(move || {
            let mut sweeper = ProviderSweeper::new("focusa-daemon-sweeper");
            sweeper.sweep_beads_jsonl(&issues_jsonl, &storage, Some(&audit))
        })
        .await;
        match result {
            Ok(Ok(report)) if report.reopened_count > 0 => tracing::warn!(
                "closure sweep auto-reopened {} provider item(s): {:?}",
                report.reopened_count,
                report.incidents
            ),
            Ok(Err(error)) => {
                tracing::debug!("closure sweep skipped: {error}");
            }
            _ => {}
        }
    }

    async fn check_guardian_health(&mut self) {
        let output = match tokio::time::timeout(
            std::time::Duration::from_secs(10),
            tokio::process::Command::new("guardian")
                .args(["status", "--json"])
                .output(),
        )
        .await
        {
            Ok(Ok(output)) if output.status.success() => output,
            _ => return, // Guardian unavailable — skip
        };

        let json_str = match std::str::from_utf8(&output.stdout) {
            Ok(s) => s,
            Err(_) => return,
        };

        let status: serde_json::Value = match serde_json::from_str(json_str) {
            Ok(v) => v,
            Err(_) => return,
        };

        // Check for down services
        // Guardian JSON: {data: {services: {"name": {status: "up"/"down", name: "...", ...}}}}
        if let Some(services) = status.pointer("/data/services").and_then(|v| v.as_object()) {
            for (_key, svc) in services {
                let name = svc
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown");
                let svc_status = svc.get("status").and_then(|v| v.as_str()).unwrap_or("up");
                if svc_status != "up" {
                    let signal = crate::types::Signal {
                        id: Uuid::now_v7(),
                        ts: Utc::now(),
                        origin: crate::types::SignalOrigin::Daemon,
                        kind: crate::types::SignalKind::Warning,
                        frame_context: None,
                        summary: format!(
                            "Guardian: service {} is {}",
                            name,
                            svc_status.to_uppercase()
                        ),
                        payload_ref: None,
                        tags: vec!["guardian".into(), "service_down".into()],
                    };
                    let _ = self
                        .process_action(crate::types::Action::IngestSignal { signal })
                        .await;
                }
            }
        }

        // Check disk — Guardian JSON: {data: {disk: {used_pct: 77}}}
        if let Some(disk_pct) = status
            .pointer("/data/disk/used_pct")
            .and_then(|v| v.as_f64())
            && disk_pct > 90.0
        {
            let signal = crate::types::Signal {
                id: Uuid::now_v7(),
                ts: Utc::now(),
                origin: crate::types::SignalOrigin::Daemon,
                kind: crate::types::SignalKind::Warning,
                frame_context: None,
                summary: format!("Guardian: disk usage {}% (critical)", disk_pct as u32),
                payload_ref: None,
                tags: vec!["guardian".into(), "disk_critical".into()],
            };
            let _ = self
                .process_action(crate::types::Action::IngestSignal { signal })
                .await;
        }
    }

    async fn reconcile_external_state(&mut self) {
        let external_epoch = self.external_mutation_epoch.load(Ordering::Acquire);
        if external_epoch == self.observed_external_mutation_epoch {
            return;
        }

        let shared_state = {
            let shared = self.shared_state.read().await;
            match clone_state_on_large_stack(&shared) {
                Ok(state) => state,
                Err(error) => {
                    tracing::error!(error = %error, "failed to clone external Focusa state");
                    return;
                }
            }
        };

        tracing::trace!(
            local_version = self.state.version,
            shared_version = shared_state.version,
            previous_external_epoch = self.observed_external_mutation_epoch,
            external_epoch,
            "Adopting externally mutated shared state before daemon action"
        );
        self.state = shared_state;
        self.observed_external_mutation_epoch = external_epoch;
    }

    /// Sync internal state to the shared handle for API readers.
    async fn sync_shared_state(&self) {
        let replacement = match clone_state_on_large_stack(&self.state) {
            Ok(state) => state,
            Err(error) => {
                tracing::error!(error = %error, "failed to clone canonical Focusa state");
                return;
            }
        };
        let mut shared = self.shared_state.write().await;
        *shared = replacement;
    }

    async fn persist_observability_event(&self, event: FocusaEvent) -> anyhow::Result<()> {
        let mut entry = create_entry(event, SignalOrigin::Daemon, None);
        entry.instance_id = self.current_instance_id;
        entry.thread_id = self.current_thread_id;
        entry.session_id = self
            .state
            .session
            .as_ref()
            .map(|session| session.session_id);
        self.persist_reducer_batch(vec![entry.clone()], true)
            .await?;
        if let Ok(json) = serde_json::to_string(&entry)
            && let Some(bus) = &self.event_bus
        {
            bus.publish(json);
        }
        Ok(())
    }

    /// Handle reducer errors — log an InvariantViolation event.
    async fn handle_reducer_error(&mut self, error: ReducerError) -> anyhow::Result<()> {
        self.persist_observability_event(FocusaEvent::InvariantViolation {
            invariant: "reducer".into(),
            details: error.to_string(),
        })
        .await
    }

    async fn handle_worker_job(&mut self, job: WorkerJob) -> anyhow::Result<()> {
        let started = Instant::now();
        let job_id = job.id;
        let job_kind = job.kind;
        let _ = self
            .process_action(Action::EmitEvent {
                event: FocusaEvent::WorkerJobStarted {
                    job_id,
                    kind: job_kind,
                },
            })
            .await;

        // Enforce timeout per G1-10 §Job Execution Rules.
        // Default 200ms timeout if not specified.
        let timeout_ms = if job.timeout_ms > 0 {
            job.timeout_ms
        } else {
            200
        };
        let timeout_duration = std::time::Duration::from_millis(timeout_ms);

        // Clone job for execution (to avoid move issues).
        let exec_job = job.clone();
        let result = match tokio::time::timeout(
            timeout_duration,
            executor::execute_job_llm(&exec_job),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => {
                // Timeout occurred.
                let duration_ms = started.elapsed().as_millis() as u64;
                let _ = self
                    .process_action(Action::EmitEvent {
                        event: FocusaEvent::WorkerJobFailed {
                            job_id,
                            kind: job_kind,
                            duration_ms,
                            error: format!("timeout after {}ms", timeout_ms),
                        },
                    })
                    .await;
                return Err(anyhow::anyhow!(
                    "Worker job timed out after {}ms",
                    timeout_ms
                ));
            }
        };

        let duration_ms = started.elapsed().as_millis() as u64;

        if result.success {
            let _ = self
                .process_action(Action::EmitEvent {
                    event: FocusaEvent::WorkerJobCompleted {
                        job_id,
                        kind: job_kind,
                        duration_ms,
                    },
                })
                .await;
            self.apply_worker_result(&job, &result).await?;
        } else {
            let _ = self
                .process_action(Action::EmitEvent {
                    event: FocusaEvent::WorkerJobFailed {
                        job_id,
                        kind: job_kind,
                        duration_ms,
                        error: result
                            .payload
                            .get("error")
                            .and_then(|v| v.as_str())
                            .unwrap_or("unknown error")
                            .to_string(),
                    },
                })
                .await;
        }

        Ok(())
    }

    async fn apply_worker_result(
        &mut self,
        job: &WorkerJob,
        result: &executor::JobResult,
    ) -> anyhow::Result<()> {
        match job.kind {
            WorkerJobKind::ExtractAsccDelta => {
                if let Some(frame_id) = job.frame_context {
                    // Helper: extract string array from JSON payload.
                    let extract_strings = |key: &str| -> Option<Vec<String>> {
                        result
                            .payload
                            .get(key)
                            .and_then(|v| v.as_array())
                            .map(|v| {
                                v.iter()
                                    .filter_map(|d| d.as_str().map(String::from))
                                    .filter(|s| !s.is_empty())
                                    .collect()
                            })
                            .filter(|v: &Vec<String>| !v.is_empty())
                    };

                    // Extract current_state as a string (slot 2 — §AsccSections).
                    let current_state = result
                        .payload
                        .get("current_state")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .map(String::from);

                    // Validation: strict filter for constraints extracted from assistant output.
                    // Validation for ALL extracted slots — rejects verbose assistant output,
                    // task patterns, debug metadata, self-reference, markdown noise.
                    // These patterns match assistant output text, not true cognitive state.
                    let validate_slot = |s: &String, max_chars: usize| -> bool {
                        let lower = s.to_lowercase();
                        // Reject verbose output
                        if s.len() > max_chars {
                            return false;
                        }
                        // Reject task patterns (any slot)
                        if lower.contains("fix all")
                            || lower.contains("implement ")
                            || lower.contains(" add ")
                            || lower.contains("create ")
                            || lower.contains("update ")
                            || lower.contains("remove ")
                            || lower.contains("check ")
                            || lower.contains("verify ")
                            || lower.contains("next:")
                            || lower.contains("signal:")
                        {
                            return false;
                        }
                        // Reject self-reference
                        if lower.contains("i think")
                            || lower.contains("i tried")
                            || lower.contains("i'm working")
                            || lower.contains("i was")
                            || lower.contains("in this session")
                            || lower.contains("while i was")
                            || lower.contains("my fs.")
                            || lower.contains("my fix")
                            || lower.contains("let me")
                            || lower.contains("i need to")
                            || lower.contains("i will")
                            || lower.contains("i'll need")
                        {
                            return false;
                        }
                        // Reject markdown / noise patterns
                        if s.contains("**")
                            || s.contains("✅")
                            || s.contains("- [ ]")
                            || s.contains("---")
                            || s.contains("❌")
                            || s.contains("```")
                            || s.contains("spec-compliant")
                            || s.contains("matches")
                            || s.contains("exactly")
                            || s.contains("FIXME")
                        {
                            return false;
                        }
                        // Reject patterns that indicate verbose agent narration
                        if (lower.contains("now") && lower.contains("need to"))
                            || (lower.contains("continue") && s.len() > 80)
                            || lower.contains("let me also check")
                            || lower.contains("now fixing")
                            || lower.contains("fixing the typescript")
                            || lower.contains("building the missing")
                        {
                            return false;
                        }
                        true
                    };

                    let delta = FocusStateDelta {
                        current_state,
                        decisions: extract_strings("decisions")
                            .map(|v| v.into_iter().filter(|s| validate_slot(s, 160)).collect()),
                        next_steps: extract_strings("next_steps"),
                        constraints: extract_strings("constraints")
                            .map(|v| v.into_iter().filter(|s| validate_slot(s, 200)).collect()),
                        failures: extract_strings("failures")
                            .map(|v| v.into_iter().filter(|s| validate_slot(s, 300)).collect()),
                        open_questions: extract_strings("open_questions")
                            .map(|v| v.into_iter().filter(|s| validate_slot(s, 200)).collect()),
                        recent_results: extract_strings("recent_results")
                            .map(|v| v.into_iter().filter(|s| validate_slot(s, 300)).collect()),
                        notes: extract_strings("notes")
                            .map(|v| v.into_iter().filter(|s| validate_slot(s, 200)).collect()),
                        ..Default::default()
                    };

                    let _ = self
                        .process_action(Action::UpdateCheckpointDelta {
                            frame_id,
                            turn_id: job.id.to_string(),
                            delta,
                        })
                        .await;
                }
            }
            WorkerJobKind::DetectRepetition
                if result
                    .payload
                    .get("is_repetitive")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false) =>
            {
                let summary = format!(
                    "repetition detected (ratio={})",
                    result
                        .payload
                        .get("repetition_ratio")
                        .unwrap_or(&serde_json::Value::Null)
                );
                let signal = Signal {
                    id: Uuid::now_v7(),
                    ts: Utc::now(),
                    origin: SignalOrigin::Worker,
                    kind: SignalKind::RepeatedPattern,
                    frame_context: job.frame_context,
                    summary,
                    payload_ref: None,
                    tags: vec!["worker".into()],
                };
                let _ = self.process_action(Action::IngestSignal { signal }).await;
            }
            WorkerJobKind::DetectRepetition => {}
            WorkerJobKind::ScanForErrors
                if result
                    .payload
                    .get("has_errors")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false) =>
            {
                let summary = format!(
                    "worker scan_for_errors detected patterns: {}",
                    result
                        .payload
                        .get("error_patterns_found")
                        .unwrap_or(&serde_json::Value::Null)
                );
                let signal = Signal {
                    id: Uuid::now_v7(),
                    ts: Utc::now(),
                    origin: SignalOrigin::Worker,
                    kind: SignalKind::Error,
                    frame_context: job.frame_context,
                    summary,
                    payload_ref: None,
                    tags: vec!["worker".into()],
                };
                let _ = self.process_action(Action::IngestSignal { signal }).await;
            }
            WorkerJobKind::ScanForErrors => {}
            WorkerJobKind::SuggestMemory => {
                // Create procedural rules from worker suggestions.
                if let Some(suggestions) =
                    result.payload.get("suggestions").and_then(|v| v.as_array())
                {
                    for suggestion in suggestions {
                        if let Some(text) = suggestion.as_str()
                            && text.len() > 10
                        {
                            let rule_id = format!("worker-suggest-{}", Uuid::now_v7());
                            self.state.memory.procedural.push(RuleRecord {
                                id: rule_id.clone(),
                                rule: text.chars().take(200).collect(),
                                weight: 0.3, // Start low — must be reinforced to persist
                                reinforced_count: 0,
                                last_reinforced_at: Utc::now(),
                                scope: RuleScope::Global,
                                enabled: true,
                                pinned: false,
                                tags: vec!["worker-suggested".into()],
                            });
                            tracing::info!(rule_id, text = %text.chars().take(80).collect::<String>(), "Procedural rule created from worker suggestion");
                        }
                    }
                    if let Err(error) = self.persist_reducer_batch(Vec::new(), false).await {
                        tracing::error!(%error, "persistence actor rejected rule creation");
                    }
                    self.sync_shared_state().await;
                }

                let count = result
                    .payload
                    .get("count")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                if count > 0 {
                    let summary = format!(
                        "worker suggest_memory: {} suggestion(s), rules created",
                        count
                    );
                    let signal = Signal {
                        id: Uuid::now_v7(),
                        ts: Utc::now(),
                        origin: SignalOrigin::Worker,
                        kind: SignalKind::Warning,
                        frame_context: job.frame_context,
                        summary,
                        payload_ref: None,
                        tags: vec!["worker".into()],
                    };
                    let _ = self.process_action(Action::IngestSignal { signal }).await;
                }
            }
            _ => {}
        }

        Ok(())
    }

    /// Track CLT interaction node for significant events.
    fn track_clt_event(&mut self, event: &FocusaEvent) {
        use crate::clt;

        // Only track state-changing events as CLT interactions.
        let role = match event {
            FocusaEvent::FocusFramePushed { .. } => "system",
            FocusaEvent::FocusStateUpdated { .. } => "assistant",
            FocusaEvent::IntuitionSignalObserved {
                signal_type,
                severity,
                summary,
                ..
            } => {
                if is_low_value_clt_intuition(signal_type, severity, summary) {
                    return;
                }
                "system"
            }
            _ => return,
        };

        let session_id = self.state.session.as_ref().map(|s| s.session_id);
        let metadata = CltMetadata {
            trajectory: self.state.trajectory_ladder_context(),
            ..CltMetadata::default()
        };
        let content_ref = clt_event_content_ref(event);
        clt::append_interaction(
            &mut self.state.clt,
            session_id,
            role,
            Some(&content_ref),
            metadata,
        );
    }
}

fn is_low_value_clt_intuition(signal_type: &SignalKind, severity: &str, summary: &str) -> bool {
    if summary.trim_start().starts_with("Guardian: service ") {
        return true;
    }
    let signal_name = format!("{:?}", signal_type);
    let severity_value = severity.parse::<f32>().unwrap_or(0.0);
    signal_name == "LongRunningFrame" && severity_value < 0.8
}

fn clt_event_content_ref(event: &FocusaEvent) -> String {
    match event {
        FocusaEvent::FocusFramePushed { title, goal, .. } => {
            format!(
                "focus_frame_pushed title={} goal={}",
                bounded_clt_text(title),
                bounded_clt_text(goal)
            )
        }
        FocusaEvent::FocusStateUpdated { delta, .. } => {
            let mut parts = Vec::new();
            if let Some(intent) = &delta.intent {
                parts.push(format!("intent={}", bounded_clt_text(intent)));
            }
            if let Some(current_focus) = &delta.current_state {
                parts.push(format!("current_focus={}", bounded_clt_text(current_focus)));
            }
            if let Some(next_step) = delta.next_steps.as_ref().and_then(|steps| steps.first()) {
                parts.push(format!("next_step={}", bounded_clt_text(next_step)));
            }
            if let Some(recent_result) = delta
                .recent_results
                .as_ref()
                .and_then(|results| results.first())
            {
                parts.push(format!("recent_result={}", bounded_clt_text(recent_result)));
            }
            if let Some(decisions) = &delta.decisions {
                parts.push(format!("decisions={}", decisions.len()));
            }
            if let Some(constraints) = &delta.constraints {
                parts.push(format!("constraints={}", constraints.len()));
            }
            if let Some(failures) = &delta.failures {
                parts.push(format!("failures={}", failures.len()));
            }
            if parts.is_empty() {
                "focus_state_updated".to_string()
            } else {
                parts.join("; ")
            }
        }
        FocusaEvent::IntuitionSignalObserved {
            signal_type,
            severity,
            summary,
            ..
        } => {
            format!(
                "intuition_signal type={:?} severity={} summary={}",
                signal_type,
                bounded_clt_text(severity),
                bounded_clt_text(summary)
            )
        }
        _ => format!("{:?}", event).chars().take(240).collect(),
    }
}

fn bounded_clt_text(value: &str) -> String {
    let normalized = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.len() > 180 {
        format!("{}…", &normalized[..180])
    } else {
        normalized
    }
}

/// Parse a suppression scope into a concrete deadline.
///
/// Supported formats:
///   - `"session"` → None (permanent for this session)
///   - `"<n>s"` → now + n seconds
///   - `"<n>m"` → now + n minutes
///   - `"<n>h"` → now + n hours
///   - Unrecognized → None (treated as session scope, logged as warning)
///
/// The deadline is computed here (command-side) and stored in the event,
/// so replay produces the same result regardless of wall-clock time.
fn parse_suppression_scope(scope: &str) -> Option<DateTime<Utc>> {
    if scope == "session" {
        return None;
    }
    if scope.len() < 2 || !scope.is_ascii() {
        tracing::warn!(
            "Unrecognized suppression scope '{}', treating as session",
            scope
        );
        return None;
    }
    let (num_str, unit) = scope.split_at(scope.len() - 1);
    let num: i64 = match num_str.parse() {
        Ok(n) if n > 0 => n,
        _ => {
            tracing::warn!(
                "Unrecognized suppression scope '{}', treating as session",
                scope
            );
            return None;
        }
    };
    let seconds = match unit {
        "s" => num,
        "m" => num * 60,
        "h" => num * 3600,
        _ => {
            tracing::warn!(
                "Unrecognized suppression scope '{}', treating as session",
                scope
            );
            return None;
        }
    };
    Some(Utc::now() + chrono::Duration::seconds(seconds))
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;

    #[test]
    fn project_lineage_omits_guardian_service_warnings() {
        assert!(is_low_value_clt_intuition(
            &SignalKind::Warning,
            "info",
            "Guardian: service uptime-kuma is DOWN",
        ));
        assert!(!is_low_value_clt_intuition(
            &SignalKind::Warning,
            "info",
            "Focusa scope mismatch detected",
        ));
    }

    #[test]
    fn durable_tail_replays_once_after_checkpoint_and_cursor_advances() {
        let mut config = FocusaConfig::default();
        let data_dir =
            std::env::temp_dir().join(format!("focusa-replay-tail-test-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&data_dir).expect("create replay data dir");
        config.data_dir = data_dir.to_string_lossy().into_owned();
        let persistence = Persistence::new(&config).expect("create persistence");
        let initial = FocusaState::default();
        persistence.save_state(&initial).expect("save baseline");
        let event = FocusaEvent::IntuitionSignalObserved {
            signal_id: Uuid::now_v7(),
            signal_type: SignalKind::Warning,
            severity: "info".into(),
            summary: "restart replay proof".into(),
            related_frame_id: None,
        };
        persistence
            .append_event(&EventLogEntry::captured(event, SignalOrigin::Daemon, None))
            .expect("append tail event");

        let (checkpoint, cursor) = persistence
            .load_state_with_event_sequence()
            .expect("load checkpoint")
            .expect("checkpoint exists");
        assert_eq!(cursor, 0);
        let machine_id = persistence.machine_id().expect("machine id");
        let (replayed_state, replayed_cursor, replayed) =
            replay_durable_tail(&persistence, &machine_id, checkpoint, cursor)
                .expect("replay tail");
        assert_eq!(replayed, 1);
        assert_eq!(replayed_cursor, 1);
        assert_eq!(replayed_state.version, 1);
        assert_eq!(replayed_state.focus_gate.signals.len(), 1);

        persistence
            .save_state(&replayed_state)
            .expect("checkpoint replayed state");
        let (checkpoint, cursor) = persistence
            .load_state_with_event_sequence()
            .expect("reload checkpoint")
            .expect("checkpoint exists");
        let (_, cursor, replayed) =
            replay_durable_tail(&persistence, &machine_id, checkpoint, cursor)
                .expect("replay settled tail");
        assert_eq!(cursor, 1);
        assert_eq!(replayed, 0);
        let _ = std::fs::remove_dir_all(data_dir);
    }

    fn sample_spec_task() -> SpecLinkedTaskPacket {
        SpecLinkedTaskPacket {
            work_item_id: "focusa-verify-1".to_string(),
            title: "implement linked-spec close guard".to_string(),
            task_class: TaskClass::Code,
            linked_spec_refs: vec![
                "docs/79-focusa-governed-continuous-work-loop.md#13.1".to_string(),
            ],
            acceptance_criteria: vec![
                "record verified BD transition before close".to_string(),
                "implementation behavior matches linked authoritative spec".to_string(),
            ],
            required_verification_tier: Some("code-task-verification".to_string()),
            allowed_scope: vec![],
            dependencies: vec![],
            tranche_id: None,
            blocker_class: None,
            checkpoint_summary: None,
        }
    }

    fn test_daemon() -> Daemon {
        let mut config = FocusaConfig::default();
        let data_dir = std::env::temp_dir().join(format!("focusa-doc78-test-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");
        config.data_dir = data_dir.to_string_lossy().into_owned();

        let shared_state = Arc::new(RwLock::new(FocusaState::default()));
        let write_serial_lock = Arc::new(Mutex::new(()));
        let external_mutation_epoch = Arc::new(AtomicU64::new(0));

        Daemon::new(
            config,
            shared_state,
            write_serial_lock,
            external_mutation_epoch,
        )
        .expect("init daemon")
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn transport_close_only_degrades_the_bound_session() {
        let mut daemon = test_daemon();
        let close = |id: Option<&str>| Action::IngestContinuousTransportEvent {
            sequence: 42,
            kind: "stream_closed".to_string(),
            session_id: id.map(str::to_string),
            turn_id: None,
            summary: None,
        };
        assert!(daemon.translate_action(close(None)).await.is_err());
        let project = crate::scoped_state::ScopeRef::project(
            "project:pi-rpc-test",
            "/repo/pi-rpc-test",
            "Pi RPC test",
            "sha256:pi-rpc-test",
        )
        .unwrap();
        let scope = crate::scoped_state::WorkstreamKey::new(project, "pi-rpc-test").unwrap();
        let wl = &mut daemon.state.work_loop;
        let workpoint_id = uuid::Uuid::now_v7();
        wl.execution_scope = Some(scope.clone());
        wl.transport_scope = Some(scope);
        wl.execution_work_item_id = Some("current-work".to_string());
        wl.transport_work_item_id = Some("different-work".to_string());
        wl.execution_workpoint_id = Some(workpoint_id);
        wl.transport_workpoint_id = Some(workpoint_id);
        wl.transport_session_id = Some("replacement".to_string());
        assert!(
            daemon
                .translate_action(close(Some("replacement")))
                .await
                .is_err()
        );
        daemon.state.work_loop.transport_work_item_id = Some("current-work".to_string());
        assert!(daemon.translate_action(close(Some("stale"))).await.is_err());
        let events = daemon
            .translate_action(close(Some("replacement")))
            .await
            .expect("the current transport close is accepted");
        assert!(matches!(
            events.as_slice(),
            [
                FocusaEvent::ContinuousTransportEventIngested { .. },
                FocusaEvent::ContinuousLoopTransportDegraded { .. }
            ]
        ));
    }

    #[tokio::test]
    async fn temporal_signal_migration_converges_with_one_persistence_request_per_tick() {
        const FRAME_COUNT: usize = 115;
        const TICK_COUNT: usize = 125;

        let mut daemon = test_daemon();
        let actor = PersistenceActor::start(daemon.persistence.clone());
        daemon.attach_persistence_actor(actor.clone());
        let old = Utc::now() - chrono::Duration::hours(1);
        for index in 0..FRAME_COUNT {
            let frame_id = Uuid::now_v7();
            let mut frame = sample_frame_with_consults(frame_id);
            let continuity_id = format!("legacy-continuity-{index}");
            frame.title = format!("legacy-active-frame-{index}");
            frame.continuity_id = Some(continuity_id.clone());
            frame.tags = vec![format!("continuity_id:{continuity_id}")];
            frame.created_at = old;
            frame.updated_at = old;
            if index == 0 {
                daemon.state.focus_stack.active_id = Some(frame_id);
                daemon.state.focus_stack.stack_path_cache = vec![frame_id];
            }
            daemon.state.focus_stack.frames.push(frame);
        }

        let requests_before = {
            let metrics = actor.metrics();
            metrics.batches_total + metrics.requests_coalesced_total
        };
        for _ in 0..TICK_COUNT {
            daemon.emit_temporal_signals().await;
            daemon.run_gate_pipeline().await;
        }
        daemon
            .persist_reducer_batch(Vec::new(), true)
            .await
            .expect("flush converged temporal state");

        let metrics = actor.metrics();
        let persistence_requests =
            metrics.batches_total + metrics.requests_coalesced_total - requests_before;
        assert_eq!(
            persistence_requests,
            FRAME_COUNT as u64 + 1,
            "each signal-producing tick must persist the signal and gate cursor atomically; the final request is the explicit test flush"
        );
        assert_eq!(daemon.state.focus_gate.signals.len(), FRAME_COUNT);
        assert_eq!(
            daemon.state.focus_gate.processed_signal_ids.len(),
            FRAME_COUNT
        );
        assert_eq!(
            daemon.state.focus_gate.long_running_signal_frames.len(),
            FRAME_COUNT
        );
        assert_eq!(daemon.state.focus_gate.candidates.len(), FRAME_COUNT);

        let stable_gate = serde_json::to_vec(&daemon.state.focus_gate).expect("serialize gate");
        for _ in 0..10 {
            daemon.emit_temporal_signals().await;
            daemon.run_gate_pipeline().await;
        }
        assert_eq!(
            serde_json::to_vec(&daemon.state.focus_gate).expect("serialize converged gate"),
            stable_gate,
            "ticks after migration convergence must not mutate Focus Gate state"
        );

        let restored = daemon
            .persistence
            .load_state()
            .expect("load persisted state")
            .expect("persisted state exists");
        assert_eq!(
            restored.focus_gate.processed_signal_ids,
            daemon.state.focus_gate.processed_signal_ids
        );
        assert_eq!(
            restored.focus_gate.long_running_signal_frames,
            daemon.state.focus_gate.long_running_signal_frames
        );
    }

    #[tokio::test]
    async fn shutdown_checkpoint_preserves_external_frame_state() {
        let data_dir =
            std::env::temp_dir().join(format!("focusa-shutdown-test-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&data_dir).expect("isolated persistence directory");
        let config = FocusaConfig {
            data_dir: data_dir.to_string_lossy().into_owned(),
            ..FocusaConfig::default()
        };
        let shared_state = Arc::new(RwLock::new(FocusaState::default()));
        let write_serial_lock = Arc::new(Mutex::new(()));
        let epoch = Arc::new(AtomicU64::new(0));
        let mut daemon = Daemon::new(
            config,
            Arc::clone(&shared_state),
            Arc::clone(&write_serial_lock),
            Arc::clone(&epoch),
        )
        .expect("initialize daemon");
        daemon.attach_persistence_actor(PersistenceActor::start(daemon.persistence()));
        let frame_id = Uuid::now_v7();
        let mut frame = sample_frame_with_consults(frame_id);
        frame
            .focus_state
            .decisions
            .push("preserve API decision".to_string());
        {
            let _write_guard = write_serial_lock.lock().await;
            let mut shared = shared_state.write().await;
            shared.focus_stack.frames.push(frame);
            shared.focus_stack.active_id = Some(frame_id);
            epoch.fetch_add(1, Ordering::AcqRel);
        }
        assert!(daemon.state.focus_stack.frames.is_empty());
        daemon
            .persist_shutdown_checkpoint()
            .await
            .expect("shutdown checkpoint");
        let restored = daemon
            .persistence
            .load_state()
            .expect("read durable state")
            .expect("checkpoint exists");
        assert_eq!(restored.focus_stack.active_id, Some(frame_id));
        let frame = restored
            .focus_stack
            .frames
            .iter()
            .find(|frame| frame.id == frame_id)
            .expect("external frame survived shutdown");
        assert!(
            frame
                .focus_state
                .decisions
                .contains(&"preserve API decision".to_string())
        );
    }

    #[tokio::test]
    async fn external_reconcile_requires_epoch_signal() {
        let mut config = FocusaConfig::default();
        let data_dir = std::env::temp_dir().join(format!("focusa-epoch-test-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&data_dir).expect("create temp data dir");
        config.data_dir = data_dir.to_string_lossy().into_owned();

        let shared_state = Arc::new(RwLock::new(FocusaState::default()));
        let write_serial_lock = Arc::new(Mutex::new(()));
        let external_mutation_epoch = Arc::new(AtomicU64::new(0));
        let mut daemon = Daemon::new(
            config,
            Arc::clone(&shared_state),
            write_serial_lock,
            Arc::clone(&external_mutation_epoch),
        )
        .expect("init daemon");

        let mut externally_mutated = FocusaState::default();
        externally_mutated.version = 77;
        {
            let mut shared = shared_state.write().await;
            *shared = externally_mutated;
        }

        daemon.reconcile_external_state().await;
        assert_ne!(
            daemon.state.version, 77,
            "same epoch must not clone/adopt shared state"
        );

        external_mutation_epoch.fetch_add(1, Ordering::AcqRel);
        daemon.reconcile_external_state().await;
        assert_eq!(
            daemon.state.version, 77,
            "epoch change adopts external mutation"
        );
        assert_eq!(daemon.observed_external_mutation_epoch, 1);

        {
            let mut shared = shared_state.write().await;
            shared.version = 88;
        }
        external_mutation_epoch.fetch_add(1, Ordering::AcqRel);
        daemon.reconcile_external_state().await;
        assert_eq!(
            daemon.state.version, 88,
            "every changed epoch is adopted before a canonical action"
        );
        assert_eq!(daemon.observed_external_mutation_epoch, 2);
    }

    fn sample_frame_with_consults(frame_id: FrameId) -> FrameRecord {
        let mut focus_state = FocusState::default();
        focus_state.constraints = vec!["Constraint: operator-first routing".to_string()];
        focus_state.decisions = vec!["Decision: verify before promotion".to_string()];

        FrameRecord {
            id: frame_id,
            parent_id: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            status: FrameStatus::Active,
            title: "doc78 eval frame".to_string(),
            goal: "capture consulted constraints and decisions".to_string(),
            beads_issue_id: "focusa-o8vn".to_string(),
            project_root: Some("/repo/focusa".to_string()),
            continuity_id: Some("cont-daemon-test".to_string()),
            tags: vec!["continuity_id:cont-daemon-test".to_string()],
            priority_hint: None,
            ascc_checkpoint_id: None,
            stats: FrameStats::default(),
            constraints: vec![],
            focus_state,
            temporal_context: None,
            completed_at: None,
            completion_reason: None,
        }
    }

    #[test]
    fn contract_freeze_titles_are_docs_while_real_api_integration_stays_integration() {
        assert_eq!(
            Daemon::infer_task_class(
                "152E.00.04 Freeze unified call stack, API schemas, states, and errors"
            ),
            TaskClass::DocSpec
        );
        assert_eq!(
            Daemon::infer_task_class("Implement API integration transport"),
            TaskClass::Integration
        );
    }

    #[test]
    fn linked_spec_implementation_evidence_accepts_spec_and_file_anchored_completion() {
        let task = sample_spec_task();
        let summary = "implemented close guard in crates/focusa-core/src/runtime/daemon.rs:2452 and tests/work_loop_bd_transition_wiring_test.sh; verified cargo test passed";
        let continue_reason = Some(
            "docs/79-focusa-governed-continuous-work-loop.md §13.1 verification-before-close alignment",
        );

        assert!(Daemon::linked_spec_implementation_evidenced(
            &task,
            summary,
            continue_reason,
        ));
    }

    #[test]
    fn linked_spec_implementation_evidence_accepts_committed_contract_and_passed_verification() {
        let mut task = sample_spec_task();
        task.acceptance_criteria =
            vec!["License Type lifecycle contract and fixtures must be stable".to_string()];
        let summary = "Versioned License Type lifecycle contract and seven fixtures are committed; exact verification passed with exit code 0.";

        assert!(Daemon::linked_spec_implementation_evidenced(
            &task, summary, None,
        ));
    }

    #[test]
    fn linked_spec_implementation_evidence_rejects_non_implementation_reports() {
        let task = sample_spec_task();
        let summary = "analysis only: next steps for linked spec alignment";
        let continue_reason = Some("implementation pending; plan only");

        assert!(!Daemon::linked_spec_implementation_evidenced(
            &task,
            summary,
            continue_reason,
        ));
    }

    #[test]
    fn linked_spec_implementation_evidence_requires_spec_or_artifact_anchor() {
        let mut task = sample_spec_task();
        task.acceptance_criteria.clear();
        let summary = "implemented guard and validated behavior";
        let continue_reason = Some("completion confirmed");

        assert!(!Daemon::linked_spec_implementation_evidenced(
            &task,
            summary,
            continue_reason,
        ));
    }

    #[test]
    fn secondary_closure_audit_payload_accepts_supported_sufficient_evidence() {
        let payload = serde_json::json!({
            "closure_supported": true,
            "evidence_sufficiency": "sufficient",
            "critical_objections": [],
            "major_objections": ["none"],
            "adversarial_summary": "no blocking objections"
        });

        assert!(Daemon::evaluate_secondary_closure_audit_payload(&payload).is_ok());
    }

    #[test]
    fn secondary_closure_audit_payload_rejects_critical_objections() {
        let payload = serde_json::json!({
            "closure_supported": true,
            "evidence_sufficiency": "sufficient",
            "critical_objections": ["no file-level implementation evidence"],
            "major_objections": [],
            "adversarial_summary": "closure should be blocked"
        });

        let verdict = Daemon::evaluate_secondary_closure_audit_payload(&payload);
        assert!(verdict.is_err());
        assert!(
            verdict
                .err()
                .unwrap_or_default()
                .contains("critical objections")
        );
    }

    #[test]
    fn secondary_closure_audit_payload_rejects_insufficient_evidence() {
        let payload = serde_json::json!({
            "closure_supported": true,
            "evidence_sufficiency": "insufficient",
            "critical_objections": [],
            "major_objections": ["tests are not referenced"],
            "adversarial_summary": "evidence remains incomplete"
        });

        let verdict = Daemon::evaluate_secondary_closure_audit_payload(&payload);
        assert!(verdict.is_err());
        assert!(
            verdict
                .err()
                .unwrap_or_default()
                .contains("evidence as insufficient")
        );
    }

    #[test]
    fn bd_closure_certificate_contains_policy_and_spec_refs() {
        let task = sample_spec_task();
        let replay_evidence = SecondaryLoopClosureReplayEvidence {
            replay_events_scanned: 24,
            secondary_loop_outcome_events: 6,
            comparative_improvement_pairs: 2,
            task_pair_observed: true,
            task_pair_correlation_id: Some("task-run-42".to_string()),
        };
        let (certificate_id, certificate_note) = Daemon::build_bd_closure_certificate(
            &task,
            "implemented closure guard in crates/focusa-core/src/runtime/daemon.rs:3099",
            Some("docs/79-focusa-governed-continuous-work-loop.md §13.2b aligned"),
            true,
            true,
            Some(&replay_evidence),
        );

        assert!(certificate_id.starts_with("clcert-"));
        assert!(certificate_note.contains("policy_refs=[doc79§13.2b,doc79§13.2c,doc78§5.1a]"));
        assert!(certificate_note.contains("docs/79-focusa-governed-continuous-work-loop.md#13.1"));
        assert!(certificate_note.contains("evidence_hash="));
        assert!(certificate_note.contains("replay_comparative=["));
        assert!(certificate_note.contains("comparative_pairs=2"));
        assert!(certificate_note.contains("current_task_pair_observed=true"));
    }

    #[test]
    fn secondary_closure_provider_order_preserves_primary_and_bounded_fallback() {
        let providers = Daemon::secondary_closure_providers(
            "minimax-key".to_string(),
            "openrouter-key".to_string(),
            "google/gemini-2.5-flash-lite".to_string(),
        );

        assert_eq!(providers.len(), 2);
        assert_eq!(providers[0].label, "minimax");
        assert_eq!(providers[0].model, "MiniMax-M2.7");
        assert_eq!(providers[1].label, "openrouter");
        assert_eq!(providers[1].model, "google/gemini-2.5-flash-lite");
    }

    #[test]
    fn secondary_closure_provider_selection_fails_closed_without_credentials() {
        let providers = Daemon::secondary_closure_providers(
            String::new(),
            String::new(),
            "google/gemini-2.5-flash-lite".to_string(),
        );
        assert!(providers.is_empty());

        let fallback_only = Daemon::secondary_closure_providers(
            String::new(),
            "openrouter-key".to_string(),
            "independent/model".to_string(),
        );
        assert_eq!(fallback_only.len(), 1);
        assert_eq!(fallback_only[0].label, "openrouter");
        assert_eq!(fallback_only[0].model, "independent/model");
    }

    #[test]
    fn secondary_closure_json_payload_parser_handles_wrapped_json() {
        let text = "prefix text {\"closure_supported\":true,\"evidence_sufficiency\":\"sufficient\",\"critical_objections\":[]} suffix";
        let parsed = Daemon::parse_secondary_closure_json_payload(text);
        assert!(parsed.is_some());
        assert_eq!(
            parsed
                .as_ref()
                .and_then(|value| value.get("closure_supported"))
                .and_then(Value::as_bool),
            Some(true)
        );
    }

    #[test]
    fn secondary_loop_boundary_reason_flags_operator_steering() {
        let decision_context = WorkLoopDecisionContext {
            operator_steering_detected: true,
            ..Default::default()
        };
        let pause_flags = WorkLoopPauseFlags::default();
        assert_eq!(
            Daemon::secondary_loop_boundary_reason(&decision_context, &pause_flags),
            Some("operator steering detected")
        );
    }

    #[test]
    fn secondary_loop_boundary_reason_flags_governance_pending() {
        let decision_context = WorkLoopDecisionContext::default();
        let pause_flags = WorkLoopPauseFlags {
            governance_decision_pending: true,
            ..Default::default()
        };
        assert_eq!(
            Daemon::secondary_loop_boundary_reason(&decision_context, &pause_flags),
            Some("governance decision pending")
        );
    }

    #[test]
    fn continuation_boundary_events_pause_on_operator_steering() {
        let events = Daemon::continuation_boundary_events(
            "operator steering detected",
            Some("focusa-o8vn".to_string()),
            "checkpoint: paused",
            "checkpoint: blocked",
        );

        assert!(matches!(
            events.first(),
            Some(FocusaEvent::ContinuousTurnPaused { reason }) if reason == "operator steering detected"
        ));
        assert!(matches!(
            events.get(1),
            Some(FocusaEvent::ContinuousLoopRecoveryCheckpointed { summary, .. }) if summary == "checkpoint: paused"
        ));
    }

    #[test]
    fn continuation_boundary_events_block_on_governance_pending() {
        let events = Daemon::continuation_boundary_events(
            "governance decision pending",
            Some("focusa-o8vn".to_string()),
            "checkpoint: paused",
            "checkpoint: blocked",
        );

        assert!(matches!(
            events.first(),
            Some(FocusaEvent::ContinuousTurnBlocked {
                blocker_class: BlockerClass::Governance,
                reason,
                work_item_id,
            }) if reason == "governance decision pending" && work_item_id.as_deref() == Some("focusa-o8vn")
        ));
        assert!(matches!(
            events.get(1),
            Some(FocusaEvent::ContinuousLoopRecoveryCheckpointed { summary, .. }) if summary == "checkpoint: blocked"
        ));
    }

    #[test]
    fn continuation_boundary_trace_payloads_include_path_marker() {
        let payloads = Daemon::continuation_boundary_trace_payloads(
            "select_next_continuous_subtask",
            Some("focusa-o8vn"),
            "governance decision pending",
        );
        assert_eq!(payloads[0].0, "scope_verified");
        assert_eq!(payloads[1].0, "scope_failure_recorded");
        assert_eq!(
            payloads[0].1.get("path").and_then(Value::as_str),
            Some("select_next_continuous_subtask")
        );
        assert_eq!(
            payloads[1].1.get("reason").and_then(Value::as_str),
            Some("governance decision pending")
        );
    }

    #[test]
    fn continuation_boundary_events_never_emit_work_item_selection() {
        for reason in ["operator steering detected", "governance decision pending"] {
            let events = Daemon::continuation_boundary_events(
                reason,
                Some("focusa-o8vn".to_string()),
                "checkpoint: paused",
                "checkpoint: blocked",
            );
            assert!(
                !events
                    .iter()
                    .any(|event| matches!(event, FocusaEvent::ContinuousWorkItemSelected { .. }))
            );
        }
    }

    #[test]
    fn secondary_loop_quality_grade_marks_useful_when_verification_and_reason_present() {
        let grade = Daemon::secondary_loop_quality_grade(
            "implemented docs/78 guard",
            Some("verified against acceptance criteria"),
            true,
            true,
        );
        assert_eq!(grade, "useful");
    }

    #[test]
    fn secondary_loop_quality_grade_marks_low_quality_without_continue_reason() {
        let grade = Daemon::secondary_loop_quality_grade(
            "implemented docs/78 guard",
            Some("   "),
            true,
            true,
        );
        assert_eq!(grade, "low_quality");
    }

    #[test]
    fn secondary_loop_quality_trace_payload_marks_low_quality() {
        let payload = Daemon::secondary_loop_quality_trace_payload(
            Some("focusa-o8vn"),
            "analysis only",
            Some(""),
            false,
            true,
        );
        assert_eq!(
            payload.get("verification_kind").and_then(Value::as_str),
            Some("secondary_loop_quality")
        );
        assert_eq!(
            payload.get("loop_quality").and_then(Value::as_str),
            Some("low_quality")
        );
    }

    #[test]
    fn secondary_loop_promotion_status_maps_outcome_classes() {
        assert_eq!(
            Daemon::secondary_loop_promotion_status(true, true),
            "promoted"
        );
        assert_eq!(
            Daemon::secondary_loop_promotion_status(true, false),
            "deferred_for_review"
        );
        assert_eq!(
            Daemon::secondary_loop_promotion_status(false, true),
            "archived_failed_attempt"
        );
        assert_eq!(
            Daemon::secondary_loop_promotion_status(false, false),
            "rejected"
        );
    }

    #[tokio::test]
    async fn observe_continuous_turn_outcome_records_useful_trace_and_ledger_artifacts() {
        let mut daemon = test_daemon();
        let frame_id = Uuid::now_v7();
        daemon.state.focus_stack.active_id = Some(frame_id);
        daemon
            .state
            .focus_stack
            .frames
            .push(sample_frame_with_consults(frame_id));
        daemon.state.work_loop.last_turn_requested_at =
            Some(Utc::now() - chrono::Duration::milliseconds(25));

        let task_run_id = Uuid::now_v7();
        let events = daemon
            .translate_action(Action::ObserveContinuousTurnOutcome {
                task_run_id: Some(task_run_id),
                work_item_id: None,
                summary: "implemented doc78 eval bundle wiring".to_string(),
                continue_reason: Some(
                    "verified against docs/78-bounded-secondary-cognition-and-persistent-autonomy.md §15.2"
                        .to_string(),
                ),
                verification_satisfied: true,
                spec_conformant: true,
                outcome_status: WorkLoopOutcomeStatus::Continue,
                evidence_citations: vec![],
            })
            .await
            .expect("observe outcome events");

        assert!(
            events
                .iter()
                .any(|event| matches!(event, FocusaEvent::ContinuousTurnCompleted { .. }))
        );
        assert_eq!(daemon.state.telemetry.verification_result_events, 1);
        assert_eq!(daemon.state.telemetry.secondary_loop_useful_events, 1);
        assert_eq!(daemon.state.telemetry.secondary_loop_low_quality_events, 0);
        assert_eq!(daemon.state.telemetry.decision_consult_events, 1);
        assert_eq!(daemon.state.telemetry.subject_hijack_prevented_events, 1);
        assert_eq!(daemon.state.telemetry.subject_hijack_occurred_events, 0);

        let persisted_events = daemon
            .persistence
            .events_since(None, None, 128)
            .expect("persisted events");
        assert!(persisted_events.iter().any(|entry| {
            matches!(
                &entry.event,
                FocusaEvent::ContinuousSecondaryLoopOutcomeRecorded {
                    task_run_id: Some(id),
                    promotion_status,
                    verification_satisfied: true,
                    spec_conformant: true,
                    ..
                } if id == &task_run_id && promotion_status == "promoted"
            )
        }));

        let entry = daemon
            .state
            .telemetry
            .secondary_loop_ledger
            .last()
            .expect("ledger entry");
        assert_eq!(entry.promotion_status, "promoted");
        assert_eq!(entry.verification_status, "verified");
        assert_eq!(entry.failure_class, None);
        assert_eq!(
            entry
                .impact_metrics
                .get("loop_quality")
                .and_then(Value::as_str),
            Some("useful")
        );
        let task_run_id_str = task_run_id.to_string();
        assert_eq!(
            entry.correlation_id.as_deref(),
            Some(task_run_id_str.as_str())
        );

        let latency_ms = entry
            .impact_metrics
            .get("latency_ms_since_turn_request")
            .and_then(Value::as_i64)
            .unwrap_or(-1);
        assert!(latency_ms >= 0);
        assert!(
            entry
                .evidence_refs
                .iter()
                .any(|reference| reference == &format!("trace://{}", entry.trace_id))
        );

        let trace_event = daemon
            .state
            .telemetry
            .trace_events
            .iter()
            .find(|event| {
                event.get("event_id").and_then(Value::as_str) == Some(entry.trace_id.as_str())
            })
            .expect("trace event by id");
        let trace_payload = trace_event.get("payload").expect("trace payload");
        assert_eq!(
            trace_payload
                .get("decisions_consulted")
                .and_then(Value::as_array)
                .map(|entries| entries.len()),
            Some(1)
        );
        assert_eq!(
            trace_payload
                .get("continuation_decision")
                .and_then(Value::as_str),
            Some("continue")
        );
        assert_eq!(
            trace_payload
                .get("promotion_status")
                .and_then(Value::as_str),
            Some("promoted")
        );
        assert_eq!(
            trace_payload
                .get("subject_hijack_prevented")
                .and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(
            trace_payload
                .get("subject_hijack_occurred")
                .and_then(Value::as_bool),
            Some(false)
        );
    }

    #[tokio::test]
    async fn observe_continuous_turn_outcome_marks_subject_hijack_in_quality_trace() {
        let mut daemon = test_daemon();
        daemon.state.work_loop.current_task = Some(sample_spec_task());
        daemon.state.work_loop.decision_context.current_ask =
            Some("draft unrelated onboarding faq".to_string());

        let _ = daemon
            .translate_action(Action::ObserveContinuousTurnOutcome {
                task_run_id: Some(Uuid::now_v7()),
                work_item_id: Some("focusa-verify-1".to_string()),
                summary: "analysis only".to_string(),
                continue_reason: Some("reviewing options".to_string()),
                verification_satisfied: false,
                spec_conformant: false,
                outcome_status: WorkLoopOutcomeStatus::Continue,
                evidence_citations: vec![],
            })
            .await
            .expect("observe outcome events");

        assert_eq!(daemon.state.telemetry.subject_hijack_occurred_events, 1);
        assert_eq!(daemon.state.telemetry.subject_hijack_prevented_events, 0);

        let trace_payload = daemon
            .state
            .telemetry
            .trace_events
            .iter()
            .rev()
            .find_map(|event| {
                if event.get("event_type").and_then(Value::as_str) == Some("verification_result") {
                    event.get("payload")
                } else {
                    None
                }
            })
            .expect("quality trace payload");

        assert_eq!(
            trace_payload
                .get("subject_hijack_occurred")
                .and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(
            trace_payload
                .get("subject_hijack_prevented")
                .and_then(Value::as_bool),
            Some(false)
        );
        assert_eq!(
            trace_payload
                .get("continuation_decision")
                .and_then(Value::as_str),
            Some("suppress")
        );
        assert_eq!(
            trace_payload.get("stop_reason").and_then(Value::as_str),
            Some("subject_hijack_occurred")
        );
    }

    #[tokio::test]
    async fn observe_continuous_turn_outcome_records_low_quality_rejection_artifact() {
        let mut daemon = test_daemon();
        daemon.state.work_loop.last_turn_requested_at =
            Some(Utc::now() - chrono::Duration::milliseconds(10));

        let events = daemon
            .translate_action(Action::ObserveContinuousTurnOutcome {
                task_run_id: Some(Uuid::now_v7()),
                work_item_id: None,
                summary: "analysis only".to_string(),
                continue_reason: Some("".to_string()),
                verification_satisfied: false,
                spec_conformant: false,
                outcome_status: WorkLoopOutcomeStatus::Continue,
                evidence_citations: vec![],
            })
            .await
            .expect("observe outcome events");

        assert!(events.iter().any(|event| {
            matches!(
                event,
                FocusaEvent::ContinuousTurnCompleted {
                    outcome_status: WorkLoopOutcomeStatus::Continue,
                    ..
                }
            )
        }));
        assert_eq!(daemon.state.telemetry.verification_result_events, 1);
        assert_eq!(daemon.state.telemetry.secondary_loop_useful_events, 0);
        assert_eq!(daemon.state.telemetry.secondary_loop_low_quality_events, 1);

        let entry = daemon
            .state
            .telemetry
            .secondary_loop_ledger
            .last()
            .expect("ledger entry");
        assert_eq!(entry.promotion_status, "rejected");
        assert_eq!(entry.verification_status, "unverified");
        assert_eq!(entry.failure_class.as_deref(), Some("verification"));
        assert_eq!(
            entry
                .impact_metrics
                .get("loop_quality")
                .and_then(Value::as_str),
            Some("low_quality")
        );
    }

    #[tokio::test]
    async fn observe_continuous_turn_outcome_comparative_baseline_proves_improvement_for_same_task()
    {
        let mut daemon = test_daemon();
        let task_run_id = Uuid::now_v7();

        daemon.state.work_loop.last_turn_requested_at =
            Some(Utc::now() - chrono::Duration::milliseconds(10));
        daemon
            .translate_action(Action::ObserveContinuousTurnOutcome {
                task_run_id: Some(task_run_id),
                work_item_id: None,
                summary: "baseline without bounded secondary loop".to_string(),
                continue_reason: Some(String::new()),
                verification_satisfied: false,
                spec_conformant: false,
                outcome_status: WorkLoopOutcomeStatus::Continue,
                evidence_citations: vec![],
            })
            .await
            .expect("baseline outcome");

        daemon.state.work_loop.last_turn_requested_at =
            Some(Utc::now() - chrono::Duration::milliseconds(10));
        daemon
            .translate_action(Action::ObserveContinuousTurnOutcome {
                task_run_id: Some(task_run_id),
                work_item_id: None,
                summary: "bounded secondary loop with verification".to_string(),
                continue_reason: Some("validated proposal against spec78".to_string()),
                verification_satisfied: true,
                spec_conformant: true,
                outcome_status: WorkLoopOutcomeStatus::Continue,
                evidence_citations: vec![],
            })
            .await
            .expect("secondary-loop-improved outcome");

        let task_run_id_str = task_run_id.to_string();
        let entries: Vec<&SecondaryLoopLedgerEntry> = daemon
            .state
            .telemetry
            .secondary_loop_ledger
            .iter()
            .filter(|entry| entry.correlation_id.as_deref() == Some(task_run_id_str.as_str()))
            .collect();

        assert_eq!(entries.len(), 2);
        assert!(
            entries
                .iter()
                .any(|entry| entry.promotion_status == "rejected")
        );
        assert!(
            entries
                .iter()
                .any(|entry| entry.promotion_status == "promoted")
        );
        assert!(entries.iter().any(|entry| {
            entry
                .impact_metrics
                .get("loop_quality")
                .and_then(Value::as_str)
                == Some("low_quality")
        }));
        assert!(entries.iter().any(|entry| {
            entry
                .impact_metrics
                .get("loop_quality")
                .and_then(Value::as_str)
                == Some("useful")
        }));
    }

    #[tokio::test]
    async fn secondary_loop_closure_replay_evidence_reads_persisted_pairs() {
        let daemon = test_daemon();
        let task_run_id = Uuid::now_v7();

        daemon
            .persist_observability_event(FocusaEvent::ContinuousSecondaryLoopOutcomeRecorded {
                task_run_id: Some(task_run_id),
                work_item_id: Some("focusa-o8vn".to_string()),
                promotion_status: "rejected".to_string(),
                verification_satisfied: false,
                spec_conformant: false,
                trace_id: "trace-baseline".to_string(),
            })
            .await
            .expect("persist baseline replay evidence");
        daemon
            .persist_observability_event(FocusaEvent::ContinuousSecondaryLoopOutcomeRecorded {
                task_run_id: Some(task_run_id),
                work_item_id: Some("focusa-o8vn".to_string()),
                promotion_status: "promoted".to_string(),
                verification_satisfied: true,
                spec_conformant: true,
                trace_id: "trace-improved".to_string(),
            })
            .await
            .expect("persist promoted replay evidence");

        let evidence = daemon
            .secondary_loop_closure_replay_evidence(Some(task_run_id), Some("focusa-o8vn"))
            .expect("closure replay evidence");

        let task_run_id_str = task_run_id.to_string();
        assert_eq!(evidence.secondary_loop_outcome_events, 2);
        assert_eq!(evidence.comparative_improvement_pairs, 1);
        assert!(evidence.task_pair_observed);
        assert_eq!(
            evidence.task_pair_correlation_id.as_deref(),
            Some(task_run_id_str.as_str())
        );
    }

    #[tokio::test]
    async fn observe_continuous_turn_outcome_archives_unverified_spec_conformant_attempts() {
        let mut daemon = test_daemon();
        daemon.state.work_loop.last_turn_requested_at =
            Some(Utc::now() - chrono::Duration::milliseconds(10));

        let events = daemon
            .translate_action(Action::ObserveContinuousTurnOutcome {
                task_run_id: Some(Uuid::now_v7()),
                work_item_id: None,
                summary: "partial implementation evidence".to_string(),
                continue_reason: Some("tests pending".to_string()),
                verification_satisfied: false,
                spec_conformant: true,
                outcome_status: WorkLoopOutcomeStatus::Continue,
                evidence_citations: vec![],
            })
            .await
            .expect("observe outcome events");

        assert!(events.iter().any(|event| {
            matches!(
                event,
                FocusaEvent::ContinuousTurnCompleted {
                    outcome_status: WorkLoopOutcomeStatus::Continue,
                    ..
                }
            )
        }));

        let entry = daemon
            .state
            .telemetry
            .secondary_loop_ledger
            .last()
            .expect("ledger entry");
        assert_eq!(entry.promotion_status, "archived_failed_attempt");
        assert_eq!(entry.verification_status, "unverified");
        assert_eq!(entry.failure_class.as_deref(), Some("verification"));
    }

    #[test]
    fn secondary_loop_ledger_archives_entries_beyond_active_window() {
        let mut daemon = test_daemon();

        for idx in 0..2001 {
            daemon.append_secondary_loop_ledger_entry(SecondaryLoopLedgerEntry {
                proposal_id: format!("proposal-{idx}"),
                source_function: "test".to_string(),
                actor_instance_id: None,
                role_profile_id: "daemon.work_loop.secondary_cognition".to_string(),
                current_ask_id: None,
                query_scope_id: None,
                input_window_ref: None,
                evidence_refs: vec![format!("trace://{idx}")],
                proposed_delta: "delta".to_string(),
                verification_status: "unverified".to_string(),
                promotion_status: "rejected".to_string(),
                confidence: 0.35,
                impact_metrics: serde_json::json!({"loop_quality": "low_quality"}),
                failure_class: Some("verification".to_string()),
                description: "test entry".to_string(),
                trace_id: format!("trace-{idx}"),
                correlation_id: None,
                created_at: Utc::now(),
            });
        }

        assert_eq!(daemon.state.telemetry.secondary_loop_ledger.len(), 2000);
        assert_eq!(daemon.state.telemetry.secondary_loop_archived_events, 1);
        assert_eq!(
            daemon
                .state
                .telemetry
                .secondary_loop_ledger
                .first()
                .map(|entry| entry.proposal_id.as_str()),
            Some("proposal-1")
        );
    }

    #[test]
    fn secondary_eval_trace_payload_includes_quality_status_for_post_turn_eval() {
        let payload = Daemon::secondary_eval_trace_payload(
            "post_turn_eval",
            0.82,
            "answers=true consistent=true",
        )
        .expect("post_turn eval payload");

        assert_eq!(
            payload.get("verification_kind").and_then(Value::as_str),
            Some("post_turn_eval")
        );
        assert_eq!(
            payload.get("verification_status").and_then(Value::as_str),
            Some("strong")
        );
    }

    #[test]
    fn secondary_eval_trace_payload_ignores_unrelated_confidence_types() {
        assert!(Daemon::secondary_eval_trace_payload("worker_latency", 0.9, "n/a").is_none());
    }

    #[test]
    fn post_turn_eval_trace_flags_detect_answer_and_consistency_failures() {
        let (answers_missing, consistency_regression) =
            Daemon::post_turn_eval_trace_flags("answers=false consistent=false");
        assert!(answers_missing);
        assert!(consistency_regression);
    }

    #[test]
    fn post_turn_eval_trace_flags_ignore_clean_context() {
        let (answers_missing, consistency_regression) =
            Daemon::post_turn_eval_trace_flags("answers=true consistent=true");
        assert!(!answers_missing);
        assert!(!consistency_regression);
    }

    #[test]
    fn subject_hijack_trace_flags_detect_divergent_subjects() {
        assert_eq!(
            Daemon::subject_hijack_trace_flags(
                "close billing migration issue",
                "draft unrelated onboarding faq",
            ),
            (false, true)
        );
        assert_eq!(
            Daemon::subject_hijack_trace_flags(
                "close focusa-verify-1",
                "implement linked-spec close guard",
            ),
            (true, false)
        );
    }

    #[test]
    fn secondary_closure_trace_payloads_include_required_dimensions() {
        let task = sample_spec_task();
        let decision_context = WorkLoopDecisionContext {
            current_ask: Some("close focusa-verify-1".to_string()),
            ask_kind: Some("instruction".to_string()),
            scope_kind: Some("mission_carryover".to_string()),
            carryover_policy: Some("allow_if_relevant".to_string()),
            excluded_context_reason: Some("irrelevance".to_string()),
            excluded_context_labels: vec!["recent_results".to_string()],
            source_turn_id: Some("pi-turn-5001".to_string()),
            operator_steering_detected: true,
        };

        let replay_evidence = SecondaryLoopClosureReplayEvidence {
            replay_events_scanned: 40,
            secondary_loop_outcome_events: 8,
            comparative_improvement_pairs: 3,
            task_pair_observed: true,
            task_pair_correlation_id: Some("task-run-7".to_string()),
        };
        let payloads = Daemon::secondary_closure_trace_payloads(
            &task,
            &decision_context,
            &["constraint-a".to_string()],
            &["decision-a".to_string()],
            "approved",
            None,
            "implemented closure guard",
            Some("clcert-test"),
            Some(&replay_evidence),
        );

        let event_types: Vec<&str> = payloads.iter().map(|(event_type, _)| *event_type).collect();
        assert!(event_types.contains(&"operator_subject"));
        assert!(event_types.contains(&"active_subject_after_routing"));
        assert!(event_types.contains(&"verification_result"));
        assert!(event_types.contains(&"focus_slice_relevance_score"));
        assert!(event_types.contains(&"subject_hijack_prevented"));
        assert!(event_types.contains(&"subject_hijack_occurred"));

        let hijack_prevented_payload = payloads
            .iter()
            .find(|(event_type, _)| *event_type == "subject_hijack_prevented")
            .map(|(_, payload)| payload)
            .expect("subject_hijack_prevented payload");
        assert_eq!(
            hijack_prevented_payload
                .get("subject_hijack_prevented")
                .and_then(Value::as_bool),
            Some(true)
        );

        let hijack_occurred_payload = payloads
            .iter()
            .find(|(event_type, _)| *event_type == "subject_hijack_occurred")
            .map(|(_, payload)| payload)
            .expect("subject_hijack_occurred payload");
        assert_eq!(
            hijack_occurred_payload
                .get("subject_hijack_occurred")
                .and_then(Value::as_bool),
            Some(false)
        );

        let verification_payload = payloads
            .iter()
            .find(|(event_type, _)| *event_type == "verification_result")
            .map(|(_, payload)| payload)
            .expect("verification payload");
        assert_eq!(
            verification_payload
                .get("verification_status")
                .and_then(Value::as_str),
            Some("approved")
        );
        assert_eq!(
            verification_payload
                .get("certificate_id")
                .and_then(Value::as_str),
            Some("clcert-test")
        );
        assert_eq!(
            verification_payload
                .get("replay_comparative_improvement_pairs")
                .and_then(Value::as_u64),
            Some(3)
        );
        assert_eq!(
            verification_payload
                .get("replay_current_task_pair_observed")
                .and_then(Value::as_bool),
            Some(true)
        );
        assert_eq!(
            verification_payload
                .get("replay_current_task_pair_id")
                .and_then(Value::as_str),
            Some("task-run-7")
        );
    }

    #[test]
    fn secondary_closure_trace_payloads_mark_blocked_transition_for_rejections() {
        let task = sample_spec_task();
        let payloads = Daemon::secondary_closure_trace_payloads(
            &task,
            &WorkLoopDecisionContext::default(),
            &[],
            &[],
            "rejected",
            Some("insufficient evidence"),
            "analysis only",
            None,
            None,
        );

        let terminal = payloads
            .iter()
            .find(|(event_type, _)| *event_type == "blockers_failures_emitted")
            .map(|(_, payload)| payload)
            .expect("blocked terminal payload");
        assert_eq!(
            terminal.get("transition").and_then(Value::as_str),
            Some("close_blocked")
        );
    }
}
