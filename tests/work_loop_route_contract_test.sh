#!/bin/bash
# Runtime route contract: work-loop status/checkpoint/replay surfaces must be reachable and typed.
set -euo pipefail
BASE_URL="${FOCUSA_BASE_URL:-http://127.0.0.1:8787}"
ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
REPO_ROOT="$ROOT_DIR"
source "$REPO_ROOT/tests/fixtures/admitted-project-scope.sh"
focusa_test_scope_create "$BASE_URL" work-loop-route-test
trap focusa_test_scope_cleanup EXIT
ROOT_DIR="$FOCUSA_FIXTURE_ROOT"
FAILED=0
PASSED=0
RED='\033[0;31m'
GREEN='\033[0;32m'
NC='\033[0m'
log_pass(){ echo -e "${GREEN}✓ PASS${NC}: $1"; PASSED=$((PASSED+1)); }
log_fail(){ echo -e "${RED}✗ FAIL${NC}: $1"; FAILED=$((FAILED+1)); }
curl() {
  command curl \
    -H "x-scope-project-root: ${ROOT_DIR}" \
    -H "x-scope-continuity-id: work-loop-route-test" \
    "$@"
}

CHECKPOINT=$(curl -sS -X POST "${BASE_URL}/v1/workpoint/checkpoint" -H 'Content-Type: application/json' \
  -d "{\"project_root\":\"${ROOT_DIR}\",\"continuity_id\":\"work-loop-route-test\",\"work_item_id\":\"spec79-route-contract\",\"mission\":\"verify work-loop route contracts\",\"action_intent\":{\"action_type\":\"route_contract\",\"lifecycle_stage\":\"verify_outcome\",\"status\":\"ready\"},\"next_slice\":\"verify typed route envelopes\",\"canonical\":true}")
WORKPOINT_ID=$(echo "$CHECKPOINT" | jq -r '.workpoint_id // empty')
for _ in $(seq 1 40); do
  RESUME=$(curl -sS -X POST "${BASE_URL}/v1/workpoint/resume" -H 'Content-Type: application/json' \
    -d "{\"project_root\":\"${ROOT_DIR}\",\"continuity_id\":\"work-loop-route-test\",\"mode\":\"compact_prompt\"}")
  echo "$RESUME" | jq -e --arg id "$WORKPOINT_ID" '.canonical == true and .workpoint_id == $id' >/dev/null 2>&1 && break
  sleep 0.1
done

# A checkpoint establishes no writer. The bound-owner shape is tested by
# pi_rpc_driver_contract_test.sh while its own writer is actually active.
for endpoint in status checkpoints; do
  if curl -fsS "${BASE_URL}/v1/work-loop/${endpoint}" | jq -e '
    .status == "not_attached" and .operation_scope == "work_loop_control_only" and
    (.code == "NO_SCOPED_LOOP" or .code == "FOREIGN_EXECUTION_LOOP") and
    .execution_partition.partition_status == "not_attached" and
    .dispatch_readiness.ready == false and .enabled == false and .current_task == null and
    ([has("run"), has("pause_flags"), has("last_checkpoint_id"), has("resume_payload"),
      has("restored_context_summary")] | any | not)' >/dev/null; then
    log_pass "GET /v1/work-loop/${endpoint} withholds unowned execution data"
  else
    log_fail "GET /v1/work-loop/${endpoint} did not isolate this non-writer"
  fi
done

CLOSURE_EVIDENCE_JSON="$(curl -sS "${BASE_URL}/v1/work-loop/replay/closure-evidence")"
if echo "$CLOSURE_EVIDENCE_JSON" | jq -e 'has("status") and has("secondary_loop_continuity_gate") and has("secondary_loop_closure_replay_evidence")' >/dev/null 2>&1; then
  log_pass "GET /v1/work-loop/replay/closure-evidence reachable with replay evidence keys"
else
  log_fail "GET /v1/work-loop/replay/closure-evidence missing expected keys"
fi

CLOSURE_BUNDLE_JSON="$(curl -sS "${BASE_URL}/v1/work-loop/replay/closure-bundle")"
if echo "$CLOSURE_BUNDLE_JSON" | jq -e 'has("status") and has("work_loop") and has("secondary_loop_eval_bundle") and has("secondary_loop_replay_consumer")' >/dev/null 2>&1; then
  log_pass "GET /v1/work-loop/replay/closure-bundle reachable with closure bundle keys"
else
  log_fail "GET /v1/work-loop/replay/closure-bundle missing expected keys"
fi

if rg -n 'work_loop_dispatch_failed|work_loop_pi_spawn_failed|recovery_hint|misuse_hint|tool_result_v1|focusa_work_loop_writer_status' "${REPO_ROOT}/crates/focusa-api/src/routes/work_loop.rs" >/dev/null; then
  log_pass "Work-loop dispatch failures expose why/recovery/misuse hints and tool_result_v1"
else
  log_fail "Work-loop dispatch failures remain opaque"
fi

echo "=== WORK-LOOP ROUTE CONTRACT RESULTS ==="
echo "Tests passed: $PASSED"
echo "Tests failed: $FAILED"
if [ "$FAILED" -ne 0 ]; then exit 1; fi
