#!/bin/bash
# SPEC-79 turn completion should feed daemon continuation outcome evaluation.
set -euo pipefail
ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
TURN_FILE="${ROOT_DIR}/crates/focusa-api/src/routes/turn.rs"
FAILED=0
PASSED=0
RED='\033[0;31m'
GREEN='\033[0;32m'
NC='\033[0m'
log_pass(){ echo -e "${GREEN}✓ PASS${NC}: $1"; PASSED=$((PASSED+1)); }
log_fail(){ echo -e "${RED}✗ FAIL${NC}: $1"; FAILED=$((FAILED+1)); }
if rg -n 'ObserveContinuousTurnOutcome' "$TURN_FILE" >/dev/null 2>&1; then log_pass "turn_complete wires assistant completion into continuous-turn outcome observation"; else log_fail "turn_complete missing ObserveContinuousTurnOutcome wiring"; fi
# Check the ordered path to observation, not identifiers in other handlers or fixtures.
if python3 - "$TURN_FILE" <<'PY'
from pathlib import Path
import sys

body = Path(sys.argv[1]).read_text(encoding='utf-8').split('async fn turn_complete(', 1)[1].split('\n}', 1)[0]
for guard in (
    'turn_writer(&state, &turn_scope, &headers).await',
    'if let Some((binding, _)) = &writer', 'binding.matches(&focusa)',
    '&& wl.enabled', '&& wl.has_bound_transport()', '&& scope_context.session_id.is_some()',
    '&& wl.transport_session_id == scope_context.session_id',
    '&& wl.transport_adapter.as_deref() != Some("pi-rpc")',
    'wl.current_task', '(task, wl.run.task_run_id)',
    'if let (Some((binding, lease)), Some((task, task_run_id))) = (writer, task)',
    '&& binding.current(&state, &lease).await', 'Action::ObserveContinuousTurnOutcome {', 'task_run_id,',
):
    _, found, body = body.partition(guard)
    if not found:
        raise SystemExit(f'turn_complete missing or misplaced: {guard}')
PY
then log_pass "turn_complete requires an enabled task, current lease and matching non-RPC session"
else log_fail "turn_complete missing work-loop task gating"; fi
echo "=== WORK-LOOP TURN OUTCOME WIRING RESULTS ==="
echo "Tests passed: $PASSED"
echo "Tests failed: $FAILED"
if [ "$FAILED" -ne 0 ]; then exit 1; fi
