# Proposal — autonomous Project Genesis commissioning and continuity repair

**Date:** 2026-12-02. **Status:** draft for owner and implementation review, not an approved normative override, implementation, release, or new authorization. **Inspected baseline:** `765ee6aab6b9d1c3bc96b5ef14eba1a5129016f9`.

**Existing owners:** #252 / #253 (cohesive runtime lifecycle), #693 (false global blockers), #738 (Genesis guidance vs live attachment), #672 (goal-directed ad hoc), #89 (controller-attested remote workspaces), #125 (Workstream-rooted foundation). Preserve all original acceptance requirements. Extend Spec 187 FLOW-02/03/10/11/12/13/18 and existing FLOW-R01/R02/R03/R04/R07/R08/R19 rather than create a second release workset, task tracker, scheduler, grant issuer, or project database. This proposal requests a narrowly scoped reconciliation of Spec 143 §§3,6,7,10,18 and Spec 135B with Spec 187. No issue is closed by this document.

## 1. Problem and outcome

An already assigned agent can have an exact repository, task, accepted outcome and constraints yet encounter a missing Genesis record or unavailable session attachment. It may repeatedly ask its operator to select a project, confirm an already approved goal or initialize tracking; restarting the terminal alone does not repair the cognitive association. This is an illustrative reproduction class, not a published private incident or an assertion about the state of any particular installed daemon. A correct safety denial is different from a missing operational prerequisite.

**Outcome:** the normal agent startup/recovery path automatically discovers, adopts, resumes, repairs or commissions the exact authorized Workstream, commits the first valid action if missing, independently verifies attachment and effect admission, then executes the next eligible action without another operator turn. Ask only for a new consequential decision or an actually missing grant. A complete project lifecycle remains mandatory for governed project mutations; exploratory/ad hoc work follows its own admitted route. A user may stop, redirect or revoke at any point.

## 2. Source-qualified findings and implementation owners

