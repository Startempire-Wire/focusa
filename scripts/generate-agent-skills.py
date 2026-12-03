#!/usr/bin/env python3
"""Generate Spec141 progressive-disclosure skills, runbooks, and coverage proof."""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REGISTRY = ROOT / "config/agent-skills-v2.json"
ROOT_SKILLS = ROOT / ".pi/skills"
PACKAGED_SKILLS = ROOT / "apps/pi-extension/skills"
EVIDENCE_JSON = ROOT / "docs/evidence/141-focusa-skill-runbook-coverage.json"
EVIDENCE_MD = ROOT / "docs/evidence/141-focusa-skill-runbook-coverage.md"


def skill_body(skill: dict) -> str:
    tools = skill["tools"]
    return f'''---
name: {skill["name"]}
description: "{skill["description"]}"
---

# {skill["name"].replace("-", " ").title()}

{skill["description"]}

## Progressive disclosure

1. Load this core file only when its trigger matches.
2. Read `references/01-{skill["name"]}-runbook.md` only for the selected workflow.
3. Use `focusa_tool_describe` to cold-load exact schemas only for selected tools.
4. Open linked specs/evidence only when a branch requires them.

## Trigger examples

{chr(10).join(f"- {item}" for item in skill["triggers"])}

## Non-trigger examples

{chr(10).join(f"- {item}" for item in skill["non_triggers"])}

## Place in the complete project journey

Follow `docs/agent/02-focusa-cohesive-project-flow.md`: verified binding → Bootstrap when needed → Genesis when needed → linked Ladder/spec/tasks → Workpoint → Prepare/Act/Reconcile/Advance.
Reuse valid state; preserve the accepted goal while refining only affected work. This skill supplies capabilities for that journey, not a separate workflow or authority.

## Available capabilities — select by current condition

{chr(10).join(f"- `{tool}`" for tool in tools)}

This inventory is not a mandatory sequence. Read, preview, mutation, restore and evidence operations have different preconditions; never execute every listed tool merely to finish a skill.

## Operator alignment

- Refresh preferred address, timezone, local time, goals, constraints, desired pace, and canonical operator state before meaningful work or after long gaps.
- Treat cwd as launch location only; missing trajectory or project markers do not imply a new user or new project.
- Use plain language and progressive disclosure; keep packet ids, hierarchy labels, tool routes, and internal recovery mechanics private unless requested.
- Never invent deadlines or urgency; use temporal authority and express forecast uncertainty as a range.
- Measure meaningful tasks in wall-clock operator time: predict delivery, observe actual duration, evaluate the prediction, and retain reusable timing lessons.
- Apply Focusa tools to accomplish the operator's desired outcome within operator constraints, rather than making Focusa mechanics the center of conversation.

## Failure recovery

{chr(10).join(f"- `{tool}`" for tool in skill["recovery"])}

A rejected operation is not a stopped mission. Diagnose its exact cause, select supported in-scope recovery, verify and resume the interrupted action; advance independent admitted work when possible. Pending work requires observation, not duplicate dispatch. Reconcile uncertain effects before replay. Real scope, consent, integrity and budget boundaries remain enforced; never fabricate admission or repeatedly retry unchanged input.

## Routing metadata

- prerequisites: {skill.get("orientation_inputs", "verified ScopeRef/ProjectRootKey + WorkstreamId + ContinuityId and applicable AttachmentKey; project/cwd selection alone is not attachment")}
- use_instead_when: use the narrower owner in `docs/contracts/65-focusa-skill-ownership-manifest.json`
- next_skills: `focusa-workpoint`, `focusa-evidence-outcomes`, `focusa-metacognition`
- failure_handoff: `focusa-troubleshooting`
- authority_boundary: operator steering leads; daemon and typed Workpoint/Trajectory contracts remain canonical
- workflow: `focusa-project-scope` → `{skill["name"]}` → `focusa-workpoint` → `focusa-evidence-outcomes`
- minimum_contract: `focusa.tool_affordance_catalog.v1`
- source_status: generated core plus hand-authored registry content; no sibling-body injection
- supersession: none

## Done condition

{skill["done"]}

Stable evidence or receipt refs must support any completion claim.
'''


