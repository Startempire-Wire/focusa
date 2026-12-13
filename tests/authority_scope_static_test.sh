#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
AUTH="$ROOT_DIR/docs/current/AUTHORITY_MODEL.md"
SPEC="$ROOT_DIR/docs/106-focusa-vision-tightening-spec.md"
CTX="$ROOT_DIR/crates/focusa-api/src/routes/context_cognition.rs"
WORKPOINT="$ROOT_DIR/crates/focusa-api/src/routes/workpoint.rs"
TRAJECTORY="$ROOT_DIR/crates/focusa-api/src/routes/trajectory.rs"
PROJECT="$ROOT_DIR/crates/focusa-api/src/routes/project.rs"
WORK_LOOP="$ROOT_DIR/crates/focusa-api/src/routes/work_loop.rs"
PI_STATE="$ROOT_DIR/apps/pi-extension/src/state.ts"
PI_SESSION="$ROOT_DIR/apps/pi-extension/src/session.ts"
PI_TOOLS="$ROOT_DIR/apps/pi-extension/src/tools.ts"
PI_CLASSIFICATION="$ROOT_DIR/apps/pi-extension/src/session-classification.ts"
CORE_BINDING="$ROOT_DIR/crates/focusa-core/src/working_subpath.rs"
CLI_PROJECT="$ROOT_DIR/crates/focusa-cli/src/commands/project.rs"

fail(){ echo "✗ FAIL: $*" >&2; exit 1; }
pass(){ echo "✓ PASS: $*"; }

for dimension in ScopeRef/ProjectRootKey WorkstreamId ContinuityId AttachmentKey; do
  rg -n -F "$dimension" "$AUTH" >/dev/null || fail "Authority Model missing exact binding dimension: $dimension"
done
rg -n -F 'project_root + continuity_id alone are insufficient' "$AUTH" >/dev/null || fail "Authority Model missing incomplete-binding rejection"
rg -n -F 'No canonical read/write without verified project_root + continuity_id' "$SPEC" >/dev/null || fail "Spec106 missing minimum scope invariant"
pass "authority docs preserve minimum scope and current multidimensional binding invariant"

for file in "$CTX" "$WORKPOINT" "$TRAJECTORY" "$PROJECT"; do
  rg -n 'project_root' "$file" >/dev/null || fail "$file missing project_root handling"
  rg -n 'continuity_id' "$file" >/dev/null || fail "$file missing continuity_id handling"
done
rg -n 'writer_claim_key_from_state|project:.*workstream:.*work_item:|work_loop_scope_root' "$WORK_LOOP" >/dev/null \
  || fail "$WORK_LOOP missing scoped writer partition"
pass "canonical routes expose project_root+continuity_id; Work-loop exposes scoped writer partition"

for needle in \
  'missing_continuity_id' \
  'canonical Workpoint/Trajectory selection requires verified project_root + continuity_id' \
  'r.continuity_id.as_deref() == continuity_id.as_deref()' \
  'super::trajectory::active_persisted_trajectory('; do
  rg -n -F "$needle" "$CTX" >/dev/null || fail "Context Cognition exact-scope guard missing $needle"
done
for needle in \
  'trajectory_record_matches_scope(record, &expected_project_root, &expected_continuity_id)' \
  'record_has_verified_project_anchor(record, project_root)' \
  'record.continuity_id.as_deref() == Some(continuity_id)' \
  '&& record.canonical'; do
  rg -n -F "$needle" "$TRAJECTORY" >/dev/null || fail "Shared trajectory selector missing $needle"
done
pass "Context Cognition exact-scope guards present"

rg -n 'isWorkpointPacketScopedToCurrentSession|currentContinuityId|packetContinuityId|projectRootAuthorityFailure|project_root.*continuity_id|continuity_id.*project_root' "$PI_STATE" "$PI_SESSION" >/dev/null \
  || fail "Pi extension missing project_root/continuity scoped packet guard"
pass "Pi extension has scoped packet guard references"

rg -n 'resolve_project_binding_candidates|ProjectBindingDecision|parent_directory_child_scan|multiple equally ranked project roots' "$CORE_BINDING" >/dev/null \
  || fail "core missing ranked worktree/parent-directory binding candidates"
rg -n 'binding_candidates|binding_decision|ambiguous_project_binding' "$PROJECT" >/dev/null \
  || fail "API project identity/verify missing binding candidate projection"
rg -n 'candidate: score=|binding: status=' "$CLI_PROJECT" >/dev/null \
  || fail "CLI project identity missing candidate/ambiguity rendering"
rg -n 'persisted_project_root|binding_decision.*ambiguous|ambiguous_project_binding' "$PI_TOOLS" >/dev/null \
  || fail "Pi focusa_project_identity tool missing resumed binding candidates or ambiguity guard"
rg -n 'sameCanonicalProject|bindingCandidateRoots|resumed_session_worktree_rebound' "$PI_CLASSIFICATION" "$PI_SESSION" >/dev/null \
  || fail "Pi resumed-session classification missing canonical-parent/worktree rebound semantics"
pass "core, API, CLI, Pi tools, and resumed sessions share fail-closed binding candidates"

echo "authority scope static test: PASS"
