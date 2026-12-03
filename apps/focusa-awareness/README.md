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

Both reviewed releases support `before_prompt_build` and its `{ prependContext }` result. Register exactly one hook: dual registration can inject duplicate context. The change preserves fetching, timeout, scope checks, degraded fallback, and disabled behavior. Compatibility claims cover these reviewed contracts, not every past or future host. Re-run qualification when upgrading OpenClaw.

Non-bundled plugins also require `plugins.entries.focusa-awareness.hooks.allowConversationAccess: true`; enable only for this approved adapter. A configured folder is not verified project/task authority, and a missing continuity identifier must never be invented. Unbound/degraded cards remain advisory.

The package explicitly declares `openclaw.extensions: ["./dist/index.js"]`, matching its `main` entry. Build with Node 24.22.1 or a compatible runtime exposing `node:module.stripTypeScriptTypes`; no Bun installation is needed. Explicit artifact selection avoids falling back to a stale cached `index.ts` module during a same-process hot replacement.

Run `npm test` on a supported Node runtime; this builds and tests the actual declared JavaScript entry point. Fixtures retain release source references and hashes; tests check one recognized registration, one fetch/injection, disabled behavior, missing scope, degraded fetch handling, and the declared artifact path. These isolated tests are not proof of an actual host load or a future release.

For an approved hot deployment, preserve exact source/config preimages with ownership and hashes; change only the necessary hook and permission; use the native plugin reload; then verify the loaded generation and a real prompt preparation. Keep canonical-source and legacy-deployment differences explicit instead of copying unrelated behavior changes. Roll back only the changed files/field and reload again, preserving concurrent config changes. No host package upgrade or full-service restart is implied.

## Capability discovery

Where OpenClaw permits the declared `focusa_capabilities` tool, it searches the configured Focusa service's catalog without sending project, operator or conversation identifiers. It returns at most eight summaries. A search result documents a Focusa capability; it does not grant access or imply that OpenClaw can invoke the listed operation. Timeouts or unavailable catalog responses do not prevent unrelated work. Test package registration with `npm test`; qualify native tool eligibility and execution separately in an authorized OpenClaw conversation on the target version.

OpenClaw can also expose `focusa_reflex_primitives`, the bounded advisory read from [Spec 97](../../docs/97-focusa-reflex-primitives-spec.md). It returns recovery guidance, not a grant or an execution result. A recommended tool may not be available in the current conversation.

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

