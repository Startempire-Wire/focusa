---
name: focusa-project-scope
description: "Use to resolve project identity, linked worktrees, remote workspace bindings, or a Pi launch directory different from the assigned project before adopting saved work."
---

# Focusa Project Scope

Use to resolve project identity, linked worktrees, remote workspace bindings, or a Pi launch directory different from the assigned project before adopting saved work.

## Progressive disclosure

1. Load this core file only when its trigger matches.
2. Read `references/01-focusa-project-scope-runbook.md` only for the selected workflow.
3. Use `focusa_tool_describe` to cold-load exact schemas only for selected tools.
4. Open linked specs/evidence only when a branch requires them.

## Trigger examples

- project switch
- scope conflict
- cross-project handoff
- linked worktree
- launch directory differs from assigned project

## Non-trigger examples

- verified same-root read-only action

## Place in the complete project journey

Follow `docs/agent/02-focusa-cohesive-project-flow.md`: verified binding → Bootstrap when needed → Genesis when needed → linked Ladder/spec/tasks → Workpoint → Prepare/Act/Reconcile/Advance.
Reuse valid state; preserve the accepted goal while refining only affected work. This skill supplies capabilities for that journey, not a separate workflow or authority.

## Available capabilities — select by current condition

- `focusa_project_identity`
- `focusa_project_verify`
- `focusa_active_object_resolve`
- `focusa_workpoint_resume`

This inventory is not a mandatory sequence. Read, preview, mutation, restore and evidence operations have different preconditions; never execute every listed tool merely to finish a skill.

## Operator alignment

- Refresh preferred address, timezone, local time, goals, constraints, desired pace, and canonical operator state before meaningful work or after long gaps.
- Treat cwd as launch location only; missing trajectory or project markers do not imply a new user or new project.
- Use plain language and progressive disclosure; keep packet ids, hierarchy labels, tool routes, and internal recovery mechanics private unless requested.
- Never invent deadlines or urgency; use temporal authority and express forecast uncertainty as a range.
- Measure meaningful tasks in wall-clock operator time: predict delivery, observe actual duration, evaluate the prediction, and retain reusable timing lessons.
- Apply Focusa tools to accomplish the operator's desired outcome within operator constraints, rather than making Focusa mechanics the center of conversation.

## Failure recovery

- `focusa_project_verify`
- `focusa_workpoint_checkpoint`
- `focusa_tool_doctor`

A rejected operation is not a stopped mission. Diagnose its exact cause, select supported in-scope recovery, verify and resume the interrupted action; advance independent admitted work when possible. Pending work requires observation, not duplicate dispatch. Reconcile uncertain effects before replay. Real scope, consent, integrity and budget boundaries remain enforced; never fabricate admission or repeatedly retry unchanged input.

## Routing metadata

- prerequisites: Start with the requested project and working location. Resolve their association without assuming cwd, a prior Workpoint or an existing writer.
- use_instead_when: use the narrower owner in `docs/contracts/65-focusa-skill-ownership-manifest.json`
- next_skills: `focusa-workpoint`, `focusa-evidence-outcomes`, `focusa-metacognition`
- failure_handoff: `focusa-troubleshooting`
- authority_boundary: operator steering leads; daemon and typed Workpoint/Trajectory contracts remain canonical
- workflow: `focusa-project-scope` → `focusa-project-scope` → `focusa-workpoint` → `focusa-evidence-outcomes`
- minimum_contract: `focusa.tool_affordance_catalog.v1`
- source_status: generated core plus hand-authored registry content; no sibling-body injection
- supersession: none

## Done condition

Exact Workstream/continuity/attachment binding is verified through the installed adapter, and current targets resolve in that scope.

Stable evidence or receipt refs must support any completion claim.
