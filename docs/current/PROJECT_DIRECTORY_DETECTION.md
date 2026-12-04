# Project Directory Detection

Status: core authority requirement for GH #4 / `focusa-gh-4-perpetua-scope`.

## Problem

Focusa must scope parent projects, child repositories, subdomain apps, and folder-based projects consistently before Workpoint/Trajectory authority is accepted. Perpetua vs Focusa is the visible failure, but the root cause is generic directory detection.

## Detector inputs

Directory detection must consider, in order:

1. explicit safe `project_root`
2. `.focusa-project.json` marker nearest to the active folder
3. current ask alias/domain hints, e.g. `child.example.com`
4. repo fingerprint / `.git` root
5. `.beads` root
6. workspace markers (`Cargo.toml`, `package.json`, etc.)
7. durable project-switch ledger / persisted identity as corroboration only
8. unsafe-root refusal for broad roots like `/root`, `/home`, `/tmp`

## Authority rule

The canonical project root must be selected by the reusable detector before any surface treats Workpoint/Trajectory state as canonical. Similarity/fallback trajectories may orient, but may not merge authority across project roots or continuity IDs.

## Surfaces that must obey this rule

- `focusa_project_identity`
- `focusa_project_verify`
- `focusa_project_card`
- `focusa_workpoint_resume`
- `focusa_workpoint_checkpoint`
- `focusa_trajectory_view`
- Pi Focus Slice / current-ask scope detection
- project switch ledger / alias-domain observations

## Acceptance proof

- API detector markers: `crates/focusa-api/src/routes/project.rs`
- Pi detector markers: `apps/pi-extension/src/state.ts`
- Static guard: `tests/spec_focusa_g4_perpetua_scope_static_test.sh`
- Portable path guard: `tests/spec96_portable_identity_paths_static_test.sh`

## Non-goals

No project-specific hardcoded root workaround. Detector logic must work for any parent/child/subdomain/folder project layout.


## Proposed SOVOS #54 companion — Business-root and worker attachment binding for governed non-software work

**Status:** proposed integration with one source-implemented read-only slice below; not installed proof or authority to deploy. Parent: [SOVOS #54](https://github.com/Startempire-Wire/agent-driven-life-business-os/pull/54). Preserve existing authorized work and governing contracts. No new runtime, authority or entitlement by this document.

This is a proposed clarification of directory detection and binding, not an override of the current release or authority law. A business is an enduring organizational entity, not automatically a project or Beads parent. A governed business operations root may own .focusa-project.json and an existing native task attachment; its functional subpaths are not automatically independent projects. Existing separately bound product/campaign roots retain identity. Source: project_bootstrap_support.rs checks .beads; project_genesis_support.rs reads .beads/issues.jsonl; work_rail.rs close_bead specifically requires root .git directory. Distinguish detection, marker, verified project identity, Genesis/Resume, Workstream and native task closure. Audit current actual provider paths and supported non-Git closure instead of silently initializing Git or copying ledgers. Reuse existing #253 lifecycle and remote-binding #89/#737 work where applicable; verify live revision separately.

Define acceptance for folder-based business projects, exact native provider attachment and worker context, without requiring recursive Workstream ownership or a new authority. Use verified host-qualified root, project/Workstream ID, continuity, working subpath, attachment, worker principal/run and native task reference; a roster or shared directory grants nothing. Resolve nested marker boundaries and reject ambiguous/wrong scope, symlink escape, stale identity, inherited permission or local fallback. Use registered typed operation/provenance for external relationship references and existing ontology where warranted; Spec 195 remains proposed, not required. Workforce operations (role/assignment/Foreman/worker lifecycle, start/resume/stop/evidence) remain owned by existing runtime and Focusa; test stable worker identity across placement and bounded task assignment; no duplicative worker-memory or task store. Supply exact references to qualified Core/Flow Mesh consumers so both clients can show worker+task progress and verified outcome without inventing state. Tests: existing source vs live remote root, one-server and approved split-host, parent and nested independent scope, non-Git provider path or named unsupported operation, two scopes with identical native task IDs, fresh-session Resume, permission revocation and effect/receipt readback. No production mutation or mandatory release dependency by authoring this proposal.

### Native attachment receipt check (one server)

The existing authenticated `GET /v1/background-jobs/{job_id}` accepts an opt-in attachment check. Supply both `workstream_key` (the native `WorkstreamKey::storage_key()`) and `attachment_id` as query parameters, plus explicit `x-scope-project-root` and `x-scope-continuity-id` headers. Derive the key and ID from the existing typed attachment, not from a session, task title, or directory guess. When both query parameters are omitted, the existing job status view is unchanged.

The check requires the exact stored root, continuity, Workstream key, and attachment ID. It re-verifies the exact local canonical project identity against the stored `ScopeRef`; it does not use a parent, worktree alias, cached identity, or remote route as a substitute. An independently marked non-Git root can qualify through the native detector. A match returns `focusa.background_job_attachment_status.v1` with the existing attachment, job state, and persisted completion fields. It does not read logs, publish an event, or alter records. A fresh session can read the same receipt; session metadata does not select its Workstream.

The opt-in route returns `400` for incomplete input, `404` for no native job, `409` for a mismatched or missing attachment, `412` for an unverified or changed root, or `503` for unavailable receipt storage. This is a receipt for a native background job, not proof of where a process ran, a worker principal, a provider task link or closure, or a grant to start or mutate anything. Split-host execution and a worker/provider-task projection are not implemented by this check. In particular, non-Git detection does not make native Beads closure available for that root.
