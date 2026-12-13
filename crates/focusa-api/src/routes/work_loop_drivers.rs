//! Driver ownership is a runtime resource, not a second source of Work Loop state.
use super::{WorkLoopScope, validate_writer_for_key, writer_claim_key_from_scope};
use crate::server::{AppState, PiRpcSession, WriterLease};
use focusa_core::scoped_state::WorkstreamKey;
use focusa_core::types::{FocusaState, WorkpointId};
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
};
use tokio::sync::Mutex;

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(crate) struct DriverBinding {
    pub(crate) scope: WorkstreamKey,
    pub(crate) claim_key: String,
    pub(super) workpoint_id: WorkpointId,
    pub(super) work_item_id: String,
}

impl DriverBinding {
    pub(crate) fn resolve(state: &FocusaState, scope: &WorkstreamKey) -> Option<Self> {
        scope.validate().ok()?;
        let claim_key = writer_claim_key_from_scope(&WorkLoopScope(scope.clone()), state);
        if claim_key.starts_with("blocked:") {
            return None;
        }
        Some(Self {
            scope: scope.clone(),
            claim_key,
            workpoint_id: state.work_loop.execution_workpoint_id?,
            work_item_id: state.work_loop.execution_work_item_id.clone()?,
        })
    }

    pub(crate) fn matches(&self, state: &FocusaState) -> bool {
        Self::resolve(state, &self.scope).as_ref() == Some(self)
    }

    pub(crate) async fn current(&self, state: &AppState, lease: &WriterLease) -> bool {
        if !self.matches(&*state.focusa.read().await) {
            return false;
        }
        let claims = state.writer_claims.read().await;
        validate_writer_for_key(
            &claims,
            &self.claim_key,
            &lease.writer_id,
            lease.fencing_token,
            chrono::Utc::now(),
        )
        .is_ok()
    }
}

// The stdout reader holds a strong reference for the lifetime of its child.
// The index itself must not retain completed processes or grow with each task.
type Slot = Mutex<Option<PiRpcSession>>;
#[derive(Default)]
pub(crate) struct DriverSlots(Mutex<HashMap<DriverBinding, Weak<Slot>>>);

impl DriverSlots {
    pub(crate) async fn slot(&self, binding: &DriverBinding) -> Arc<Slot> {
        let mut slots = self.0.lock().await;
        if let Some(existing) = slots.get(binding).and_then(Weak::upgrade) {
            return existing;
        }
        slots.retain(|_, slot| slot.strong_count() > 0);
        let slot = Arc::new(Mutex::new(None));
        slots.insert(binding.clone(), Arc::downgrade(&slot));
        slot
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use focusa_core::scoped_state::ScopeRef;

    #[tokio::test]
    async fn driver_custody_is_independent_and_released_after_last_owner() {
        let root =
            ScopeRef::project("project:scope", "/repo/scope", "scope", "sha256:scope").unwrap();
        let a = DriverBinding {
            scope: WorkstreamKey::new(root.clone(), "a").unwrap(),
            claim_key: "same".into(),
            workpoint_id: WorkpointId::now_v7(),
            work_item_id: "task".into(),
        };
        let b = DriverBinding {
            scope: WorkstreamKey::new(root, "b").unwrap(),
            ..a.clone()
        };
        let replacement = DriverBinding {
            workpoint_id: WorkpointId::now_v7(),
            ..a.clone()
        };
        let slots = DriverSlots::default();
        let first = slots.slot(&a).await;
        let guard = first.lock().await;
        assert!(Arc::ptr_eq(&first, &slots.slot(&a).await));
        assert!(slots.slot(&b).await.try_lock().is_ok());
        assert!(slots.slot(&replacement).await.try_lock().is_ok());
        drop(guard);
        drop(first);
        let _hold = slots.slot(&b).await;
        assert_eq!(slots.0.lock().await.len(), 1);
    }
}
