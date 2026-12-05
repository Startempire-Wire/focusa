//! Bounded single-writer persistence actor for daemon/API state snapshots.
//!
//! SQLite serialization and filesystem writes never run on Tokio core workers.
//! Ordinary writes coalesce to the latest state while preserving every event-log
//! entry; checkpoint writes receive an acknowledgement only after durable commit.

use crate::remote_workspace::RemoteGenesisFence;
use crate::runtime::persistence_sqlite::SqlitePersistence;
use crate::types::{EventLogEntry, FocusaState};
use serde::Serialize;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;
use tokio::sync::{mpsc, oneshot};

const PERSISTENCE_QUEUE_CAPACITY: usize = 64;
const ORDINARY_EVENTS_PER_SNAPSHOT: usize = 32;

#[derive(Default)]
pub struct PersistenceActorMetrics {
    queue_depth: AtomicU64,
    queue_depth_max: AtomicU64,
    batches_total: AtomicU64,
    requests_coalesced_total: AtomicU64,
    failures_total: AtomicU64,
    last_write_failed: AtomicBool,
    saturation_total: AtomicU64,
    last_write_duration_ms: AtomicU64,
    max_write_duration_ms: AtomicU64,
    snapshot_bytes: AtomicU64,
    database_bytes: AtomicU64,
    wal_bytes: AtomicU64,
}

#[derive(Clone, Debug, Serialize)]
pub struct PersistenceActorMetricsSnapshot {
    pub queue_depth: u64,
    pub queue_depth_max: u64,
    pub batches_total: u64,
    pub requests_coalesced_total: u64,
    pub failures_total: u64,
    /// Whether the last completed batch failed; failure history remains cumulative.
    pub last_write_failed: bool,
    pub saturation_total: u64,
    pub last_write_duration_ms: u64,
    pub max_write_duration_ms: u64,
    /// Serialized canonical FocusaState payload bytes.
    pub snapshot_bytes: u64,
    /// Main SQLite file bytes, including tables, indexes, and free pages.
    pub database_bytes: u64,
    pub wal_bytes: u64,
}

impl PersistenceActorMetrics {
    pub fn snapshot(&self) -> PersistenceActorMetricsSnapshot {
        PersistenceActorMetricsSnapshot {
            queue_depth: self.queue_depth.load(Ordering::Acquire),
            queue_depth_max: self.queue_depth_max.load(Ordering::Acquire),
            batches_total: self.batches_total.load(Ordering::Acquire),
            requests_coalesced_total: self.requests_coalesced_total.load(Ordering::Acquire),
            failures_total: self.failures_total.load(Ordering::Acquire),
            last_write_failed: self.last_write_failed.load(Ordering::Acquire),
            saturation_total: self.saturation_total.load(Ordering::Acquire),
            last_write_duration_ms: self.last_write_duration_ms.load(Ordering::Acquire),
            max_write_duration_ms: self.max_write_duration_ms.load(Ordering::Acquire),
            snapshot_bytes: self.snapshot_bytes.load(Ordering::Acquire),
            database_bytes: self.database_bytes.load(Ordering::Acquire),
            wal_bytes: self.wal_bytes.load(Ordering::Acquire),
        }
    }
}

struct PersistenceRequest {
    events: Vec<EventLogEntry>,
    state: Option<FocusaState>,
    checkpoint: bool,
    remote_genesis: Option<Box<RemoteGenesisFence>>,
    acknowledge: Option<oneshot::Sender<Result<(), String>>>,
}

#[derive(Clone)]
pub struct PersistenceActor {
    tx: mpsc::Sender<PersistenceRequest>,
    metrics: Arc<PersistenceActorMetrics>,
}

