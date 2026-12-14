# Focusa Awareness Plugin

Standalone OpenClaw-compatible plugin that injects a Focusa Utility Card through the public `before_prompt_build` hook.

## Build

```bash
cd apps/focusa-awareness
npm run check
npm run build
```

The plugin intentionally declares a minimal local host API interface instead of importing `openclaw/plugin-sdk`; this keeps the package buildable in this repository while preserving the expected runtime hook shape.

## Hook compatibility and regression history

The November 2026 repair replaces `before_agent_start`, an unrecognized typed hook in both OpenClaw 2026.10.7 and 2026.11.3. This is a pre-existing adapter defect, not a new incompatibility introduced by upgrading. Hosts can report the plugin loaded while ignoring its obsolete hook.

Both reviewed releases support `before_prompt_build` and its `{ prependContext }` result. Register exactly one prompt hook: duplicate prompt registration can inject duplicate context. The change preserves fetching, timeout, scope checks, degraded fallback, and disabled behavior. Compatibility claims cover these reviewed contracts, not every past or future host. Re-run qualification when upgrading OpenClaw.

Non-bundled plugins also require `plugins.entries.focusa-awareness.hooks.allowConversationAccess: true`; enable only for this approved adapter. A configured folder is not verified project/task authority, and a missing continuity identifier must never be invented. Unbound/degraded cards remain advisory.

The package explicitly declares `openclaw.extensions: ["./dist/index.js"]`, matching its `main` entry. Build with Node 24.22.1 or a compatible runtime exposing `node:module.stripTypeScriptTypes`; no Bun installation is needed. Explicit artifact selection avoids falling back to a stale cached `index.ts` module during a same-process hot replacement.

Run `npm test` on a supported Node runtime; this builds and tests the actual declared JavaScript entry point. Fixtures retain release source references and hashes; tests check one recognized registration, a shared-deadline identity and card pair with a single injection, disabled behavior, missing scope, degraded fetch handling, and the declared artifact path. These isolated tests are not proof of an actual host load or a future release.

For an approved hot deployment, preserve exact source/config preimages with ownership and hashes; change only the necessary hook and permission; use the native plugin reload; then verify the loaded generation and a real prompt preparation. Keep canonical-source and legacy-deployment differences explicit instead of copying unrelated behavior changes. Roll back only the changed files/field and reload again, preserving concurrent config changes. No host package upgrade or full-service restart is implied.

Before displaying any server-rendered card, check project identity for the same native session and exact configured root. When a remote binding is configured it must also attest continuity and working subpath. Require a canonical Workpoint card with the exact session and selectors, including absence of unrequested bindings. If identity fails, do not fetch the card. Never display unqualified server text as a fallback. The local advisory does not confer permission or halt independent work. Identity and card share one timeout. Neither a successful prompt nor a saved Workpoint is proof of attachment.

## Capability discovery

Where OpenClaw permits the declared `focusa_capabilities` tool, it searches the configured Focusa service's catalog without sending project, operator or conversation identifiers. It returns at most eight summaries. A search result documents a Focusa capability; it does not grant access or imply that OpenClaw can invoke the listed operation. Timeouts or unavailable catalog responses do not prevent unrelated work. Test package registration with `npm test`; qualify native tool eligibility and execution separately in an authorized OpenClaw conversation on the target version.

OpenClaw can also expose `focusa_reflex_primitives`, the bounded advisory read from [Spec 97](../../docs/97-focusa-reflex-primitives-spec.md). It returns recovery guidance, not a grant or an execution result. A recommended tool may not be available in the current conversation.

## Scoped Workpoint continuation

`focusa_workpoint_resume` is a callable native tool, using the existing `POST /v1/workpoint/resume` projection. Before continuing a durable task, read its exact saved scope:

```json
{"project_root":"<verified-project-root>","continuity_id":"<existing-continuity>","current_ask":"Continue the already authorized task"}
```

