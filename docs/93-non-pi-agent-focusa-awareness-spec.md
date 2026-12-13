# Spec93 — Non-Pi Agent Focusa Awareness

## Status

Implementation in progress. First runtime slice implemented: `/v1/awareness/card`, `focusa awareness card`, and live proof harness.

## Purpose

Pi now receives Focusa awareness through the runtime Utility Card. Non-Pi agents need equivalent awareness so Focusa is visible to OpenClaw/Wirebot, Claude Code, OpenCode, Letta, and other harnesses.

## Explicit inclusion

This spec explicitly includes the operator's **OpenClaw / oprnclaw Wirebot agent**.

Wirebot/OpenClaw is not an afterthought: it is the primary non-Pi target for Focusa awareness.

## Problem

Focusa is useful only when agents know to use it. Public docs and Pi startup cards are insufficient for non-Pi agents because they may never load Pi extension prompts or skills.

Failure modes:

- Wirebot/OpenClaw reasons without Focusa Workpoint context.
- Wirebot actions produce proof but do not link evidence.
- Risky choices are not predicted/evaluated.
- Focusa outage is invisible and continuity is silently degraded.
- Claude/OpenCode/Letta repeat work because Focusa awareness is not injected at their entrypoints.

## Goals

1. Every non-Pi agent gets a Focusa Utility Card equivalent.
2. OpenClaw/Wirebot can fetch scoped Workpoint resume state.
3. OpenClaw/Wirebot can checkpoint before risky boundaries.
4. OpenClaw/Wirebot can capture/link evidence after proof.
5. OpenClaw/Wirebot can record/evaluate predictions for risky choices.
6. Focusa unavailable state is explicitly reported as degraded cognition.
7. Operator steering remains supreme.

## Non-goals

- Do not make Focusa the durable personal/business knowledge store.
- Do not replace Wiki, Mem0, Letta, Scoreboard, or workspace files.
- Do not require every non-Pi harness to support Pi tools.
- Do not block direct fallback when Focusa is down; mark degradation instead.

## Architecture

### Awareness card contract

All non-Pi agents receive a compact card with:

- what Focusa is;
- current availability/degraded state;
- current mission/workspace/session scope when known;
- Workpoint resume/checkpoint rule;
- doctor/recovery rule;
- evidence capture/link rule;
- prediction record/evaluate rule;
- operator steering rule.

### OpenClaw/Wirebot primary path

Preferred:

```text
OpenClaw/Wirebot -> Focusa proxy/context injector -> model backend
```

Focusa injects:

1. Focusa Utility Card.
2. Scoped Workpoint resume packet.
3. Minimal Focus State slice.
4. Degraded-state warning when Focusa surfaces are unavailable.

### OpenClaw/Wirebot fallback path

If proxy injection is unavailable, an OpenClaw gateway plugin performs:

1. `GET /v1/health`.
2. `POST /v1/workpoint/resume` scoped with `adapter_id=openclaw`, `workspace_id=wirebot`, `agent_id=wirebot`.
3. Optional `GET /v1/doctor` for recovery state.
4. Prompt insertion.
5. Event hooks for evidence/prediction.

### Generic non-Pi path

Harnesses without plugin support use CLI wrapper snippets:

```bash
focusa doctor --json
focusa workpoint resume --json
focusa workpoint checkpoint --json
focusa predict record ... --json
focusa predict evaluate ... --json
```

## API needs

Existing surfaces are enough for first pass:

- `/v1/health`
- `/v1/doctor`
- `/v1/workpoint/resume`
- `/v1/workpoint/checkpoint`
- `/v1/workpoint/evidence/link`
- `/v1/evidence/capture` if exposed through current evidence route family
- `/v1/predictions`
- `/v1/predictions/{prediction_id}/evaluate`
- `/v1/predictions/stats`

Potential follow-up endpoint:

```text
GET /v1/awareness/card?adapter_id=openclaw&workspace_id=wirebot&agent_id=wirebot
```

This would serve a pre-rendered Focusa Utility Card for any harness.

## Wirebot-specific state model

Suggested scope envelope:

```json
{
  "adapter_id": "openclaw",
  "workspace_id": "wirebot",
  "agent_id": "wirebot",
  "operator_id": "verious.smith",
  "project_root": "/data/wirebot/users/verious",
  "session_id": "<openclaw-session-id>"
}
```

Rules:

