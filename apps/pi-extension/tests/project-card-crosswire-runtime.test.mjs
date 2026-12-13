import assert from "node:assert/strict";
import { loadSourceSection } from './helpers/source-section-harness.mjs';
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const tools = readFileSync(
  fileURLToPath(new URL("../src/tools.ts", import.meta.url)),
  "utf8"
);
const project = readFileSync(
  fileURLToPath(new URL("../../../crates/focusa-api/src/routes/project.rs", import.meta.url)),
  "utf8"
);

assert.match(tools, /const displayedLadder = cachedToolTrajectoryLadder\(\{ trajectory: body\.trajectory \}\)/,
  "current-goal display requires exact caller-scoped trajectory data");
assert.doesNotMatch(tools, /hlg=\$\{String\(body\.trajectory\?\.hlt \|\| priorLadder/,
  "historical goals must not become a current-goal fallback");
assert.match(tools, /crosswire\.status \|\|/);
const http = tools.slice(tools.indexOf("  async function focusaFetchDetailed("), tools.indexOf("  function formatWorkLoopBudgetRemaining("));
assert.match(http, /const attachmentKey = currentAttachmentKey\(\)/);
assert.doesNotMatch(http, /getActiveWorkpointPacket|buildProjectWorkstreamKey/,
  "HTTP cannot synthesize a different attachment from cached read data");
assert.doesNotMatch(tools, /priorContinuityCounts|modalPriorContinuity/);
const matches = loadSourceSection('tools.ts', 'function projectCardMatchesCaller(',
  'function formatToolTrajectoryLadderSummary(', {}, 'projectCardMatchesCaller');
const project_root = '/tmp/project-card';
const caller = { session_id: 'a', workstream: { root_scope: { scope_kind: 'project', root_path: project_root }, continuity_id: 'stream-a' } };
const checkout = { id: 'primary', projectRoot: project_root };
const context_scope = { schema: 'focusa.project_card_context_scope.v1', project_root,
  session_id: 'a', continuity_id: 'stream-a', working_subpath_id: 'primary' };
const card = { schema: 'focusa.project_card.v1', project_identity: {project_root}, context_scope };
assert.equal(matches(card, caller, checkout), true);
assert.equal(matches({...card, context_scope: undefined}, caller, checkout), false);
for (const mismatch of [{session_id:'b'}, {continuity_id:'stream-b'}, {working_subpath_id:'alternate'}, {project_root:'/tmp/other'}]) {
  assert.equal(matches({...card, context_scope:{...context_scope,...mismatch}}, caller, checkout), false);
}
for (const field of ['recent_frames','recent_algorithm_outcomes']) {
  const prior_session_context = {[field]: [{project_root,continuity_id:'stream-b'}]};
  assert.equal(matches({...card,prior_session_context}, caller, checkout), false);
}
assert.doesNotMatch(tools, /adoptVerifiedContinuityForCurrentSession\(/,
  "read-only identity/card/trajectory tools cannot activate recovered historical scope");
assert.match(tools, /const continuityRecoveryAdopted = false/);
assert.match(tools, /current_attachment_matches_query: responseMatchesCaller/);
assert.doesNotMatch(
  tools,
  /crosswire=\$\{String\(crosswire\.prediction_feed\?\.elapsed_tokens_waypoints_feed_future_predictions === true \? "ok"/,
  "prediction-feed wiring alone cannot claim crosswire=ok"
);

assert.match(project, /let requested_continuity_id = request_scope\.continuity_id\.as_deref\(\);\s+let trajectory_scope_exact = trajectory_record\.is_some_and\(\|record\| \{\s+record\.project_root\.as_deref\(\) == project_root\s+&& record\.continuity_id\.as_deref\(\) == requested_continuity_id\s+\}\);/,
  "card alignment must match both the requested project and continuity");
assert.match(project, /let crosswire_status\s*=\s*if trajectory_scope_exact/);
assert.match(project, /trajectory_revision_aligned/);
assert.match(project, /"requested_scope": \{"project_root": project_root, "continuity_id": requested_continuity_id\}/);
assert.match(project, /"updated_at": trajectory_updated_at/);
console.log("project card exact-scope crosswire contract passed");