def runbook_body(skill: dict) -> str:
    tools = skill["tools"]
    notes = skill.get("runbook_notes", [])
    preconditions = (
        "- " + skill["orientation_inputs"] + "\n- Execution still requires a verified assignment, attachment, writer and admitted operation."
        if "orientation_inputs" in skill else
        "- Verify project identity, exact Workstream/continuity and applicable runtime attachment; root plus continuity alone does not prove canonical cognition.\n- Resume or checkpoint the canonical Workpoint before long/risky work."
    )
    domain_procedure = ""
    if notes:
        domain_procedure = (
            "## Current domain procedure\n\n"
            + "\n".join(f"{index}. {note}" for index, note in enumerate(notes, 1))
            + "\n\n"
        )
    return f"""# {skill["name"].replace("-", " ").title()} Runbook

## Preconditions

{preconditions}
- Confirm current operator steering and mutation approval boundaries.
- Refresh preferred address, timezone, local time, operator state, goals, constraints, desired pace, and confirmed timeline.
- Treat cwd and missing markers as weak evidence; inspect legacy project signals before suggesting creation or binding.
- Start wall-clock measurement and a human-readable bounded prediction for meaningful work; evaluate it against actual duration at completion.
- Use the approved active-development reload/deploy/test loop and execution host; Git push is project-specific, and development verification is not a release by default. CI/paid runs and release actions retain their actual grant/resource requirements.

## Complete journey and conditional routing

Owning guide: `docs/agent/02-focusa-cohesive-project-flow.md`; contracts: Specs 143/158/164 and issue #618. Verified Workstream/attachment, current intent, accepted outcome and daemon admission determine the next action; the list below does not define execution dependencies.

{chr(10).join(f"- Discover `{tool}` when its condition is relevant; use its current strict contract." for tool in tools)}

For resume, normally omit `current_ask` so the adapter forwards the exact latest instruction. A paraphrase can produce `resume_evaluated_different_ask`; use the exact request-bound ask, not a permission override. Bootstrap/Genesis readiness is not current-frontier admission. No repeated onboarding, new HLT or restore operation is implied by a routine transition.

{domain_procedure}## Branches

- Unknown tool/schema: `focusa_tool_search` → `focusa_tool_describe`.
- Scope conflict: verify the exact Workstream/continuity/attachment and current Workpoint; choose the advertised scoped reconciliation route before any checkpoint mutation. Preserve other writers and scopes.
- Daemon/degraded state: distinguish reporting failure, request-input mismatch, stale binding and missing execution admission. Discover the supported repair, reconcile effects, verify and resume; an unchanged blind retry is not recovery.
- Resource timeout: `focusa_resource_mode` → bounded `focusa_traverse`.
- Browser failure: UIAI diagnostics → `focusa_browser_diagnostics_intake` → evidence.
- Mutation ambiguity: inspect side effects/receipts before retry; require operator confirmation when declared.

## Evidence and closure

- Capture stable file/test/API/browser/receipt refs.
- Link proof to the active Workpoint.
- Evaluate relevant predictions and reusable learning only after outcome is known.
- Done: {skill["done"]}

## Cross-harness mapping

Resolve equivalent Pi, MCP, OpenAI, CLI, and REST bindings through Agent Capability Descriptor V2; semantics and authority must remain identical.
"""


