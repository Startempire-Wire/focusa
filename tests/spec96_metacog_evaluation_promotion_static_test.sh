#!/bin/bash
set -euo pipefail
ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
META="${ROOT_DIR}/crates/focusa-api/src/routes/metacognition.rs"

if rg -n 'struct EvaluationRecord|evaluations: Vec<EvaluationRecord>|metacog_record_path\(&state, "evaluations"|load_evaluation_records_from_disk' "$META" >/dev/null; then
  echo "✓ PASS: metacognition evaluations persist as first-class records"
else
  echo "✗ FAIL: metacognition evaluations are not persisted as records" >&2
  exit 1
fi

evaluate=$(sed -n '/^async fn evaluate(/,/^}/p' "$META")
if ! grep -Fq 'observations::assess(&body.observed_metrics)' <<<"$evaluate" ||
    ! grep -Fq '"promoted_capture_id": null' <<<"$evaluate" ||
    grep -Eq 'append_capture_index_entry|\.captures\.push|capture_learning_signal|kind: "promoted_learning"|promotion_score\(' <<<"$evaluate"; then
  echo "✗ FAIL: narrative evaluations must not promote observations into retrieval memory" >&2
  exit 1
fi
echo "✓ PASS: narrative evaluations are separate from promotion"

if rg -n '"evaluation_memory"|"evaluations_recorded"|"promoted_evaluations"' "$META" >/dev/null; then
  echo "✓ PASS: metacognition status exposes evaluation memory counters"
else
  echo "✗ FAIL: metacognition status omits evaluation memory counters" >&2
  exit 1
fi

echo "SPEC96 Metacog evaluation promotion static test: PASS"