If `continuityId` is not configured, the card is advisory/unbound. A completed response with no verified Workpoint is not a network failure. When a worktree or binding selector is configured, the hook refuses a canonical response that does not echo the exact selectors. This protects upgrades where an older daemon ignores new inputs. See the [non-Pi usage guide](../../docs/current/NON_PI_AGENT_FOCUSA_USAGE.md#awareness-card-endpoint) for the common read contract.

## Tool-result pass-through expectations

The `/v1/awareness/card` response may include structured status fields and `details.tool_result_v1`-style payloads. OpenClaw adapters should pass these through without flattening away:

- `status`, `failure_class`, `canonical`, `degraded`, `stale`
- `scope.project_root`, `scope.continuity_id`, `scope.scope_status`
- `evidence_refs`, `side_effects`, `next_tools`
- `retry.safe` and `retry.posture`

This aligns the plugin with `docs/current/AGENT_ADAPTER_CONTRACT.md`: UI copy may be concise, but machine-readable scope/authority labels must remain inspectable.

## Natural-stop integration (`before_agent_finalize`)

Compatible release base: OpenClaw `2026.10.7` and `2026.11.3` hook
contracts (`hooks-2026.10.7.json`, `hooks-2026.11.3.json`). Re-qualify
before activating on any other host release.

Scope is the exact trusted identity `agent:verious:main` (exact session-key
match; a disagreeing agentId fails closed). Substring matching is banned:
similarly named sessions never match. If the live host delivers a different
main-session key, the handler fails closed to `continue`; confirm the
delivered ctx during reload proof.

The adapter also registers `before_agent_finalize`, a supported hook name in
the installed OpenClaw 2026.10.7 and 2026.11.3 contracts
(`hooks-2026.10.7.json`, `hooks-2026.11.3.json`). Verified runner semantics
in the installed host:

- `lifecycle-hook-helpers` `runAgentHarnessBeforeAgentFinalizeHook`
  normalizes results: `{action:"finalize"}`, `{action:"revise", retry?}`,
  anything else = `continue`. A single `result.retry` object is accepted.
- A per-instruction budget keyed by `(runId, idempotencyKey)` with
  `maxAttempts: 1` runs once. The plugin's key is fixed per run
  (runId + sessionId only, never message content), so rephrasing the
  final cannot reset the one-revision bound. The host additionally caps
  revisions per turn.
- The host skips the hook when the turn will retry, errored, has no visible
  assistant text, ran tool calls, or yielded. The handler double-guards these.

Handler limits (fail open on any uncertainty):

- Main agent session only (`verious:main`, never `subagent`); all other
  sessions return `{action:"continue"}` untouched.
- Synchronous inspection of the finalize event only. No fetch, no timer, no
  deferred or background effect; the returned decision is the only effect.
- No logging on this path, so no message content or private life data can
  leak into logs.
- Hold signals (pause/stop/cancel, approval waits, errors, resource limits)
  always return `continue`, as does yield/pause phrasing. An actual
  sessions_yield (end_turn) bypasses this hook by host design and is not
  claimed as covered. A wait stated as the SOLE dependency
  ("can't proceed until …", "will resume when …") preserves the exact
  wait. A wait named alongside other pending work does not suppress the
  portfolio check: the revision instruction directs the agent to ground in
  the trusted turn context (transcript, tool results, prior steps), never
  to infer permission from the final answer's wording.
  A finished child slice or a wait on one slice is not a portfolio-wide
  blocker: the revision instruction tells the agent to consult existing
  life/business portfolio evidence and owner priorities, rank changed needs,
  and take the single next independent authorized step if one exists —
  otherwise preserve the exact wait. Needs language (Maslow-style) is only
  a ranking lens, never authority for new work.
- The pending-work detector is a text heuristic over the final answer
  itself and cannot verify authorization from inside the hook, so it fires
  only when the final text explicitly narrates its own unfinished task and
  claims no completion. Anything ambiguous returns `continue`.

Acceptance (`node build.mjs && node --test compat.test.mjs`): unfinished
narration on the main session revises once with a stable per-run key;
ordinary completion, pending approval, explicit cancel, true sole-dependency
waits, yield phrasing, non-main lookalike sessions, subagent scope, errors,
empty finals, idle chatter, and malformed input all continue. A finished
child slice named alongside new pending work revises (portfolio check
decides); completion words alone never trigger. These isolated tests are
not proof of a live host load.

Supported rollback (no host restart): redeploy the prior `dist/index.js`
artifact for this plugin (the pre-change build on the PR base) through the
native plugin reload, preserving concurrent config changes; then verify a
real prompt preparation shows the previous behavior. If the reload itself
misbehaves, remove the `before_agent_finalize` registration only and
reload again — the `before_prompt_build` path is untouched.

## Known gap: explicit yield bypasses this hook

Voluntarily yielding (end_turn) immediately after a parallel delegation —
even when independent work is available — bypasses `before_agent_finalize`
by host design: the runner's yield check runs before hook dispatch, so the
handler never executes and no revision is possible on this path. This is a
distinct path from a natural final, not a defect in the handler above, and
narrowing the hook cannot cover it without suppressing legitimate waits.
Covering the yield path needs its own mechanism (e.g. delegation-time
guidance to keep one independent step inline instead of yielding with work
remaining) and is out of scope for this change. No timer or wait
suppression is added here.

## Degraded fallback

If the daemon is unreachable, the plugin injects a degraded fallback card. The fallback includes configured `project_root` and `continuity_id` but must be treated as `cognition_degraded=true`; fetch a canonical Workpoint resume before risky continuation.