impl PersistenceActor {
    pub fn start(persistence: SqlitePersistence) -> Self {
        let (tx, mut rx) = mpsc::channel::<PersistenceRequest>(PERSISTENCE_QUEUE_CAPACITY);
        let metrics = Arc::new(PersistenceActorMetrics::default());
        let actor_metrics = metrics.clone();

        tokio::spawn(async move {
            let mut ordinary_events_since_snapshot = 0usize;
            let mut deferred = None;
            loop {
                let Some(mut first) = (match deferred.take() {
                    Some(next) => Some(next),
                    None => rx.recv().await,
                }) else {
                    break;
                };
                actor_metrics.queue_depth.fetch_sub(1, Ordering::AcqRel);
                let remote_genesis = first.remote_genesis.take();
                let mut requests = vec![first];
                if remote_genesis.is_none() {
                    while let Ok(next) = rx.try_recv() {
                        // A rejected fence must never discard unrelated queued writes.
                        if next.remote_genesis.is_some() {
                            deferred = Some(next);
                            break;
                        }
                        actor_metrics.queue_depth.fetch_sub(1, Ordering::AcqRel);
                        requests.push(next);
                    }
                }
                actor_metrics
                    .requests_coalesced_total
                    .fetch_add(requests.len().saturating_sub(1) as u64, Ordering::AcqRel);

                let checkpoint_requested = requests.iter().any(|request| request.checkpoint);
                let state_without_event = requests
                    .iter()
                    .any(|request| request.state.is_some() && request.events.is_empty());
                let event_count = requests.iter().map(|request| request.events.len()).sum();
                let snapshot_due = checkpoint_requested
                    || state_without_event
                    || ordinary_events_since_snapshot.saturating_add(event_count)
                        >= ORDINARY_EVENTS_PER_SNAPSHOT;
                let mut events = Vec::new();
                for request in &mut requests {
                    events.append(&mut request.events);
                }
                // Coalescing owns every queued state. Move the newest one only
                // when a bounded checkpoint is due; ordinary event-only batches
                // remain restart-safe through the durable replay cursor.
                let latest_state = snapshot_due
                    .then(|| {
                        requests
                            .iter_mut()
                            .rev()
                            .find_map(|request| request.state.take())
                    })
                    .flatten();
                let snapshot_written = latest_state.is_some();
                let persistence_for_write = persistence.clone();
                let started = Instant::now();
                let result = tokio::task::spawn_blocking(move || {
                    std::thread::Builder::new()
                        .name("focusa-persistence-writer".into())
                        .stack_size(32 * 1024 * 1024)
                        .spawn(move || -> anyhow::Result<(Option<u64>, u64, u64)> {
                            // Preserve every reducer event in one SQLite transaction. A
                            // snapshot is written only at the bounded checkpoint cadence;
                            // its cursor then makes any earlier durable tail replayable.
                            if let Some(fence) = remote_genesis {
                                let snapshot = latest_state.as_ref().ok_or_else(|| {
                                    anyhow::anyhow!("remote Genesis checkpoint requires a snapshot")
                                })?;
                                persistence_for_write
                                    .persist_remote_genesis_checkpoint(&events, snapshot, &fence)?;
                            } else if let Some(snapshot) = latest_state.as_ref() {
                                // Keep the event log, snapshot and replay cursor in one commit.
                                persistence_for_write
                                    .persist_event_batch_and_state(&events, snapshot)?;
                            } else {
                                persistence_for_write.append_event_batch(&events)?;
                            }
                            // A failed sample after commit cannot change the acknowledgement.
                            // Keep the last successful sample if observation fails.
                            let snapshot_bytes = match persistence_for_write.snapshot_payload_bytes() {
                                Ok(bytes) => Some(bytes),
                                Err(error) => {
                                    tracing::warn!(%error, "could not sample persisted snapshot size");
                                    None
                                }
                            };
                            let database_bytes = std::fs::metadata(
                                persistence_for_write.data_dir.join("focusa.sqlite"),
                            )
                            .map(|metadata| metadata.len())
                            .unwrap_or(0);
                            let wal_bytes = std::fs::metadata(
                                persistence_for_write.data_dir.join("focusa.sqlite-wal"),
                            )
                            .map(|metadata| metadata.len())
                            .unwrap_or(0);
                            Ok((snapshot_bytes, database_bytes, wal_bytes))
                        })
                        .map_err(|error| anyhow::anyhow!("start persistence writer: {error}"))?
                        .join()
                        .map_err(|_| anyhow::anyhow!("persistence writer panicked"))?
                })
                .await
                .map_err(|error| anyhow::anyhow!("persistence coordinator join failed: {error}"))
                .and_then(|result| result);

                let duration_ms = started.elapsed().as_millis() as u64;
                actor_metrics
                    .last_write_duration_ms
                    .store(duration_ms, Ordering::Release);
                actor_metrics
                    .max_write_duration_ms
                    .fetch_max(duration_ms, Ordering::AcqRel);
                if let Ok((snapshot_bytes, database_bytes, wal_bytes)) = &result {
                    if let Some(bytes) = snapshot_bytes {
                        actor_metrics
                            .snapshot_bytes
                            .store(*bytes, Ordering::Release);
                    }
                    actor_metrics
                        .database_bytes
                        .store(*database_bytes, Ordering::Release);
                    actor_metrics.wal_bytes.store(*wal_bytes, Ordering::Release);
                } else {
                    actor_metrics.failures_total.fetch_add(1, Ordering::AcqRel);
                }
                actor_metrics
                    .last_write_failed
                    .store(result.is_err(), Ordering::Release);
                actor_metrics.batches_total.fetch_add(1, Ordering::AcqRel);
                if result.is_ok() {
                    if snapshot_written {
                        ordinary_events_since_snapshot = 0;
                    } else {
                        ordinary_events_since_snapshot =
                            ordinary_events_since_snapshot.saturating_add(event_count);
                    }
                }
                let acknowledgement = result.map(|_| ()).map_err(|error| error.to_string());
                for request in requests {
                    if let Some(sender) = request.acknowledge {
                        let _ = sender.send(acknowledgement.clone());
                    }
                }
            }
        });

        Self { tx, metrics }
    }