def write_or_check(path: Path, body: str, check: bool) -> bool:
    current = path.read_text() if path.exists() else None
    drift = current != body
    if drift and not check:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(body)
    return drift


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    registry = json.loads(REGISTRY.read_text())
    drift = []
    generated = []
    for skill in registry["skills"]:
        body = skill_body(skill)
        runbook = runbook_body(skill)
        # `authored: true` marks a skill whose SKILL.md is intentionally
        # hand-authored — e.g. a transition-aware core whose own `source_status`
        # declares "packaged copy must remain byte-identical". Such a file is
        # still root/packaged parity checked, and still contributes a generated
        # runbook and an evidence stamp, but it is NOT regenerated from the
        # registry template. Treating it as a generated file reported legitimate
        # hand-authored guidance as "drift" and a naive regeneration would have
        # deleted it.
        authored = bool(skill.get("authored"))
        for base in (ROOT_SKILLS, PACKAGED_SKILLS):
            skill_path = base / skill["name"] / "SKILL.md"
            runbook_path = (
                base / skill["name"] / "references" / f"01-{skill['name']}-runbook.md"
            )
            if not authored:
                if write_or_check(skill_path, body, args.check):
                    drift.append(str(skill_path.relative_to(ROOT)))
            elif not skill_path.exists():
                drift.append(
                    f"{skill_path.relative_to(ROOT)} (authored SKILL.md missing)"
                )
            if write_or_check(runbook_path, runbook, args.check):
                drift.append(str(runbook_path.relative_to(ROOT)))
        # The evidence stamp must describe the bytes that actually ship, which
        # for an authored skill are the committed file's, not the template's.
        shipped_path = ROOT_SKILLS / skill["name"] / "SKILL.md"
        shipped_bytes = (
            shipped_path.read_bytes() if shipped_path.exists() else body.encode()
        )
        generated.append(
            {
                "name": skill["name"],
                "tools": skill["tools"],
                "runbook": f".pi/skills/{skill['name']}/references/01-{skill['name']}-runbook.md",
                "sha256": hashlib.sha256(shipped_bytes).hexdigest(),
            }
        )

    root_names = sorted(path.parent.name for path in ROOT_SKILLS.glob("*/SKILL.md"))
    packaged_names = sorted(
        path.parent.name for path in PACKAGED_SKILLS.glob("*/SKILL.md")
    )
    parity_drift = []
    skill_inventory = []
    runbook_coverage_gaps = []
    for name in sorted(set(root_names) | set(packaged_names)):
        root_dir = ROOT_SKILLS / name
        package_dir = PACKAGED_SKILLS / name
        root_files = {
            str(path.relative_to(root_dir)): path.read_bytes()
            for path in root_dir.rglob("*")
            if path.is_file()
        } if root_dir.exists() else {}
        package_files = {
            str(path.relative_to(package_dir)): path.read_bytes()
            for path in package_dir.rglob("*")
            if path.is_file()
        } if package_dir.exists() else {}
        if root_files != package_files:
            parity_drift.append(name)
        runbooks = sorted(
            str(path.relative_to(ROOT))
            for path in (root_dir / "references").glob("*.md")
        )
        if not runbooks:
            runbook_coverage_gaps.append(name)
        generated_entry = next(
            (item for item in generated if item["name"] == name), None
        )
        skill_inventory.append(
            {
                "name": name,
                "manifest": f".pi/skills/{name}/SKILL.md",
                "packaged_manifest": f"apps/pi-extension/skills/{name}/SKILL.md",
                "runbooks": runbooks,
                "declared_tools": generated_entry["tools"] if generated_entry else [],
                "generated": generated_entry is not None,
            }
        )
    evidence = {
        "schema": "focusa.agent_skill_runbook_coverage.v1",
        "registry_version": registry["version"],
        "generated_skill_count": len(generated),
        "installed_root_skill_count": len(root_names),
        "packaged_skill_count": len(packaged_names),
        "runbook_count": sum(len(item["runbooks"]) for item in skill_inventory),
        "runbook_coverage_complete": not runbook_coverage_gaps,
        "runbook_coverage_gaps": runbook_coverage_gaps,
        "root_packaged_parity": not parity_drift,
        "parity_drift": parity_drift,
        "skills": generated,
        "installed_skill_inventory": skill_inventory,
    }
    evidence_body = json.dumps(evidence, indent=2) + "\n"
    md = [
        "# Spec141 Focusa Skill and Runbook Coverage",
        "",
        f"- Generated domain skills: `{len(generated)}`",
        f"- Installed root skills: `{len(root_names)}`",
        f"- Packaged skills: `{len(packaged_names)}`",
        f"- Runbooks: `{sum(len(item['runbooks']) for item in skill_inventory)}`",
        f"- Complete runbook coverage: `{not runbook_coverage_gaps}`",
        f"- Root/package parity: `{not parity_drift}`",
        "",
        "## Generated coverage",
        "",
    ]
    md.extend(
        f"- `{item['name']}` → `{item['runbook']}` → {len(item['tools'])} declared tools"
        for item in generated
    )
    md.extend(
        [
            "",
            "## Installed skill and runbook inventory",
            "",
            *(
                f"- `{item['name']}` → "
                + (", ".join(f"`{ref}`" for ref in item["runbooks"]) or "**missing runbook**")
                for item in skill_inventory
            ),
            "",
            "## Runbook coverage gaps",
            "",
            *(f"- `{name}`" for name in runbook_coverage_gaps or ["none"]),
            "",
            "## Parity drift",
            "",
            *(f"- `{name}`" for name in parity_drift or ["none"]),
        ]
    )
    md_body = "\n".join(md).strip() + "\n"
    if write_or_check(EVIDENCE_JSON, evidence_body, args.check):
        drift.append(str(EVIDENCE_JSON.relative_to(ROOT)))
    if write_or_check(EVIDENCE_MD, md_body, args.check):
        drift.append(str(EVIDENCE_MD.relative_to(ROOT)))
    if args.check and drift:
        print(json.dumps({"status": "failed", "drift": drift}))
        return 1
    print(
        json.dumps(
            {
                "status": "passed",
                "mode": "check" if args.check else "write",
                "skills": len(generated),
                "root_packaged_parity": not parity_drift,
            }
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