- Scope-bound Workpoint packets must not cross Wirebot user/workspace/session boundaries.
- If Focusa state is stale or mismatched, demote packet and use latest operator turn plus Wiki/Mem0/Letta context.
- Durable discoveries promote to Wiki/Mem0/Letta/workspace; Focusa keeps bounded active cognition and proof links.

## Validation

Add:

```bash
node scripts/validate-non-pi-agent-awareness.mjs
```

The guard must verify:

- docs mention OpenClaw/Wirebot explicitly;
- awareness card content includes doctor, Workpoint, evidence, prediction, degraded fallback, operator steering;
- integration docs link to this spec;
- if an awareness-card endpoint is implemented, route inventory and live proof include it.

## Acceptance criteria

- OpenClaw/Wirebot has a documented Focusa awareness path.
- Non-Pi awareness docs are linked from README and docs index.
- A validation guard prevents removal of OpenClaw/Wirebot awareness language.
- Future implementation can add `/v1/awareness/card` without changing the contract.

## First implementation slice

1. Publish this spec.
2. Publish `docs/current/NON_PI_AGENT_FOCUSA_USAGE.md`.
3. Add docs links.
4. Add `scripts/validate-non-pi-agent-awareness.mjs`.
5. Implemented local OpenClaw plugin skeleton at `apps/focusa-awareness`; production config is enabled and activation requires an operator-approved gateway restart.
6. Later: live end-to-end OpenClaw turn proof after restart.

## OpenClaw plugin integration closure — 2026-12-12 (proposed)

This clarifies the earlier skeleton and extends [Focusa #709](https://github.com/Startempire-Wire/focusa/issues/709), not a new adapter or a replacement for [#122](https://github.com/Startempire-Wire/focusa/issues/122). Current inspected [manifest](../apps/focusa-awareness/openclaw.plugin.json) and [implementation](../apps/focusa-awareness/index.ts) use before_prompt_build and declare only focusa_capabilities and focusa_reflex_primitives. These are advisory bounded catalog/reflex reads. The fallback card can recommend recording/evaluating predictions but recommendation is not callable prediction/metacognition authority. The plugin's [README](../apps/focusa-awareness/README.md) documents hook fixtures for OpenClaw 2026.10.7 and 2026.11.3; the [separately observed prototype component baseline](https://github.com/verioussmith/wirebot-workspace/blob/proposal/wirebot-master-task-list/docs/_sync/PROTOTYPE_COMPONENTS.md) records 2026.12.4 and focusa-awareness 0.9.14-dev, not a verified match to source or a full live cognitive path.

Extend the existing adapter's bounded, generated/derived tool contracts per #709; discover exact supported daemon operations and transport before binding. Cover applicable temporal 137, prediction 138/138B (commit, update, resolve/evaluate, uncertainty and qualified learning), metacognition 78/80, Radar 183, intuition, reflex 97 and scoped Workpoint/Evidence/Receipt/diagnostic operations. Preserve read-only non-project operation when permitted, exact verified principal/workstream/attachment/current grants for dependent writes, and normal OpenClaw conversation without Pi bootstrap. Do not infer tool eligibility from catalog or inject instructions implying unavailable tools. Reuse current adapter lifecycle and supported typed hook, test actual 2026.12.4 host before claiming compatibility; retain degraded advisory fallback and independently safe work. Do not create a second Focusa adapter, universal unrestricted proxy, extra cognition store or mandatory project for ordinary conversation.

Cross-product reciprocal acceptance (SOVOS docs03 §12.6/IR13, Core #79/#144): sensor or user concern/uncertainty -> authorized Focusa inquiry/forecast -> native eligible decision/operation -> independently verified outcome -> Focusa resolution/calibration and metacognition -> qualified memory/learning -> changed later observation/decision. Preserve immutable scope, revisions, evidence independence, frozen information set and actual intervention, authority and outcome references; no unknown-as-absence or counterfactual-as-observed. Explicitly test wrong-scope, unavailable/denied, corrected input, replay, native host reload, actual tool dispatch and genuine later choice. Matched directional cuts, common input, copy-only, delayed/duplicate, compromised-source and provider loss controls prove causal contribution, not mere plugin loading or prompt injection; no Phi claim. Keep negative results and preserve native voice interruption, budgets, privacy and existing authority. Apply only through current owners and supported ops. No deployed implementation or verified live closure claimed.
