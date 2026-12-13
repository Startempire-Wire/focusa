# Focusa cohesive agent project flow

This is the agent routing guide for one daemon-owned journey, not a new authority, scheduler, plan store or permission system. Its owning contracts are [Spec143](../143-focusa-master-release-cycle-trajectory-genesis-flow-implementation-spec.md), [Spec158 identity](../spec158/01-identity-ownership-and-reducer.md), [Spec164](../164-workstream-rooted-canonical-runtime-design.md) and [issue #618](https://github.com/Startempire-Wire/focusa/issues/618). Use only advertised installed operations through their supported adapters. These contracts describe ownership and required behavior; a diagram or source implementation does not prove that the installed version implements an integrated flow kernel. Documentation does not activate capabilities.

## Stable destination, corrected route

Retain the accepted high-level outcome, current operator activity and permission ceiling. Goal-seeking means making evidence-backed corrections to the route, not replacing the mission at each error. Discussion, preparation, implementation and delivery have distinct grants. A process question does not automatically cancel an engineering assignment; explicit steering does control the affected activity.

The connected journey is:

**Verify binding → Bootstrap if needed → Genesis if needed → linked Ladder/specification/tasks → exact Workpoint/frontier → Prepare → Act → Reconcile → Advance.**

A valid project bootstrap and canonical Trajectory are required for governed project work. Bootstrap/Genesis are conditional entry/recovery operations: run them when needed, not as rituals every turn or to reinitialize valid state. "Conditional" does not make the required project context optional. Existing valid artifacts and evidence satisfy unchanged stages. Full/Medium/Short are projections of the same records, not separate plans or lifecycle stages.

## Entry and transitions

| Condition | Owning action | Required exit / handoff |
|---|---|---|
| New session, project/worktree switch or uncertain binding | Project identity/verification and supported attachment resolution | Exact ScopeRef/ProjectRootKey, WorkstreamId, ContinuityId and applicable AttachmentKey; session/work-surface IDs remain temporal/presentation metadata. |
| Missing local project baseline | Bootstrap preview, then authorized apply/repair | Verified project anatomy, task/Git choices and receipt; no inferred remote, stack or secret. |
| Missing or interrupted committed intent-to-first-action journey | Genesis status and start/resume/commit as applicable | Confirmed HLT, bound specification/acceptance, distinct MLG/STG/waypoints, reconciled tasks, first Workpoint and readiness receipt. Preserve existing history; takeover requires its own authority. |
| Existing initialized project | Scoped Trajectory view and Workpoint resume | Current instruction, ancestry, assessed gap, bounded action and current dependency-valid frontier agree; old readiness is not current execution admission. |
| Changed evidence, operator correction or newly discovered dependency | Reconcile/Refine through existing owners | Versioned affected requirements/graph/Workpoint, invalidated proofs identified, independent valid branches preserved. |
| Ready bounded action | Admit and execute through its actual owner | Verified scope, grants, stage, dependencies, budget and required evidence; accepted dispatch is not completion. |
| Receipt, failure or uncertainty | Reconcile actual effects and consumer proof | Updated observed state/gap, acceptance disposition and owned recovery/refinement work. |
| Unfinished outcome | Advance from updated dependencies | Next ready action, owned resolution step, or a precise genuine stop with supported resume trigger. |
| Whole accepted outcome proven | Settle through its owning authority | Required obligations and relevant in-flight/uncertain effects reconciled; no invented work after completion. |

Saved setup, recovered records, a live session attachment, operation admission and terminal receipts are separate facts. After a restart, verify the original scope and reconcile prior receipts before retrying. A foreign paused loop does not require takeover: use the requesting project's scoped Workpoint checkpoint and evidence routes. A failed note or refused launch affects that operation, not all work. Preserve the original grant, advance independent work and report the specific remaining action. Never create duplicate checkpoints to repair a note.

## Plain-language system map

- **Project/Scope:** the verified repository or other governed domain, not whatever directory launched the agent.
- **Workstream:** one durable cognitive workspace within that scope; separate workstreams do not share authority merely because their goals look alike.
- **Continuity:** continuation lineage inside that workspace. **Attachment:** the current runtime's verified binding to it. A session is temporary runtime identity.
- **Trajectory/Ladder:** the accepted destination and linked progress levels. It helps explain why work matters; prose alone does not authorize effects.
- **Specification and task provider:** requirements, bounded work, dependencies and acceptance. Reuse their canonical owners rather than create parallel plans.
- **Workpoint:** the bounded current action and continuation record. **Frontier:** work whose required dependencies and admission checks permit execution now.
- **Workset:** admitted membership and acceptance accounting. **CallGraph:** execution dependency/recovery structure. A discovery tool graph is neither of these.
- **Executor:** the mechanism actually running a command or agent. **Receipt/evidence:** what happened and what its consumer proves; acceptance requires the requested outcome, not just a job acknowledgement.
- **Focus State:** concise decisions/context. **Scratchpad:** working notes. Neither substitutes for execution authority, receipt or consumer evidence.

## Contextual capability selection

The names below are candidates already present in the source catalog/native tool surface, not an ordered script or proof of installed behavior for every action. Discover the current descriptor and strict schema before using an unfamiliar operation. Keep known working capability/scope facts through handoff; refresh changed or failed dependencies, not the whole world on every turn.

| Current need | Narrow discovery/action candidates | What this does not establish |
|---|---|---|
| Understand available capabilities | `focusa_agent_card`, `focusa_tool_search`, then selected `focusa_tool_describe`; graph/bundle for a bounded family | Registration/mapping is not installed support, permission, or an execution graph. |
| Identify the actual project | `focusa_project_identity`, `focusa_project_verify` | Folder selection is not attachment or consent to bootstrap. |
| Missing baseline / interrupted onboarding | `focusa_project_bootstrap` preview/status; `focusa_project_genesis` status/resume as applicable | Apply/commit/takeover are separate effects; status-ready is not current-action admission. |
| Orient or reconcile changed evidence | `focusa_trajectory_view`, `focusa_trajectory_assess`, `focusa_trajectory_propose_workpoint` | An advisory proposal is not activated execution. |
| Resume or preserve bounded current work | `focusa_workpoint_resume`, authorized `focusa_workpoint_checkpoint` | Successful resume does not admit an old next-slice, unknown lifecycle stage or missing frontier. |
| Diagnose a blocked operation | Expanded `focusa_north_star_gate`, `focusa_tool_doctor`, selected descriptor and owned records | An aggregate doctor label or generic next-tool list does not identify the repair by itself. |
| Run a blocking command / delegate an agent | `focusa_bg_run`; `focusa_silent_sessions` for supported agent delegation | Caller scope, grants, executor health and accepted dispatch must be proved. Neither bypasses denial. |
| Observe already admitted work | One-shot `focusa_bg_status`, exact-run `focusa_callgraph_observe`, supported Silent Session observation | Pending is not failed/complete; do not create duplicate work or guess IDs. |
| Record proof and reconcile acceptance | `focusa_evidence_capture`, matching `focusa_workpoint_link_evidence`, then owning assessment/settlement | Capture is not verification; linking alone does not settle the whole mission. |
| Browser consumer proof | UIAI health/read/snapshot/action/diagnostics and evidence intake through the supported bridge | Browser health is not permission; DOM/text is not rendered pixel proof. |
| Recover context or transfer work | Scoped resume/traversal/checkpoint and `focusa_session_transfer` when transfer is actually intended | Newest unrelated memory, a snapshot or another process's reload is not canonical continuation. |

For non-Pi agents, resolve equivalent bindings through the generated descriptors and the actual active CLI/MCP/REST adapter. Do not assume that a mapped interface is connected, authenticated or behaviorally proven in the calling harness. Tool examples use illustrative inputs; replace them with verified current references rather than execute placeholders.

## Ladder and discovered work

Orientation: **Project → HLT → MLG → STG → waypoint → assessed gap → Workpoint → eligible frontier**. Worksets own admitted membership/acceptance, CallGraphs own dependencies/readiness/recovery, and Workstreams own durable cognitive continuity. Evidence connects results back to observed state and acceptance.

A necessary correction does not need to have been listed as a waypoint in advance. Derive the smallest justified resolution action, link it upward to the accepted outcome and downward to targets, dependencies, authority, evidence and material rollback. Validate and commit the affected route before consequential execution. Cross-cutting work may have multiple typed links; do not duplicate the task or expand scope merely because something is related.

A missing frontier means the next action is not admitted. It calls for discovery and supported reconciliation, not automatic mission abandonment and not an unmanaged shell bypass. Replanning cannot self-issue credentials, takeover authority, budget or deployment permission.

For an authorized first preparation, Pi carries the current request, exact checkout and selected provider task into the Workpoint checkpoint. If the committed goal and ledger agree but only the derived marker is missing, the daemon returns `focusa.workpoint_prepare_recovery.v1`. Pi restores the marker through the existing guarded repair route, then retries that checkpoint once with the same key. No repeat setup is needed. Missing intent, an unclear task, a competing writer or an inconsistent history cannot be inferred from another Workstream. Recovery neither changes the accepted goal nor grants execution.

The daemon verifies the current goal against the latest commit in the exact Workstream’s append-only journal. History cursors retain their numeric ordering; a high counter from an earlier daemon process is not proof of a newer commit. A repeated version cannot supply missing fields from an earlier goal. Conflicts, broken ancestry and marker mismatches still require reconciliation.

## Isolation during recovery and reporting

The Context Cognition packet and its compact rendering are advisory context, not continuation authority (see [AUTHORITY_MODEL.md](../current/AUTHORITY_MODEL.md)). Both use the same verified project and Workstream for the Workpoint and trajectory. A missing match omits the corresponding identifier, even if another Workstream is active.

Project cards must filter frames, decisions, outcomes and counts before ranking or truncating. Without an exact verified project and Workstream, use identity guidance only. Unattributed legacy outcomes and weights are retained for audit, not used as training data for a new Workstream. A historical trajectory is an explicit advisory read, never automatic compaction or current-goal input.

Compaction belongs to the initiating attachment. Recheck the current request, session, Workstream and working subpath before delivering mission text. A delayed reply must not clear another attachment's recovery. A paused foreign loop is not a missing local task: leave its lease and budget untouched. Never infer an execution assignment from a global current task or the first ready Bead. A scoped checkpoint does not prove the requester has a running loop.

Session discovery is not an attachment. The legacy `POST /v1/session/bind` route returns `bound: false` (400 for invalid scope, 501 otherwise). Resume in the native adapter and verify the attached project, Workstream and Workpoint before execution.

Pi driver custody is keyed by Workstream, checkout-qualified writer claim, root task and Workpoint. A supervisor heartbeat cannot re-enable a disabled loop, reset its budget or renew an expired lease from process liveness. Prompt and status context must come from the execution Workstream, not the daemon’s active frame.

The North Star gate and trajectory guard require an exact Workstream, even when only one projection remains. The guard, summary and admission check use the same scope. Full summaries show evidence only from the Workpoint linked to that trajectory.

Trajectory requests reject conflicting project, Workstream or calling-session selectors before reading or persisting records. History needs an explicit Workstream or the caller’s matching Workstream header. An empty history stays empty. A session filter applies before pagination; an explicit cross-session fallback never crosses Workstreams. The legacy project-wide latest goal field is null.

## Request-local resume contract

Normally omit `current_ask` in `focusa_workpoint_resume`: the adapter forwards the current instruction. If supplied, it must exactly match the captured current operator ask; do not summarize it. `resume_evaluated_different_ask` can be an input/provenance mismatch even when the daemon reply is canonical. Inspect this before inferring a broken mission or missing consent.

A matching resume still does not establish effect admission: require the exact scope/attachment, linked operation, lifecycle stage and frontier. A newer packet from another Workstream, a selected folder, bootstrap-ready label or successful status read cannot substitute for these checks.

After compaction/reload/model or project transitions, read back canonical scoped state through the actual active native adapter. Use current steering rather than an old next-slice mentioning completed work. Changed files or another process's reload do not prove this agent refreshed.

## Authorized continuity and Autonomous Agentic Flow State

[Spec 187](../187-focusa-autonomous-agentic-flow-state-release-workset-spec.md) is the source workset and release acceptance contract, not a claim that all required behavior is installed. It reuses this journey and the existing loop, scope, credential, recovery and completion owners.

The release contract requires every session to use either an established/fully prepared project with its full trajectory, or an explicitly labelled **ad hoc session with a working objective**. Ad hoc is not goal-less: infer useful goal candidates from current intent and permitted evidence, offer choices for consequential ambiguity, and keep obvious bounded approved work moving without a redundant confirmation. Preserve mode/goals across compaction and link history when explicitly promoting to a project. This is required implementation/consumer acceptance under #672, not permission to bypass current admission or invent an approved goal.

When Pi starts outside a verified project, a clear read-only request takes precedence over startup orientation. Pi keeps the exact request and restrictions in its private session recovery record; that record is not a project goal, attachment, or grant. Use dedicated read tools for unbound investigations: an unrestricted shell is not a read-only capability. Explicit project setup names the selected target and its continuity; it never reuses the private session's fallback identity. On restart, the newest matching native recovery record wins. If it cannot be read, do not substitute an earlier objective. Project browser research and capture require explicit evidence scope; omitting it is not a way to request unsealed ad hoc output. Unsealed research does not become formal evidence on promotion. The Pi browser interlock checks every supplied project, continuity and Workpoint alias against the current attachment and scoped packet, including calls through MCP. UIAI remains responsible for delivery and artifact verification.

After interruption, distinguish **saved record → verified session and checkout → linked live frontier → admitted operation → terminal receipt**. An explicitly selected record cannot bind a fresh session. A missing projection or failed dispatch affects the dependent operation, not the assignment. Check prior job IDs before replay. Matching command history is a lead, not proof of the same invocation; previous process receipts never authorize new work. An unavailable ledger is not an empty ledger. Continue independent authorized work without requesting the same approval again.

A denied shell tool tests tool admission, not OS privileges, provider authentication or filesystem writability. A lookup miss does not establish a missing marker or a verifier defect. Keep the original request and restrictions, inspect the marker, Git and task history with permitted read tools, then verify each requested root separately in the current session. A progress report is not a stop. Resume affected work after reconciliation; recommend a restart or repair only when evidence shows it is necessary.

Preserve complete intent and accepted purpose; automatically revalidate still-valid durable pre-approval after compaction rather than trusting cached permission or demanding another approval ritual. Discover existing approved credential/tool routes at the point of need. Advance eligible work and verify its actual consumer outcome; queued requests, a model-turn ending, source parity and written context are not mission completion or model-consumption proof. Use suitable capabilities, not every tool indiscriminately.

A real consent, safety, ownership, provider or exhausted-budget boundary pauses the affected operation with an exact durable next action. Independent authorized work may continue. Never fabricate authority, hide required failures or reset budgets to appear uninterrupted. The installed reference mission must prove native post-compaction continuation, protected secret injection, bounded recovery and zero avoidable re-prompts before Flow State completion is claimed.

## Recovery without surrender or bypass

1. Classify the actual response: pending observation, reporting failure, input mismatch, stale binding, missing dependency/proof, authority denial, conflict, resource pressure or uncertain effect.
2. Preserve the parent outcome and confirmed results. Identify only the affected operation and its dependents; keep independently admitted work advancing.
3. Read the strict installed contract and advertised scoped repair/rehydration route. Inspect exact bindings, records and receipts; never invent operations or silently use a different daemon.
4. Reconcile possible effects before replay. Use the operation's retry policy; otherwise at most one safe retry before selecting a supported alternative. Deterministic unchanged errors are not transient retries.
5. Perform supported recovery already covered by the existing assignment without asking for the same permission again; verify its exit evidence, then resume the interrupted action automatically. A successful view does not itself prove the repair.
6. Ask only for an irreducible choice/consent outside existing authority. Name the exact additional target or consequential mutation that crosses that boundary; a failed context lookup or two HTTP 409 replies alone do not establish broader scope. If mandatory authority genuinely remains unavailable and no permitted recovery or independent action remains, preserve a scoped checkpoint and state the missing fact and resume condition. Do not manufacture a green gate.

For coordination conflicts, preserve the other owner and inspect the explicit options; no automatic takeover. For missing native integration, restore it through the approved path; shell diagnostics do not replace native authority. Pending work is observed, not dispatched again. Snapshot restore, rollback, credential changes and release actions are conditional consequential operations, never mandatory steps in a skill's capability list.

### Incomplete canonical publication

The live publication owner validates a canonical Workpoint promotion before reducing or persisting it: `action_intent.action_type` must be nonblank, `action_intent.lifecycle_stage` must be known, and `next_slice` must be nonblank. `WORKPOINT_PROMOTION_INCOMPLETE` identifies the missing fields; correct the producer/request rather than retry unchanged or invent placeholders. Native tool `current_action`/`next_action` require mapping to REST `action_intent`/`next_slice`; they are not interchangeable top-level REST fields.

Partial draft proposals remain available. Historical reducer/replay semantics retain legacy data; this check neither rewrites old records nor repairs an already-linked incomplete record. A rejected promotion publishes no new active Workpoint and does not revoke other existing authorizations. Use only the installed, supported correction path for legacy records and keep independently authorized work moving; source validation is not installed acceptance.

### Legacy lifecycle rejection

For `WORKPOINT_FRONTIER_MISSING`, inspect the expanded daemon response's `workpoint_linkage.admission_gaps`, linkage status and lifecycle stage before accepting a generic scope-mismatch summary as the diagnosis. A linked legacy record with only `lifecycle_stage_missing` differs from a foreign or unknown Workstream binding. Discover the installed, explicitly confirmed append-only lifecycle repair if advertised; preserve the original record and never execute its stale next-slice just because structural repair succeeds. Then reconcile the current instruction and proposed successor.

Generic `--lifecycle-action` help is not proof that a particular command implements repair. If the installed version lacks the required operation, use the approved trusted release/update path; never hand-replace a daemon or invent a stage flag. Keep independently permitted preparation advancing and retain the exact missing capability as an owned resolution requirement.

### Compaction and continuation

After a process restart, recovery saves continue above the retained generation for that project and native session. The native anchor references the committed revision and digest. A retained file is not permission to resume its task; verify the current attachment and Workpoint independently.

Pi owns native compaction and retry. Focusa may request one summary at a supported safe boundary; a native attempt, aborted turn, or queued input suppresses competing requests. Cost estimates gate optional requests only. The effective window, not a catalog maximum or account name alone, determines safety: Codex and numbered Codex accounts with a verified million-token window use a 500,000-token cap in place of the default 256,000, subject to tighter custom limits and headroom. Smaller windows keep their existing limits. A large append-only transcript bounds optional persistence; it does not require an already running session with healthy heap to roll over. Startup loading and real memory pressure retain independent guards.

## What is and is not a blocker

A true blocker is a required dependency, grant, invariant, budget or unresolved consequential fact for a particular action. It becomes a whole-mission stop only when no supported recovery or independently authorized path remains. A diagnostic label is evidence to classify, not permission to bypass or an automatic global stop. Advisory/readiness notices do not revoke the existing operator grant. Required bootstrap/Trajectory context must still be established or repaired through its owner; genuine operation/admission refusals remain in force.

A blocker report must name the exact failed operation, evidence of refusal, supported recovery attempted, affected dependents and independently authorized next work. Without that evidence, a blanket “Focusa is blocking me” is an unsupported diagnosis, not a valid reason to stop or demand renewed permission. Report an advisory or unresolved projection as context to resolve, never as proof that all work is refused. Preserve and report genuine operation failures rather than suppressing them.

| Observation | Correct classification / next step |
|---|---|
| Wrong URL, misspelled command or missing optional file | Verify the advertised route/path first. A wrong-path probe is not a demonstrated consumer outage. |
| Exact-ask mismatch / changed request while a reply was in flight | Input/provenance issue: use the current captured instruction and reject stale adoption; do not ask for consent already granted. |
| Status, journal or presentation write fails | Preserve evidence through a supported alternative; determine whether required authority still holds independently. |
| Job accepted but pending, or reply lost after mutation | Observe exact receipts/effects before replay; not completion, and not permission to duplicate dispatch. |
| Source supports a repair but installed tooling does not advertise it | Establish actual installed support. Use its approved repair/update path; source presence and generic lifecycle flags are not support proof. |
| Advisory/readiness warning, or required project context needs repair | Retain the assignment and its permission. Establish or repair the required bootstrap/Trajectory through supported in-scope recovery; do not ask for the same grant again or claim a blanket stop. |
| Saved project state conflicts with its ledger; a repair returns HTTP 409 | That operation was rejected. Preserve history, inspect the exact conflict and supported recovery, and identify only its affected dependents. Name any genuinely out-of-scope mutation before requesting new permission; the response code alone does not prove broader scope. |
| Scope/attachment/stage/frontier required by the operation is missing | Pause that operation's effects; diagnose the exact gap and reconcile via the owning mechanism. Keep independent admitted work moving. |
| Required entitlement/consent unavailable, unsafe target or exhausted execution budget | Preserve state; perform permitted diagnosis/recovery only. Do not self-issue rights, consume forbidden assets, take over writers or self-renew the budget. |
| No Git push yet | A blocker only when the approved delivery mechanism actually requires the remote; otherwise verify the approved local/development consumer. |
| Static tests pass but the requested active consumer is unverified | The delivery/acceptance stage is unfinished. Do not claim installed, visible or behavioral success. |

## Fast development versus release

Git publication is project-specific. For an approved active development destination, use **change → supported reload/development deployment → consumer test → reconcile → next ready change** promptly. Reuse current verified transport/host/user/mechanism; do not make the operator approve ordinary technical choices again. Some resources reload; compiled services need an approved build/restart or release. Native harness refresh is separate from changing instruction files. A push, compile or watcher configuration does not prove consumption.

This loop grants no new destination, service, package, credentials, paid run or production-binary replacement. Full production Focusa release/install/update retains the signed artifact and canonical release/acceptance path. Source-only, development-runtime, released and installed outcomes are distinct; use the actual requested ceiling and destination.

## Tool and machine-response clarity

An agent-facing response needs: operation status; exact affected scope/revisions; evidence and uncertainty; permitted recovery; exact next operation with known arguments or the precise missing input; recovery exit check; and interrupted action to resume. It must distinguish proposal/support/activation, readiness/admission/dispatch/completion, and reporting failure/mandatory authority failure. Use the owning versioned schemas and descriptors; this guide defines no independent response envelope.

Inspect a bounded expanded response when compact output omits the required fields. Do not infer missing facts from a shortened rendering. A tool catalog is discovery metadata, not a mandatory execution chain. Do not promise a repair operation until installed capability discovery confirms it.

## Preload/template and current-process boundaries

Inspect the selected operation's actual payload and implementation: a profile-only `render`, `verify` or `doctor` can generate a template rather than verify a delivered artifact, exact binding or a running process. A successful profile/template response, listed `checks`, written file or committed preview receipt does not prove scope admission, resource reload or model behavior. Synthetic context placeholders are not project facts. Scoped context selection remains advisory and must not replace explicit current steering with an old Workpoint next-slice. Use actual artifact verification and native refresh/consumer proof for their separate obligations.

## Documentation-first diagnosis

Read the owning documentation and exact installed operation schema before testing. Test the original path on the actual version, harness, and scope; if the docs and the runtime disagree, record the discrepancy rather than guessing. Conclude only what the test proves, distinguishing source, release, and installed behavior. For browser work, read the UIAI Engine guide and operation schema before testing through the registered UIAI adapter; use its diagnostics for failures and rendered pixels for visual claims.

## Coherent publication and acceptance

Update the canonical skill registry/generator, maintained guide/index and owning tool descriptors together. Regenerate project/packaged skills and machine/human tool projections through their existing writers; preserve authored skills and byte-identical mirrors. Discover inventory counts rather than hard-coding them. Validate freshness/parity and links. Approved installation and native refresh are separate from source generation.

Treat live OpenAPI registry parity and cross-harness binding coverage as separate checks. A generated tool may list several HTTP dependencies. A binding with `operation_id: null` is not a canonical REST operation or a grant to invoke it. Inspect its owning tool, route classification, permissions, and installed consumer before adding a binding; some dependencies belong to operator-only or public flows. The [binding regression thresholds](../../config/spec172-agent-binding-ratchet.json) prevent existing coverage from falling; a passing check is not full parity.

Prove the reduced loop with focused producer and real consumer checks, supported cross-version/harness cases and installed evidence. Scenarios: initialized/new/interrupted Genesis; compaction/reload; changed ask versus paraphrased override; changed worktree/attachment; newly discovered in-scope dependency; one failed branch with independent work; lost reply and restart; genuine consent/budget boundary; and partial delivery versus whole-outcome settlement.

Measure valid-work rejection, unnecessary questions/stops, recovery success, unauthorized effects, false completion and cost/latency across named supported agents. Static prose/parity tests alone are not behavioral proof, and unrun scenarios remain explicitly unverified.