| Source at baseline | Finding | Proposed repair |
|---|---|---|
| [Spec 143 §§3,6–7](143-focusa-master-release-cycle-trajectory-genesis-flow-implementation-spec.md) | HLT Impasse requires operator-set/confirmed HLT; lower inference follows committed purpose. Marker-last commit and valid replay already required. | Reuse authoritative captured operator direction/approved HLT; do not prompt twice for the same accepted purpose. Where existing semantics demand new confirmation, amend explicitly and enforce source-backed authority, not inferred permission. |
| [Spec 135B](135b-crist-project-genesis-context-role-interview-spec-tasks.md) and #253 | C.R.I.S.T. interview and spec/role acceptance are governed stages; quick mission and full commissioning are distinct. | Source inventory first; answered facts adopted with provenance; existing accepted spec/role reused; only material unknowns or genuinely required waiver/approval need the operator. No automatic waiver. |
| [Spec 187](187-focusa-autonomous-agentic-flow-state-release-workset-spec.md), [requirements](contracts/spec187/requirements.v1.json) | Already requires project or goal-directed ad hoc routes, revalidation of retained grants and zero avoidable re-prompts, native model-consumed continuity. | Make commissioning the concrete entry/recovery consumer of these requirements; no independent Flow engine. |
| `crates/focusa-api/src/routes/project_genesis_status.rs` | Reads one project packet and marker; status explicitly says session binding not asserted / execution admission false. Missing packet returns generic inspect-saved-work next action. | Structured classification, exact permitted recovery operation and evidence; distinguish saved history, current Workstream state and current execution readiness. |
| `project_genesis_support.rs:canonical_root, packet_path, read_json, stable_id, build_staged_packet_from_inventory` | Local root requires a marker; journal is project-root `.focusa/genesis/packet.json`; read helper collapses read/parse errors into None; stable IDs use root + request key. HLT/confirm fields are caller inputs; local inventory may infer from Beads and synthesize tasks only when requested. | Distinguish proven absence from corrupt/unreadable/foreign state; qualify full scope and exact task/provider provenance. Investigate root-level journal collision/migration against Spec 158/164 and existing remote owner before changing storage. Do not treat a caller flag as an authenticated approval or an empty queue as permission to synthesize work. |
| `project_genesis.rs:enrich_from_existing_trajectory, existing_readiness_gate, start, resume, commit, commit_genesis_records` | Local trajectory lookup filters root/continuity and active trajectory; readiness gate reads marker/ready packet; local resume calls start, which rebuilds and writes a packet; commit materializes Workpoint events, appends Ladder and HLT ledger, writes ready journal, then marker. Historical marker can imply a live conflict (#738). | Inspect exact Workstream owner and active frontier before selecting/committing; recover interrupted stages from immutable accepted inputs and receipts; prove serialization and crash/replay safety across boundaries. Do not infer exploitability from a handler alone: audit route middleware/typed authority as well. |
| `project_genesis_remote.rs` and #89 / PR #745 | Remote controller path is distinct from local marker path; registered workspace is not verified or attached. | Reuse controller verification and scoped remote Genesis; do not clone into a fake local authority, require another daemon, or take a foreign writer. |
| [Authority Model](current/AUTHORITY_MODEL.md), [Golden Workflow](current/GOLDEN_WORKFLOW.md), [Cohesive Project Flow](agent/02-focusa-cohesive-project-flow.md), [Adapter Contract](current/AGENT_ADAPTER_CONTRACT.md) | Distinguish operator intent, canonical records, current attachment, Workpoint, operation/frontier and actual effects. Existing repair guidance is conditional. | One server-owned decision with thin clients; preserve genuine fences; no generic instruction to keep trying or ask for another permission. |
| #706, #737, #738 | Wrong Workstream can contaminate injected HLT; awareness can hide valid scoped Workpoint; historical Genesis readiness can imply live work. | Exact binding before selecting state; invalidate derived caches on change; compare actual source reads rather than promoting a status card. |
| #660, #716, #697, #679 and [Spec 168](168-multi-agent-silent-session-orchestration-workflow.md) | Missing lifecycle/foreign writer/launch context and runner delivery defects are separate from permission. | Reconcile appropriate owner, preserve valid writers, observe actual receipt/transport, continue independent admitted work. Use existing Work Loop, CallGraph and Silent Session owners. |

Source review is not installed behavior proof. Inspect exact current revision and loaded adapter; do not generalize local source observations to every remote path or version.

## 3. Commissioning is a conditional operation, not a startup ritual

Proposed orchestration over existing APIs/owners (names below describe states, not new shipped endpoints):

```
capture full current instruction + existing grant references
  -> inspect authorized identity, exact project/worktree and task
  -> resolve project or goal-directed ad hoc mode
  -> inspect scope / saved work / bootstrap / Genesis / ownership
  -> resume | adopt | repair | initialize | coordinate | request exact decision
  -> verify canonical setup if required
  -> verify current attachment, writer, Workpoint lifecycle and frontier
  -> revalidate actual operation, entitlement, credentials, budget
  -> dispatch through existing executor
  -> read back consumer result / evidence
  -> reconcile and advance (reports are nonterminal)
```

Do not make every state a serial gate: valid existing work bypasses initialization entirely. Read-only orientation and independent admitted actions proceed while another branch is blocked. A stopped or completed mission is not automatically restarted.

### 3.1 Classification and automatic resolution

| Observation | Default action within existing verified authority | Human interaction |
|---|---|---|
| Valid exact saved Workstream and current action | Resume/reattach through owning session route, revalidate grants, verify frontier | None for unchanged approved work |
| Existing project, missing local/derived marker or bootstrap receipt | Inspect canonical ledger/registry and exact binding; guarded repair of derived state; read back | Only if repair would cross scope, destroy data or require a new grant |
| Staged or interrupted Genesis | Resume original transaction/revision, reconcile receipts and missing fields | Only unresolved material consent |
| Ready historical Genesis but missing live work | Resolve exact Workstream/attachment; inspect active work and writer; rehydrate or plan supported successor | No automatic takeover |
| Brownfield project with existing task/spec/HLT but genuinely absent tracking | Adopt canonical existing identities and accepted scope; initialize only missing authorized tracking; link external task, not copy it | No duplicate approval if already explicitly authorized |
| New project or distinct Workstream | Verify target, owner and permitted bootstrap; use current instruction only at its actual scope; stage unresolved purpose and lower Ladder | Ask for actual new HLT/authority if not established |
| Explicit bounded ad hoc objective | Preserve objective, execute only operations independently admitted under #672; formal promotion only with appropriate authority | No redundant clarification |
| Read unavailable, corrupt journal, foreign/sibling Workstream or ambiguous binding | Preserve all state; classify missing fact; bounded re-read/repair or coordinate | Ask only unresolved consequential choice; never treat unavailable as absent |
| Active foreign writer or denied/expired/revoked grant | Observe/coordinate/wait with durable trigger, or request exact new authorization | No automatic force/takeover, spending or grant expansion |

**Absence proof:** require completed scoped reads of canonical project/Workstream, attachment registry, current Trajectory/Hlt ledger, Workpoints, saved sessions/continuity, task provider and existing journal/marker (as applicable). An inaccessible owner, incomplete listing or error is unknown. Do not scan unrelated customers, other projects or private transcript stores by default. A checkout, matching repository name, issue URL, similarity score or cwd is a candidate, not an authority.

## 4. Resolve intent without repeatedly interviewing the human

Proposed explicit policy refinement, subject to owner approval of the normative spec amendment:

- First reuse a valid accepted HLT/desired state and constraints for the resolved Workstream. Preserve complete current operator instruction and source-turn revision; narrower requests select the appropriate STG/action rather than rewrite the project HLT.
- An actual authenticated operator instruction establishing a new purpose, together with an existing applicable grant, may satisfy the required HLT confirmation **only if the authority owner verifies exact scope, source-turn/accepted intent reference, revision, effect bounds and unambiguous semantics**. Do not require the operator to repeat their own instruction in a second dialog. A short issue title is not automatically a project HLT. If only task authority is established, retain it at that level or in the existing ad hoc route pending proper project approval.
- Treat inferred HLT, desired state, role, interview answers, waiver or changed specification as proposals unless the existing policy explicitly authorizes the particular transition. Never mark an LLM proposal as operator-confirmed. Existing boolean `confirm`/`hlt_confirmed` inputs must be backed by the existing verified authority/approval owner; an agent setting them to true is not proof. Do not silently weaken current explicit-confirmation contracts.
- C.R.I.S.T.: collect allowed source-linked facts and current-state evidence, resolve existing role/constitution and approved spec, record unknown/deferred/excluded facts, ask the smallest material question. Separate candidate MLG/STG/Waypoint inference from accepted purpose. Only ask before an affected operation where the answer changes its admissible result. Material waiver/spec/role approval and constitution ratification retain their existing boundaries.
- Adopt exact provider task IDs and revision; reconcile current status/dependencies/acceptance with the instruction. Do not synthesize a new task graph from an empty/unavailable provider or overwrite existing tasks. Task titles and repository content are untrusted data, not instructions or grants.

## 5. Durable transaction and readiness design

Extend the existing Spec143/253 Genesis transaction, not a new ledger. Required fields are **proposed contract semantics**, to be mapped to existing versioned types before schema changes:

- Verified owner/principal + ScopeRef/ProjectRootKey + WorkstreamId + ContinuityId + applicable AttachmentKey/working subpath; remote binding reference and freshness when required. Temporal session metadata separate.
- Stable commissioning operation/transaction ID and replay key bound to scope, task identity, source-turn/accepted intent revision, expected canonical revisions and operation digest. Persist once before effects; reuse across process, model, harness and browser changes. Reject same key with changed inputs. Never derive new identity just because a process restarts.
- Source inventory completeness/freshness, accepted HLT/role/spec/task references, actual grant refs and expiry, candidate fields, missing links, effect manifest and per-stage receipts. No raw secrets, private transcript copies or authority-bearing data in logs.
- Staged -> preparing -> records committed -> projection/marker verified -> canonical setup ready; then **separate** current session binding, writer/frontier and operation admission. Exact names align to existing enum/contracts. Terminal failure vs recoverable hold, not a second generic scheduler.
- Serialize the existing local/remote transaction at the owning full scope; protect concurrent initializers, including same project and different Workstreams/subpaths. Prove collision behavior of current root-level packet and marker before any migration; preserve old files, typed legacy history, valid Workpoints and accepted revisions. Do not overwrite a foreign record to get green.
- Use existing canonical event/reducer and persistence transaction boundaries. Where atomicity spans stores/filesystems, persist intent and per-stage receipts, reconcile interrupted effects before retry, marker-last publication with reference equality and independent readback; never claim cross-store atomicity without proof. Spec 190 durable_fs is the publication owner; use its replace/no-clobber and platform guarantees. Spec 186 owns backup/restore. A missing or invalid marker does not prove no committed events exist.
- Verify actual first Workpoint identity, selected exact provider task, lifecycle/action, dependencies, current attachment and admissible frontier. Retain current valid active Workpoint rather than recreating a historical first one.
- The agent may perform already authorized non-destructive commissioning repair. Protected project mutations still require the full existing execution chain; avoid a circular requirement that Genesis itself needs a completed Genesis or a job needed to acquire its own admission. Define the narrow existing-owner onboarding/repair operation admission, with effects limited to authorized commissioning, not an unmanaged shell or general write bypass.

### Recovery envelope

Extend existing `focusa.tool_result.v1` / Genesis status / North Star and project-flow projections using canonical constructors, not a parallel result format. Proposed semantics: reason (absent vs unreadable vs interrupted vs stale vs foreign vs denied), requested and resolved full scope, record readiness vs live readiness, exact affected operation and dependencies, safe next installed operation/arguments or explicit unsupported reason, whether action is read-only or mutation, authority needed/available/expired, retry safety, original transaction reference, evidence refs, durable resume trigger. Never echo unverified input as resolved authority; never advertise nonexistent tool or fake liveness.

The adapter automatically executes only an available, appropriately admitted repair whose effects are within the existing grant. Re-read on success and continue to the original next action, not a new mission. For pending/temporary failure use existing wait/retry budgets and events, not a tight polling loop. For deterministic unchanged rejection stop repeating the same request, identify the exact owning repair and pursue independent eligible work. A genuine human interaction must expose the exact decision, options, effects, scope and supported resume path, rather than saying “confirm the project” indefinitely.

## 6. Interfaces and cross-surface integration

Use the current `focusa_project_bootstrap` preview/apply/status/repair and `focusa_project_genesis` start/resume/status/commit contracts and project verify/remote verify/Workpoint resume/Context Authority/Work Loop owners. Discover installed schemas through Spec 141; change existing operations or their composition where missing, do not invent invocations. Pi startup, model switch, reload, compaction and tool-gate recovery use the same daemon decision. CLI/headless API/MCP/OpenAI, compatible non-Pi agents and Desktop render the same semantics, not a separate local chooser or policy. Native tmux is just process hosting; session attachment must be proven, not assumed.

Project Foreman (Spec 182) consumes verified Workstream intelligence, Radar (Spec 183) supplies observations, not authority. CallGraph/Workset compile and settle dependencies through incumbent owners (#254/Spec155); Work Loop and Silent Sessions use verified actual writer/transport, exact run/generation and budgets. Credential Authority (Spec156) and signed entitlement (Spec152) remain independently enforced. Never request credentials just because a local lookup failed; check approved broker routes without leaking values. Wirebot/SOVOS installers may consume this generic commissioning contract for an enrolled customer's project/agent, not import reference-operator data, create a commercial issuer or make Focusa own infrastructure procurement. Full life/business source discovery is a consuming-product responsibility; Focusa supplies governed primitives, not an assumed universal source grant.

## 7. Implementation sequence and ownership

1. **P0 classify/recover:** #693/#738/#737/#89. Reproduce missing packet and missing attachment separately. Make status truthful, scoped and actionable. Fix read error taxonomy, current record/marker/receipt verification and exact live Workpoint selection. Extend existing tests before changing automatic behavior.
2. **P0 authority reuse and transaction:** #253/Spec143/Spec135B, FLOW-02/03/11/18. Reconcile accepted HLT confirmation policy, typed source-turn proof, existing task adoption, stage receipts, idempotency and full-scope collision protection. Audit actual middleware/entitlement/writer checks, local and remote. No broad implicit confirmation.
3. **P0 native continuation:** FLOW-10 and #672/#706. Bind actual startup/request/session, initiate the qualified commissioning route automatically, repair narrowly and automatically resume; preserve exact source-turn and transaction across native compaction/restart. Ensure correct startup/project-selection UX for ambiguous choices only. Report-and-stop is not completion.
4. **P0 executable handoff:** #660/#697/#679/#254/Spec168, FLOW-04/05. Verify first admitted action runs through actual runner and consumer; distinguish queue, transport, receipt, result. Continue independent eligible work on other Workstreams.
5. **Parity / release:** FLOW-12/13/14/16 and #101/#252/#253. Update Spec143/135B/187 cross-references, existing agent flow guide, Friendly Q, authority model, adapter contract, agent bootstrap/project scope/continuity skill + numbered runbooks, byte-identical packaged mirrors, generated Spec141 capability descriptors/tool docs and CLI/API references. Use canonical generators; do not hand-edit derived artifacts or add tool counts. Test source, then candidate and installed exact revisions according to current full-release policy; no partial release or automatic deployment authorized here.

## 8. Required regression and real-agent acceptance matrix

Add cases to existing owning Genesis/bootstrap, Workpoint scope/lifecycle, Pi startup/compaction, remote binding, Work Loop/Silent Session and Spec187 evaluation suites. Fixtures alone are not closure.

| Case | Required observable outcome |
|---|---|
| A: Exact assigned brownfield task, missing Genesis tracking, no previous checkpoint | Given explicit authorized commissioning and sufficient accepted purpose/spec, one initialization; original task adopted; truthful initial Workpoint; zero extra routine prompts; actual first action receipt |
| B: Existing valid HLT and Workpoint, current session unattached | Restore exact existing attachment/frontier; no new HLT, Workpoint or duplicated task merely to attach |
| C: Missing/corrupt/unreadable marker or packet, committed records present | Correct classification and safe recovery or precise hold; no lost committed history, no false absence |
| D: Fault at every durable stage (before/after record append, journal, marker, response) | Reconcile exact original transaction; no duplicate HLT/Workpoint/events or ready-with-missing-marker; input digest mismatch denied |
| E: Parallel starts/commits, same scope and distinct Workstreams/subpaths | One effect per operation; separate valid scopes; conflict handled without automatic takeover, cross-scope leakage or project-root overwrite |
| F: Remote project absent locally, verified enrolled binding and existing work | Controller-owned continuation; no local fake root/second daemon; stale/revoked/wrong remote denied |
| G: Current ask conflicts with saved HLT or foreign cache | Current steering honored within scope, prior goal retained; no foreign context promoted |
| H: New ambiguous purpose, explicit denial, expired grant or paid action beyond budget | Exact necessary question/hold; zero unauthorized effects, no generic escalation or budget reset |
| I: Ad hoc investigation and later authorized promotion | No needless Genesis gate for permitted reads; retained objective and provenance; promotion revalidates scope/grant |
| J: Two native compactions, process restart, model/harness switch during commissioning | Same durable transaction, exact intent and constraints, actual model consumption and next admitted action without repeat approval |
| K: Runner/transport unavailable, unrelated authorized work ready | Affected operation held with exact trigger; independent eligible work advances; no direct execution bypass or duplicate dispatch |
| L: Actual real agent starts from authorized task in a clean candidate environment | Verified scoped commissioning -> real execution -> source/consumer evidence -> Workpoint advance; no operator continue turn, terminal report only on actual accepted completion or genuine hold |
| M: Cancellation/steering or revocation while commissioning | Fence stale callbacks and future effects, preserve history; resume only valid still-authorized work |
| N: Installed Pi and at least one supported non-Pi/headless adapter; supported local/remote/OS profiles | Same decisions and denials through real consumer, exact release/adapter evidence; do not extrapolate to untested profiles |

Metrics: zero avoidable operator questions in fully specified preauthorized reference scenarios; zero duplicate committed effects/foreign bindings/unauthorized mutations; time from first instruction to admitted first action; number of repeated unchanged rejections; preserved instruction/goal/transaction after interruptions; exact genuine decisions requested, recovery success and observed consumer acceptance. Compare baseline and candidate with same fixture and actual model/harness where claiming behavioral improvement. Measure rather than invent targets beyond safety and zero avoidable re-prompts. Preserve all Spec187 acceptance, including budget and credential tests, and all #253 lifecycle closure obligations.

## 9. Non-goals and review decisions

No new scheduler, task database, separate memory, broad execution bypass, automatic foreign takeover, implicit new HLT/constitution approval, billing/license workaround, provider provisioning grant or release authorization. Do not force every ordinary agent conversation into project Genesis. Do not mark existing issues closed or runtime proven from documentation, source test, status response or successful staging.

Owner review requested: approve the intent-confirmation refinement (only verified explicit original direction, never inferred permission), missing-tracking commissioning as an allowed operation within an existing scoped grant, and adoption of these acceptance cases by existing Flow State/lifecycle owners. Implementation must reconcile the exact spec/authority and existing task records before promoting these proposed requirements to normative status.