Supply both `project_root` and `continuity_id` together to select another Workstream. Omitting both uses the complete configured pair; supplying only one is rejected. An explicit pair never inherits the configured remote binding or worktree selector. Add the existing `working_subpath_id`, `remote_binding_id`, or exact `workpoint_id` when needed. These values must come from the supported Focusa binding/discovery flow; a folder name or guessed continuity does not create a Workstream. The current daemon request takes root/continuity selectors, not an invented `workstream_id` field.

Each call reads the daemon again. The tool factory obtains `session_id` only from the host's `sessionKey`; no argument accepts caller-authored session identity, and absence is left absent. A new OpenClaw session can therefore read the same durable scope without replacing its continuity. Local linked-worktree selection uses the daemon's existing mapping from top-level `working_subpath_id`; the adapter does not manufacture a `session_identity` envelope.

The actual returned Workpoint must be canonical and match root, continuity, working subpath, remote binding (when selected), and an explicitly requested ID before any mission or next action is exposed. Wrong-ID fallback, foreign replies, and legacy responses without exact qualifiers return `unverified`. Root-only awareness cards receive the same root/continuity check, even when no remote/worktree selector is configured.

The result keeps the native response under `native_result`, including saved-record/current-ask distinctions, task status, staleness, evidence, warnings and recovery tools. Outer `status: completed` means the read completed; it does not complete the saved task. `projection_only: true` and `execution_admission: false` do not grant attachment, writer ownership, a lease, or permission to act. The native endpoint requires `work-loop:read` and may append its existing `WorkpointResumeRendered` telemetry for a local read. HTTP 401/403 returns `denied`, separate from transport `unavailable` and scope `unverified`. Use the existing authenticated adapter transport when required; this plugin adds no plaintext credential or attachment mechanism.

The two new scoped tools use `{contextVersion: 2, create(ctx)}` and the required host `assertInvocationCurrent` guard before reads and before exposing results. They were reviewed against OpenClaw `v2026.12.4`, commit `ba32dcf00fb71074f3e8bac94d14c1cb009430a0`, `src/plugins/tool-types.ts`, `src/plugins/plugin-api.types.ts` and `src/plugins/tool-factory-context.ts`. They require that supported host contract; the older hook fixtures qualify only the existing prompt-hook behavior. A legacy factory may omit the admitted-invocation guard in one-shot or metadata contexts; these tools opt into the required version 2 contract.

Daemon request, scope selection, worktree mapping and response checks were reviewed at Focusa `be40021a7bfdcc2e422306bf23898054d094279c`, `crates/focusa-api/src/routes/workpoint.rs`. Tests execute the built entry with a controlled transport: exact/sibling scopes, session reset, updated evidence/next slice, wrong ID, missing authority qualifiers, permission refusal, cancellation and timeout. They establish adapter behavior; installed tool eligibility, daemon durability, exact attachment and end-to-end task execution still require target-host qualification. The reread test is not an IIT/Phi measurement or proof of the full operational feedback loop. The size check limits the exposed JSON projection after parsing; it is not a streaming response-byte limit.

## Scoped metacognition retrieval

`focusa_metacog_retrieve` calls the existing `POST /v1/metacognition/retrieve` with `current_ask`, up to eight `scope_tags`, `k` from one to eight (default five), and `summary_only: true`. Its root/continuity selection follows the same complete-pair rule as Workpoint resume. Metacognition uses the existing Workstream key; this route does not verify a remote attachment or separately select a working subpath. A configured remote binding without an explicit supported read scope returns `unsupported_binding`.

The paired native route change adds the actual resolved `WorkstreamKey` as `scope` and retains each qualified candidate's stored key. It filters foreign and legacy-unqualified index rows before ID deduplication, so a colliding foreign row cannot replace a valid lesson. Full-record rehydration checks both scope and capture ID; a mismatch returns the qualified index summary with an explicit warning. The response reports excluded rows, full-record mismatches, malformed index rows and disk-read status. A missing index is distinct from an unreadable one; corruption or unreadability yields partial coverage, including when no candidate remains. These are additive response fields for existing clients; the intentionally excluded records remain unqualified instead of being silently assigned to a requested scope.