    pub fn metrics(&self) -> PersistenceActorMetricsSnapshot {
        self.metrics.snapshot()
    }

    async fn enqueue(
        &self,
        events: Vec<EventLogEntry>,
        state: Option<FocusaState>,
        acknowledge: bool,
        remote_genesis: Option<Box<RemoteGenesisFence>>,
    ) -> anyhow::Result<()> {
        let (acknowledge_tx, acknowledge_rx) = if acknowledge {
            let (tx, rx) = oneshot::channel();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        let depth = self.metrics.queue_depth.fetch_add(1, Ordering::AcqRel) + 1;
        self.metrics
            .queue_depth_max
            .fetch_max(depth, Ordering::AcqRel);
        if depth >= PERSISTENCE_QUEUE_CAPACITY as u64 {
            self.metrics.saturation_total.fetch_add(1, Ordering::AcqRel);
        }
        if let Err(error) = self
            .tx
            .send(PersistenceRequest {
                events,
                state,
                checkpoint: acknowledge,
                remote_genesis,
                acknowledge: acknowledge_tx,
            })
            .await
        {
            self.metrics.queue_depth.fetch_sub(1, Ordering::AcqRel);
            return Err(anyhow::anyhow!("persistence actor unavailable: {error}"));
        }
        if let Some(receiver) = acknowledge_rx {
            receiver
                .await
                .map_err(|error| anyhow::anyhow!("persistence acknowledgement lost: {error}"))?
                .map_err(anyhow::Error::msg)?;
        }
        Ok(())
    }

    pub async fn persist_ordinary(
        &self,
        events: Vec<EventLogEntry>,
        state: FocusaState,
    ) -> anyhow::Result<()> {
        self.enqueue(events, Some(state), false, None).await
    }

    pub async fn persist_checkpoint(
        &self,
        events: Vec<EventLogEntry>,
        state: FocusaState,
    ) -> anyhow::Result<()> {
        self.enqueue(events, Some(state), true, None).await
    }

    pub async fn persist_remote_genesis_checkpoint(
        &self,
        events: Vec<EventLogEntry>,
        state: FocusaState,
        fence: RemoteGenesisFence,
    ) -> anyhow::Result<()> {
        self.enqueue(events, Some(state), true, Some(Box::new(fence)))
            .await
    }

    pub async fn append_events_checkpoint(&self, events: Vec<EventLogEntry>) -> anyhow::Result<()> {
        self.enqueue(events, None, true, None).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::FocusaConfig;
    use std::time::Duration;
    use uuid::Uuid;

    fn test_persistence() -> (SqlitePersistence, std::path::PathBuf) {
        let root =
            std::env::temp_dir().join(format!("focusa-persistence-actor-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&root).expect("create test data dir");
        let config = FocusaConfig {
            data_dir: root.to_string_lossy().into_owned(),
            ..FocusaConfig::default()
        };
        let persistence = SqlitePersistence::new(&config).expect("create sqlite persistence");
        (persistence, root)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn coalesces_ordinary_snapshots_and_checkpoint_ack_is_restart_durable() {
        let (persistence, root) = test_persistence();
        let actor = PersistenceActor::start(persistence.clone());
        let mut tasks = Vec::new();
        for version in 1..=24_u64 {
            let actor = actor.clone();
            let state = FocusaState {
                version,
                ..FocusaState::default()
            };
            tasks.push(tokio::spawn(async move {
                actor.persist_ordinary(Vec::new(), state).await
            }));
        }
        for task in tasks {
            task.await
                .expect("ordinary task joined")
                .expect("ordinary enqueue");
        }
        let final_state = FocusaState {
            version: 25,
            ..FocusaState::default()
        };
        actor
            .persist_checkpoint(Vec::new(), final_state)
            .await
            .expect("checkpoint acknowledgement");

        let restored = persistence
            .load_state()
            .expect("load state")
            .expect("saved state exists");
        assert_eq!(restored.version, 25);
        let metrics = actor.metrics();
        assert!(metrics.batches_total > 0);
        assert!(metrics.requests_coalesced_total > 0);
        assert_eq!(metrics.failures_total, 0);
        assert!(metrics.snapshot_bytes > 0);
        assert_eq!(
            metrics.snapshot_bytes,
            persistence.snapshot_payload_bytes().unwrap()
        );
        assert!(metrics.database_bytes > metrics.snapshot_bytes);
        assert!(!metrics.last_write_failed);

        // Exercise a real SQLite write denial and recovery on the same actor.
        persistence
            .with_connection_mut(|conn| Ok(conn.pragma_update(None, "query_only", true)?))
            .expect("deny writes in the isolated fixture");
        let failed_state = FocusaState {
            version: 26,
            ..FocusaState::default()
        };
        assert!(
            actor
                .persist_checkpoint(Vec::new(), failed_state)
                .await
                .is_err()
        );
        assert!(actor.metrics().last_write_failed);
        assert_eq!(actor.metrics().failures_total, 1);
        persistence
            .with_connection_mut(|conn| Ok(conn.pragma_update(None, "query_only", false)?))
            .expect("restore fixture writes");
        let recovered_state = FocusaState {
            version: 27,
            ..FocusaState::default()
        };
        actor
            .persist_checkpoint(Vec::new(), recovered_state)
            .await
            .expect("acknowledge recovered write");
        assert!(!actor.metrics().last_write_failed);
        assert_eq!(actor.metrics().failures_total, 1, "retain failure history");
        assert_eq!(persistence.load_state().unwrap().unwrap().version, 27);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn failed_checkpoint_does_not_leave_an_event_for_fresh_readers() {
        let (persistence, root) = test_persistence();
        persistence.save_state(&FocusaState::default()).unwrap();
        persistence
            .with_connection_mut(|conn| {
                Ok(conn.execute_batch(
                    "CREATE TRIGGER reject_snapshot BEFORE UPDATE ON snapshots
                     WHEN NEW.name = 'focusa' BEGIN
                         SELECT RAISE(ABORT, 'injected snapshot failure');
                     END;",
                )?)
            })
            .unwrap();
        let actor = PersistenceActor::start(persistence.clone());
        let event = crate::types::FocusaEvent::IntuitionSignalObserved {
            signal_id: Uuid::now_v7(),
            signal_type: crate::types::SignalKind::Warning,
            severity: "info".into(),
            summary: "fixture checkpoint".into(),
            related_frame_id: None,
        };
        let next = crate::reducer::reduce(FocusaState::default(), event.clone())
            .unwrap()
            .new_state;
        let entry = || {
            crate::types::EventLogEntry::captured(
                event.clone(),
                crate::types::SignalOrigin::Daemon,
                None,
            )
        };
        let error = actor
            .persist_checkpoint(vec![entry()], next.clone())
            .await
            .expect_err("snapshot rejection must fail the whole checkpoint");
        assert!(error.to_string().contains("injected snapshot failure"));

        let reopen = || {
            SqlitePersistence::new(&FocusaConfig {
                data_dir: root.to_string_lossy().into_owned(),
                ..FocusaConfig::default()
            })
            .unwrap()
        };
        let reader = reopen();
        let (saved, cursor) = reader.load_state_with_event_sequence().unwrap().unwrap();
        assert_eq!((saved.version, cursor), (0, 0));
        assert_eq!(reader.latest_durable_event_sequence().unwrap(), 0);
        drop(reader);

        persistence
            .with_connection_mut(|conn| Ok(conn.execute_batch("DROP TRIGGER reject_snapshot")?))
            .unwrap();
        let expected_version = next.version;
        assert!(expected_version > 0);
        actor.persist_checkpoint(vec![entry()], next).await.unwrap();
        let reader = reopen();
        let (saved, cursor) = reader.load_state_with_event_sequence().unwrap().unwrap();
        assert_eq!((saved.version, cursor), (expected_version, 1));
        assert_eq!(reader.latest_durable_event_sequence().unwrap(), 1);
        drop((actor, reader, persistence));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ordinary_events_are_append_only_until_bounded_snapshot() {
        let (persistence, root) = test_persistence();
        persistence
            .save_state(&FocusaState::default())
            .expect("save baseline state");
        let actor = PersistenceActor::start(persistence.clone());
        let mut state = FocusaState::default();

        for index in 0..31 {
            let event = crate::types::FocusaEvent::IntuitionSignalObserved {
                signal_id: Uuid::now_v7(),
                signal_type: crate::types::SignalKind::Warning,
                severity: "info".into(),
                summary: format!("ordinary event {index}"),
                related_frame_id: None,
            };
            state = crate::reducer::reduce(state, event.clone())
                .expect("reduce ordinary event")
                .new_state;
            actor
                .persist_ordinary(
                    vec![crate::types::EventLogEntry::captured(
                        event,
                        crate::types::SignalOrigin::Daemon,
                        None,
                    )],
                    state.clone(),
                )
                .await
                .expect("enqueue ordinary event");
        }
        for _ in 0..100 {
            if persistence
                .latest_durable_event_sequence()
                .expect("read durable sequence")
                == 31
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let (saved, cursor) = persistence
            .load_state_with_event_sequence()
            .expect("load baseline checkpoint")
            .expect("baseline checkpoint exists");
        assert_eq!(saved.version, 0);
        assert_eq!(cursor, 0);

        let event = crate::types::FocusaEvent::IntuitionSignalObserved {
            signal_id: Uuid::now_v7(),
            signal_type: crate::types::SignalKind::Warning,
            severity: "info".into(),
            summary: "ordinary event 31".into(),
            related_frame_id: None,
        };
        state = crate::reducer::reduce(state, event.clone())
            .expect("reduce threshold event")
            .new_state;
        actor
            .persist_ordinary(
                vec![crate::types::EventLogEntry::captured(
                    event,
                    crate::types::SignalOrigin::Daemon,
                    None,
                )],
                state,
            )
            .await
            .expect("enqueue threshold event");
        let mut settled = None;
        for _ in 0..100 {
            let loaded = persistence
                .load_state_with_event_sequence()
                .expect("load bounded checkpoint")
                .expect("bounded checkpoint exists");
            if loaded.0.version == 32 {
                settled = Some(loaded);
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let (saved, cursor) = settled.expect("32nd ordinary event created a checkpoint");
        assert_eq!(saved.version, 32);
        assert_eq!(cursor, 32);
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn large_snapshot_write_does_not_stall_tokio_timer() {
        let (persistence, root) = test_persistence();
        let actor = PersistenceActor::start(persistence);
        let mut state = FocusaState {
            version: 1,
            ..FocusaState::default()
        };
        state
            .anticipated_context
            .extend((0..20_000).map(|index| format!("context-{index}-{}", "x".repeat(128))));

        let write = tokio::spawn({
            let actor = actor.clone();
            async move { actor.persist_checkpoint(Vec::new(), state).await }
        });
        let timer_started = Instant::now();
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(
            timer_started.elapsed() < Duration::from_millis(250),
            "Tokio timer stalled behind SQLite serialization"
        );
        write
            .await
            .expect("write task joined")
            .expect("large checkpoint");
        let _ = std::fs::remove_dir_all(root);
    }
}