The tool requires matching outer and per-candidate native scope qualifiers. Old unqualified, mixed, foreign, failed or full-value responses are withheld. Eligible summaries remain **historical advisory candidates**: retrieval does not verify their claims, promote learning, create predictions, attach a writer or authorize effects. Empty `evidence_refs` remain empty. The tool omits storage paths and internal payloads, preserves integrity diagnostics, and reports partial/unknown coverage as degraded. HTTP 401/403 means `denied` under the native `metacognition:read` permission.

Adapter regressions exercise actual tool execution against controlled native-shaped responses. Native Rust regressions exercise the real route/store selection, two scopes, ID collisions, full-record mismatches, missing scope, permission denial, and unreadable/malformed indexes. Run the focused Rust regressions in the approved build environment before promotion; JavaScript adapter tests alone cannot prove daemon behavior. No generic POST proxy or cognitive mutation/promotion tool is added.

## Runtime config

See `openclaw.plugin.json` for supported config fields:

- `focusaUrl` — Focusa daemon URL, default `http://127.0.0.1:8787`.
- `adapterId`, `workspaceId`, `agentId`, `operatorId` — adapter metadata; workspace, agent and operator are optional and have no deployment-specific defaults.
- `projectRoot` — project lookup input passed as `project_root`, not proof of binding.
- `continuityId` — stable logical workstream id passed as `continuity_id`.
- `workingSubpathId` — optional exact worktree selector; omission uses the primary checkout.
- `remoteBindingId` — optional controller-enrolled binding selector, not a credential. Use the existing authenticated controller transport for enrolled remote reads; the plugin does not add or manage administrator credentials.
- `timeoutMs` — awareness request timeout.
- `enabled` — disable injection when false.

## Scope and authority contract

Adapter surfaces must preserve Focusa scope semantics:

1. Pass `project_root` and `continuity_id` whenever known.
2. Treat `project_root + continuity_id` as lookup inputs; exact Workstream and attachment verification remain server-owned.
3. A saved packet is not current action admission. Require daemon authorization for the current operation.
4. Treat injected awareness as advisory, even when it refers to canonical records.
5. Preserve labels such as `canonical`, `advisory`, `degraded`, `stale`, `scope_status`, and `scope_conflict_reason` in any UI or log surface.

If `continuityId` is not configured, the card is advisory/unbound; the resume tool can still use an explicit complete scope pair. A completed response with no verified Workpoint is not a network failure. The hook refuses a canonical response that does not echo the exact root/continuity and any configured worktree/binding selectors. This protects upgrades where an older daemon ignores inputs. See the [non-Pi usage guide](../../docs/current/NON_PI_AGENT_FOCUSA_USAGE.md#awareness-card-endpoint) for the common read contract.

## Tool-result pass-through expectations

The `/v1/awareness/card` response may include structured status fields and `details.tool_result_v1`-style payloads. OpenClaw adapters should pass these through without flattening away:

- `status`, `failure_class`, `canonical`, `degraded`, `stale`
- `scope.project_root`, `scope.continuity_id`, `scope.scope_status`
- `evidence_refs`, `side_effects`, `next_tools`
- `retry.safe` and `retry.posture`

This aligns the plugin with `docs/current/AGENT_ADAPTER_CONTRACT.md`: UI copy may be concise, but machine-readable scope/authority labels must remain inspectable.

## Degraded fallback

If the daemon is unreachable, the plugin injects a degraded fallback card. The fallback includes configured `project_root` and `continuity_id` but must be treated as `cognition_degraded=true`; fetch a canonical Workpoint resume before risky continuation.

