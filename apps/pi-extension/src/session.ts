// Session lifecycle events — ONE handler per event type (merged)
// Spec: §11 (outage audit + backoff), §30 (SSE metacog), §34.2A (instance),
//        §35.1 (auto-frame), §36.4 (resume), §36.5 (fork/tree), §37.5 (flags),
//        §35.8 (session display ownership), §37.9 (Context Core), §37.10 (cross-surface SSE),
//        §38.3 (health toggle)

import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { Text } from "@earendil-works/pi-tui";
import {
  captureResumeRequest, evaluateResumeRequest, readResumeWithPrimaryCompatibility, stampResumeRequest, workpointMatchesCheckout,
} from "./workpoint-request-binding.js";
import { existsSync } from "fs";
import { join } from "path";
import { classifyPiSessionProject, persistedProjectRootFromState } from "./session-classification.js";
import { DaemonRecoveryGate } from "./daemon-recovery-gate.js";
import {
  getAttachmentRuntime,
  focusaFetch,
  focusaPost,
  checkFocusa,
  kickstartFocusaDaemon,
  persistState,
  persistAuthoritativeState,
  getFocusState,
  createPiFrame,
  ensurePiFrame,
  classifyCurrentAsk,
  isNonTaskStatusLikeText,
  isGenericPiFrameForCwd,
  trimFrameText,
  stripQuotedFocusaContext,
  ensureContinuityId,
  adoptPersistedContinuityForSession,
  isProjectRootAuthoritySafe,
  isWorkpointPacketScopedToCurrentSession,
  normalizeWorkpointResumePacketEnvelope,
  refreshTrajectoryClarityLifecycle,
  refreshOntologyContextLifecycle,
  stampWorkpointPacketForCurrentPiSession,
  resetPiSessionScopedState,
  adoptPiProjectRoot,
  resolvePiProjectRootCandidate,
  normalizeProjectRoot,
  confirmPiProjectRoot,
  projectRootConfirmationRequired,
  projectRootConfirmationSummary,
  buildFocusaSessionIdentity,
  syncRuntimeFieldsToScopeStore,
  getActiveWorkpointPacket,
  setActiveWorkpointPacket,
  getActiveWorkpointSummary,
  setActiveWorkpointSummary,
  getLastTrajectoryClarity,
  setLastTrajectoryClarity,
  getLastProjectVerify,
  setLastProjectVerify,
  currentProjectBindingDecision,
  setCurrentProjectBindingDecision,
  setLatestReportSummary,
  getLatestReportSummary,
  getLastProjectRootResolution,
  setLastProjectRootResolution,
  setLastProjectIdentity,
  setTotalCompactions,
  getTurnCount,
  setTurnCount,
  getSessionCwd,
  getContinuityId,
  currentAttachmentKey,
  isSessionBootstrapAttachment,
  promoteCurrentSessionAttachment,
  clearPublishedAttachmentEnvironment,
} from "./state.js";
import {
  COMPACTION_PERSISTENCE_ANCHOR_SCHEMA,
  COMPACTION_PERSISTENCE_ANCHOR_REF_SCHEMA,
  loadPersistedRecoveryState,
} from "./persistence.js";
import { measureNativeSessionPressure, type NativeSessionPressureV1 } from "./session-pressure.js";
import { queueLifecycleAdvisory, queueStartupReceptionistTurn } from "./lifecycle-advisory.js";
import { pushDelta } from "./tools.js";
import { updateNorthStarCard } from "./north-star.js";
import { LifecycleGenerationGuard } from "./lifecycle-guard.js";
import {
  canReuseFreshVerifiedBindingOffline,
  reconcileProjectBindingDecision,
  shouldEmitProjectScopeRecoveryPacket,
  type ProjectBindingDecisionV1,
} from "./project-binding.js";
import { publishScopedStateChange, rehydrateScopedStateChanges } from "./scoped-surface-refresh.js";
import {
  PI_BACKGROUND_COMPLETION_ENTRY_SCHEMA,
  completionEntryData,
  eventTargetsAttachment,
  formatBackgroundCompletion,
  type BackgroundJobVisualEvent,
} from "./background-progress.js";

// §30 + §37.10: SSE connection for metacognitive + cross-surface events
let sseAbort: AbortController | null = null;
let sseReconnectTimer: ReturnType<typeof setTimeout> | null = null;

// docs/165 v2 + #496 — one seed fetch and SSE updates, partitioned by the
// verified AttachmentKey held in AsyncLocalStorage. Unscoped/foreign events are
// inert: no status, widget, notification, or transcript entry.
function bgSeedFromLedger(): void {
  const attachment = currentAttachmentKey();
  if (!attachment || attachment.workstream.continuity_id === "extension-bootstrap") return;
  const base = getAttachmentRuntime().cfg?.focusaApiBaseUrl || "http://127.0.0.1:8787/v1";
  fetch(`${base}/background-jobs?limit=20`)
    .then((r) => r.json())
    .then((data: any) => {
      const visual = getAttachmentRuntime().backgroundJobs;
      for (const job of Array.isArray(data?.jobs) ? data.jobs : []) {
        if (job?.status === "running" && job?.job_id && eventTargetsAttachment(job, attachment)) {
          visual.running.set(String(job.job_id), {
            name: String(job.name || job.job_id),
            startedAt: String(job.started_at || ""),
          });
        }
      }
      renderBgSurfaces();
    })
    .catch(() => {
      // Seed is advisory; the durable scoped SSE envelope remains authoritative.
    });
}

function renderBgSurfaces(): void {
  const runtime = getAttachmentRuntime();
  const ui = runtime.uiCtx;
  if (!ui?.setStatus) return;
  const { running, recent } = runtime.backgroundJobs;
  const last = recent[0];
  if (running.size > 0) {
    const names = [...running.values()]
      .slice(0, 2)
      .map((job) => job.name)
      .join(", ");
    ui.setStatus(
      "focusa-bg",
      `⚙ bg: ${running.size} running${names ? ` (${names})` : ""}${last ? ` · last ${last.name}` : ""}`
    );
  } else if (last) {
    const mark = last.status === "completed" ? "✓" : "✗";
    ui.setStatus("focusa-bg", `⚙ bg idle · last ${last.name} ${mark}`);
  } else {
    ui.setStatus("focusa-bg", undefined);
  }
  if (!ui.setWidget) return;
  if (running.size === 0 && recent.length === 0) {
    ui.setWidget("focusa-bg", undefined);
    return;
  }
  ui.setWidget("focusa-bg", (_tui: unknown, theme: any) => {
    const lines: string[] = [];
    for (const [id, job] of running) {
      lines.push(theme.fg("accent", `⚙ ${job.name}`) + theme.fg("muted", `  ${id.slice(0, 8)} running`));
    }
    for (const job of recent.slice(0, 3)) {
      const mark = job.status === "completed" ? "✓" : "✗";
      const color = job.status === "completed" ? "success" : "error";
      lines.push(
        theme.fg(color, `${mark} ${job.name}`) +
          theme.fg("muted", `  exit ${job.exitCode ?? "?"} · ${job.status}`)
      );
    }
    return { render: () => lines, invalidate: () => {} };
  });
}

function handleBgStarted(event: BackgroundJobVisualEvent): void {
  const attachment = currentAttachmentKey();
  if (!eventTargetsAttachment(event, attachment)) return;
  const jobId = String(event.job_id || "");
  if (!jobId) return;
  getAttachmentRuntime().backgroundJobs.running.set(jobId, {
    name: String(event.name || jobId),
    startedAt: String(event.started_at || ""),
  });
  renderBgSurfaces();
}

function handleBgCompletion(event: BackgroundJobVisualEvent): void {
  const attachment = currentAttachmentKey();
  if (!attachment || !eventTargetsAttachment(event, attachment)) return;
  const entry = completionEntryData(event, attachment);
  const visual = getAttachmentRuntime().backgroundJobs;
  visual.running.delete(entry.job_id);
  visual.recent.unshift({
    name: entry.name,
    status: entry.status,
    exitCode: entry.exit_code,
  });
  if (visual.recent.length > 6) visual.recent.length = 6;
  renderBgSurfaces();

  const rendered = formatBackgroundCompletion(entry, false);
  getAttachmentRuntime().uiCtx?.notify(
    `${rendered.headline}${rendered.details}`,
    rendered.ok ? "info" : "error"
  );
  // appendEntry is durable TUI-only content. Never call `sendMessage`: progress
  // must not enter the model transcript/context.
  getAttachmentRuntime().pi?.appendEntry("focusa-bg-completion", entry);
}
const healthLifecycle = new LifecycleGenerationGuard();

export function nativeSessionPressureOperatorAction(
  pressure: Pick<NativeSessionPressureV1, "recommended_action">
): string | null {
  return pressure.recommended_action === "rollover" ? "/focusa-rollover execute" : null;
}

function refreshNativeSessionPressure(ctx: any, reason: string, entries?: any[]): void {
  const sessionFile = ctx?.sessionManager?.getSessionFile?.();
  const pressure = measureNativeSessionPressure({
    adapter: "pi",
    sessionFile,
    entries,
    live: true,
  });
  getAttachmentRuntime().lastNativeSessionPressure = pressure;
  const operatorAction = nativeSessionPressureOperatorAction(pressure);
  const noticeKey = `${pressure.posture}:${pressure.recommended_action}`;
  if (pressure.recommended_action === "continue") {
    if (getAttachmentRuntime().lastNativeSessionPressureNoticeKey)
      ctx?.ui?.setStatus?.("focusa-pressure", undefined);
    getAttachmentRuntime().lastNativeSessionPressureNoticeKey = "";
  } else if (noticeKey !== getAttachmentRuntime().lastNativeSessionPressureNoticeKey) {
    getAttachmentRuntime().lastNativeSessionPressureNoticeKey = noticeKey;
    const mib = Math.ceil(pressure.session_bytes / (1024 * 1024));
    const actionSuffix = operatorAction ? ` · run ${operatorAction}` : "";
    ctx?.ui?.setStatus?.("focusa-pressure", `native session ${pressure.posture} · ${mib} MiB${actionSuffix}`);
    if (pressure.posture !== "soft_pressure") {
      const actionCopy = operatorAction
        ? `Live /compact cannot shrink this append-only segment. Run ${operatorAction} to checkpoint, seal, migrate, open a new session, and verify resume.`
        : `Required action: ${pressure.recommended_action}.`;
      ctx?.ui?.notify?.(`Focusa native-session pressure: ${pressure.posture}. ${actionCopy}`, "warning");
    }
  }
  if (reason === "session_start" || pressure.recommended_action !== "continue") {
    focusaPost("/telemetry/trace", {
      event_type: "pi_native_session_pressure",
      payload: {
        ...pressure,
        native_session_ref: pressure.native_session_ref === "unavailable" ? "unavailable" : "redacted",
        reason,
      },
    });
  }
}

function markerExistsAtCwd(cwd: string): boolean {
  try {
    return existsSync(join(normalizeProjectRoot(cwd || process.cwd()), ".focusa-project.json"));
  } catch {
    return false;
  }
}

function deferLifecycleAdvisory(ctx: any, key: string, text: string, reason: string): void {
  const sessionId = String(
    ctx?.sessionManager?.getSessionId?.() || getAttachmentRuntime().sessionFrameKey || "no-session"
  );
  getAttachmentRuntime().pendingLifecycleAdvisories[sessionId] = {
    key,
    text,
    reason,
    createdAt: Date.now(),
  };
  persistState();
  if (ctx?.hasUI) {
    ctx.ui.notify(`${text.split("\n")[0]} Details will be attached to your next prompt.`, "warning");
  }
  focusaPost("/telemetry/trace", {
    event_type: "pi_lifecycle_advisory_deferred_to_next_turn",
    payload: {
      session_id: sessionId,
      idempotency_key: key,
      reason,
      outcome: "deferred_to_next_turn",
    },
  });
}

function queueUnboundProjectNag(pi: ExtensionAPI, ctx: any, reason: string): void {
  if (pi.getFlag("--nag-suppress")) return;
  const cwd = normalizeProjectRoot(ctx?.cwd || process.cwd());
  if (markerExistsAtCwd(cwd)) return;
  const inferred = resolvePiProjectRootCandidate(cwd);
  if (inferred.safe === true && inferred.requiresOperatorConfirmation !== true) {
    // A verified parent marker/project root is sufficient. Preserve the Pi cwd
    // as the active working subpath and avoid injecting a false degraded nag.
    return;
  }
  const key = `pi_unbound_project_nag:${getAttachmentRuntime().sessionFrameKey || "no-session"}:${cwd}`;
  if (getAttachmentRuntime().vitalInfoPrompted[key]) return;
  const prompt = [
    "Focusa project not bound: no .focusa-project.json marker found at this Pi session cwd.",
    `cwd: ${cwd}`,
    "Bind this existing repository:",
    `focusa init --quickstart --project-root ${JSON.stringify(cwd)} --json`,
    "Success must report the .focusa-project.json marker and one next action before HLT/Workpoint guidance.",
    "For a remote checkout instead: focusa onboard --remote <git-url> --project-root <path>",
    "Suppress for this session with --nag-suppress when intentionally working unbound.",
  ].join("\n");
  focusaPost("/telemetry/trace", {
    event_type: "pi_unbound_project_nag",
    payload: { reason, cwd, session_id: getAttachmentRuntime().sessionFrameKey, suppressed: false },
  });
  const outcome = queueLifecycleAdvisory(pi, ctx, {
    advisoryKey: key,
    advisoryKind: "unbound_project",
    title: "Focusa project is not bound at this Pi session cwd.",
    content: prompt,
    reason,
    projectRoot: cwd,
    sessionId: getAttachmentRuntime().sessionFrameKey,
  });
  getAttachmentRuntime().vitalInfoPrompted[key] = Date.now();
  persistState();
  focusaPost("/telemetry/trace", {
    event_type: "pi_unbound_project_advisory_outcome",
    payload: {
      reason,
      cwd,
      session_id: getAttachmentRuntime().sessionFrameKey,
      outcome,
      trigger_turn: false,
    },
  });
}

function vitalPromptSurfaceEnabled(surface: string): boolean {
  const raw = String(
    getAttachmentRuntime().cfg?.vitalInfoPromptSurfaces || "project_root,workpoint,trajectory"
  );
  return raw
    .split(",")
    .map((part) => part.trim())
    .includes(surface);
}

type WorkpointDraft = {
  label?: string;
  mission: string;
  next_slice: string;
  action_type?: string;
  target_ref?: string;
  confidence?: "low" | "medium" | "verified";
};

async function ensureLowConfidenceWorkpoint(reason: string, draft?: WorkpointDraft): Promise<void> {
  if (!getAttachmentRuntime().focusaAvailable) return;
  if (!isProjectRootAuthoritySafe(getSessionCwd() || process.cwd())) return;
  const mission =
    draft?.mission ||
    getAttachmentRuntime().currentAsk?.text ||
    getAttachmentRuntime().activeFrameGoal ||
    getAttachmentRuntime().lastFocusSnapshot.intent ||
    getAttachmentRuntime().lastFocusSnapshot.currentFocus;
  const nextSlice =
    draft?.next_slice ||
    getAttachmentRuntime().lastFocusSnapshot.currentFocus ||
    getAttachmentRuntime().activeFrameGoal ||
    getAttachmentRuntime().currentAsk?.text;
  if (!mission && !nextSlice) return;
  await focusaFetch("/workpoint/checkpoint", {
    method: "POST",
    body: JSON.stringify({
      mission: mission || "Pi session resume",
      next_slice: nextSlice || "Resume from low-confidence session state and immediately refine Workpoint.",
      checkpoint_reason: reason === "session_start" ? "session_start" : "session_resume",
      confidence: draft?.confidence || "low",
      canonical: true,
      promote: true,
      continuity_id: ensureContinuityId(getSessionCwd() || process.cwd()),
      session_id: getAttachmentRuntime().sessionFrameKey,
      project_root: getSessionCwd() || process.cwd(),
      source_turn_id: `pi-turn-${getTurnCount()}`,
      action_intent: {
        action_type: draft?.action_type || "resume_workpoint",
        target_ref:
          draft?.target_ref ||
          getAttachmentRuntime().activeFrameId ||
          getAttachmentRuntime().sessionFrameKey ||
          "pi-session",
        verification_hooks: ["low-confidence checkpoint created because no active workpoint existed"],
        status: "needs_refinement",
      },
    }),
  }).catch(() => null);
}

async function refreshSessionWorkpointPacket(
  reason: string, lifecycleIsCurrent: () => boolean = () => true
): Promise<void> {
  if (!lifecycleIsCurrent() || !getAttachmentRuntime().focusaAvailable) return;
  if (!isProjectRootAuthoritySafe(getSessionCwd() || process.cwd())) {
    setActiveWorkpointPacket(null);
    setActiveWorkpointSummary("");
    return;
  }
  try {
    const currentAsk = String(getAttachmentRuntime().currentAsk?.text || "").trim();
    const continuityId = ensureContinuityId(getSessionCwd() || process.cwd());
    const requestBinding = captureResumeRequest(getAttachmentRuntime(), currentAsk);
    if (requestBinding.bindingDecision && !requestBinding.workingSubpathId) return;
    const packet = await readResumeWithPrimaryCompatibility(requestBinding, getAttachmentRuntime, {
      mode: "compact_prompt",
      continuity_id: continuityId,
      session_id: getAttachmentRuntime().sessionFrameKey,
      project_root: getSessionCwd() || process.cwd(),
      working_subpath_id: requestBinding.workingSubpathId,
      current_ask: currentAsk || undefined,
    }, body => focusaFetch("/workpoint/resume", { method: "POST", body: JSON.stringify(body) }));
    if (!lifecycleIsCurrent()) return;
    const requestVerdict = evaluateResumeRequest(packet, requestBinding, getAttachmentRuntime());
    if (requestVerdict.reason === "resume_request_changed" ||
        requestVerdict.reason === "resume_evaluated_different_ask") {
      // A late response must not replace or clear a newer session's packet.
      focusaPost("/telemetry/trace", {
        event_type: "workpoint_resume_rejected_stale_current_ask",
        payload: { reason: requestVerdict.reason, workpoint_id: packet?.workpoint_id },
      });
      return;
    }
    if (packet?.status === "rejected_scope_mismatch") {
      setActiveWorkpointPacket(null);
      setActiveWorkpointSummary("");
      return;
    }
    if (packet?.status === "completed") {
      const candidate = normalizeWorkpointResumePacketEnvelope(packet);
      if (
        !requestVerdict.accepted ||
        packet?.action_authority_for_current_ask !== true ||
        packet?.matches_current_ask_scope === false ||
        !isWorkpointPacketScopedToCurrentSession(candidate)
      ) {
        setActiveWorkpointPacket(null);
        setActiveWorkpointSummary("");
        focusaPost("/telemetry/trace", {
          event_type: "workpoint_resume_rejected_stale_current_ask",
          payload: {
            reason,
            workpoint_id: packet?.workpoint_id,
            action_authority_for_current_ask: packet?.action_authority_for_current_ask,
            matches_current_ask_scope: packet?.matches_current_ask_scope,
          },
        });
        return;
      }
      setActiveWorkpointPacket(stampWorkpointPacketForCurrentPiSession(
        stampResumeRequest(candidate, requestBinding)
      ));
      setActiveWorkpointSummary(
        packet.rendered_summary || packet.resume_packet_v2?.rendered_summary || packet.next_step_hint || ""
      );
      getAttachmentRuntime().lastWorkpointUpdate = Date.now();
      focusaPost("/telemetry/trace", {
        event_type: "workpoint_resume_packet_loaded",
        payload: { reason, workpoint_id: packet.workpoint_id, canonical: packet.canonical },
      });
    }
  } catch {
    /* best effort */
  }
}

async function promptForConfirmedProjectRoot(
  ctx: any,
  proposedRoot: string,
  reason: string
): Promise<string | null> {
  if (!vitalPromptSurfaceEnabled("project_root")) return proposedRoot;
  if (!projectRootConfirmationRequired(proposedRoot)) return proposedRoot;
  const mode = getAttachmentRuntime().cfg?.vitalInfoPromptMode || "prompt";
  const summary = projectRootConfirmationSummary(proposedRoot);
  focusaPost("/telemetry/trace", {
    event_type: "pi_vital_project_root_agent_inference_required",
    payload: {
      reason,
      project_root: proposedRoot,
      summary,
      mode,
      session_id: getAttachmentRuntime().sessionFrameKey,
    },
  });
  return null;
}

function queueProjectIdentityBootstrapTurn(
  pi: ExtensionAPI,
  ctx: any,
  proposedRoot: string,
  reason: string
): void {
  if (!getAttachmentRuntime().focusaAvailable || !vitalPromptSurfaceEnabled("project_root")) return;
  if (reason !== "session_project_mismatch" && !projectRootConfirmationRequired(proposedRoot)) return;
  const key = `project_identity_bootstrap:${getAttachmentRuntime().sessionFrameKey || "no-session"}:${normalizeProjectRoot(ctx?.cwd || proposedRoot || process.cwd())}`;
  if (getAttachmentRuntime().vitalInfoPrompted[key]) return;
  const summary = projectRootConfirmationSummary(proposedRoot);
  const prompt = [
    "Resolve project identity only when the requested action requires it. Do not start project setup for an authorized ad hoc read, investigation, or conversation.",
    `Current detected root is unsafe/unconfirmed: ${summary}`,
    "For project-required actions, use Focusa and repository evidence to verify the exact candidate before seeking clarification.",
    "If cwd is broad like /root, inspect the session/project context and likely repo folders before asking.",
    "Ask which project to bind only when the ambiguity blocks the requested action; different repositories may be read without selecting one as the session project.",
    "Do not show modal/select/input UI. Do not perform durable project-aware writes until identity is verified.",
  ].join("\n");
  const outcome = queueLifecycleAdvisory(pi, ctx, {
    advisoryKey: key,
    advisoryKind: "project_identity_bootstrap",
    title: "Focusa needs a verified project root before project-aware writes.",
    content: prompt,
    reason,
    projectRoot: proposedRoot,
    sessionId: getAttachmentRuntime().sessionFrameKey,
  });
  getAttachmentRuntime().vitalInfoPrompted[key] = Date.now();
  persistState();
  focusaPost("/telemetry/trace", {
    event_type: "pi_vital_project_root_advisory_outcome",
    payload: {
      reason,
      project_root: proposedRoot,
      session_id: getAttachmentRuntime().sessionFrameKey,
      outcome,
      trigger_turn: false,
    },
  });
}

type TrajectoryGoalDraft = {
  long_term_goal: string;
  desired_end_state: string;
  short_term_goal?: string;
  current_state?: string;
  goal_source?: string;
  supersession_evidence_refs?: string[];
};

function projectNameFromRoot(projectRoot: string): string {
  return (
    String(projectRoot || "project")
      .split("/")
      .filter(Boolean)
      .pop() || "project"
  );
}

function cleanTrajectorySeed(value: unknown): string {
  return trimFrameText(
    stripQuotedFocusaContext(
      String(value || "")
        .replace(/\s+/g, " ")
        .trim()
    ),
    220
  );
}

function currentAskForProject(projectRoot: string): string {
  const ask: any = getAttachmentRuntime().currentAsk;
  if (!ask?.text) return "";
  if (ask.sessionId && ask.sessionId !== getAttachmentRuntime().sessionFrameKey) return "";
  if (ask.projectRoot && adoptPiProjectRoot(ask.projectRoot) !== projectRoot) return "";
  if (ask.continuityId && getContinuityId() && ask.continuityId !== getContinuityId()) return "";
  return cleanTrajectorySeed(ask.text);
}

function trajectoryClarityForProject(projectRoot: string): any | null {
  const clarity: any = getLastTrajectoryClarity() || null;
  if (!clarity) return null;
  if (clarity.project_root && adoptPiProjectRoot(clarity.project_root) !== projectRoot) return null;
  if (clarity.continuity_id && getContinuityId() && clarity.continuity_id !== getContinuityId()) return null;
  if (
    clarity.session_id &&
    getAttachmentRuntime().sessionFrameKey &&
    clarity.session_id !== getAttachmentRuntime().sessionFrameKey &&
    clarity.fallback_prior_project_trajectory !== true
  )
    return null;
  return clarity;
}

function scopedWorkpointSeed(projectRoot: string): string {
  const packet: any = isWorkpointPacketScopedToCurrentSession(getActiveWorkpointPacket())
    ? getActiveWorkpointPacket()
    : null;
  if (!packet) return "";
  if (packet.project_root && adoptPiProjectRoot(packet.project_root) !== projectRoot) return "";
  return cleanTrajectorySeed(packet.mission || packet.next_slice);
}

function trajectoryDraftOptions(
  projectRoot: string
): Array<{ label: string; draft: TrajectoryGoalDraft | null }> {
  const projectName = projectNameFromRoot(projectRoot);
  const ask = currentAskForProject(projectRoot);
  const workpointMission = scopedWorkpointSeed(projectRoot);
  const seed = ask || workpointMission || `Improve ${projectName}`;
  const short = ask || workpointMission || `Continue ${projectName} work`;
  const current = "Current verified state unclear";
  const repoGoal = `Improve and verify ${projectName} as the active project`;
  return [
    {
      // Spec 125 §8.3: candidate from project evidence — requires confirmation.
      label: `A) Candidate from project evidence — requires confirmation`,
      draft: {
        long_term_goal: repoGoal,
        desired_end_state: `${projectName} is verified, onboarding-ready, and has evidence-backed trajectory`,
        short_term_goal: short,
        current_state: current,
        goal_source: "project_evidence_candidate",
      },
    },
    {
      // Spec 125 §8.3: candidate from current ask — requires confirmation.
      label: `B) Candidate from current ask — requires confirmation`,
      draft: {
        long_term_goal: seed,
        desired_end_state: `Completed and verified: ${seed}`,
        short_term_goal: short,
        current_state: current,
        goal_source: "current_ask_candidate",
      },
    },
    {
      // Spec 125 §8.3: candidate from Workpoint gap — cannot define HLT alone.
      label: `C) Candidate from Workpoint gap — cannot define HLT alone`,
      draft: {
        long_term_goal: workpointMission || `Advance ${projectName} workpoint mission`,
        desired_end_state: `Workpoint mission completed with evidence`,
        short_term_goal: short,
        current_state: current,
        goal_source: "workpoint_gap_candidate",
      },
    },
    {
      // Spec 125 §8.3: restore previous valid HLT — preferred when available.
      label: `D) Restore previous valid HLT — preferred when available`,
      // The history owner supplies the accepted wording only after selection.
      draft: null,
    },
    {
      // Spec 125 §8.3: custom HLT / desired end state.
      label: `E) Custom HLT / desired end state`,
      draft: null,
    },
    {
      // Spec 125 §8.3: skip — leaves HLT_REQUIRED warning active.
      label: `F) Skip — leaves HLT_REQUIRED warning active`,
      draft: null,
    },
  ];
}

function workpointDraftOptions(projectRoot: string): Array<{ label: string; draft: WorkpointDraft | null }> {
  const projectName = projectNameFromRoot(projectRoot);
  const ask = currentAskForProject(projectRoot);
  const clarity = trajectoryClarityForProject(projectRoot);
  const trajectoryShort = cleanTrajectorySeed(clarity?.short_term_goal || clarity?.active_gap);
  const focus = "";
  const frameGoal = "";
  const mission = ask || trajectoryShort || `Continue ${projectName} work`;
  const next = ask || trajectoryShort || `Identify next useful ${projectName} action`;
  return [
    {
      label: `A) Current task checkpoint — ${mission}`,
      draft: {
        mission,
        next_slice: next,
        action_type: "resume_current_task",
        target_ref:
          getAttachmentRuntime().activeFrameId || getAttachmentRuntime().sessionFrameKey || "pi-session",
        confidence: "low",
      },
    },
    {
      label: `B) Trajectory gap follow-up — ${trajectoryShort || next}`,
      draft: {
        mission: trajectoryShort || mission,
        next_slice: trajectoryShort || next,
        action_type: "trajectory_gap_followup",
        target_ref: "trajectory_gap",
        confidence: "low",
      },
    },
    {
      label: "C) Verify first — collect proof before changing code",
      draft: {
        mission: `Verify ${projectName} current state before acting`,
        next_slice: "Run bounded verification and link evidence before committing to implementation",
        action_type: "verify_current_state",
        target_ref: projectRoot,
        confidence: "low",
      },
    },
    { label: "D) Skip for now", draft: null },
    { label: "E) Custom edit (typing)", draft: null },
  ];
}

function parseWorkpointEditor(text: string): WorkpointDraft | null {
  const raw = String(text || "").trim();
  if (!raw) return null;
  const value = (label: string) => {
    const match = raw.match(new RegExp(`^${label}:\\s*(.+)$`, "im"));
    return String(match?.[1] || "").trim();
  };
  const mission = value("MISSION");
  const next_slice = value("NEXT_SLICE");
  if (!mission || !next_slice) return null;
  return {
    mission,
    next_slice,
    action_type: value("ACTION_TYPE") || "resume_workpoint",
    target_ref: value("TARGET_REF") || undefined,
    confidence: "low",
  };
}

function parseTrajectoryEditor(text: string): TrajectoryGoalDraft | null {
  const raw = String(text || "").trim();
  if (!raw) return null;
  const value = (label: string) => {
    const match = raw.match(new RegExp(`^${label}:\\s*(.+)$`, "im"));
    return String(match?.[1] || "").trim();
  };
  const long_term_goal = value("LONG_TERM_GOAL");
  const desired_end_state = value("DESIRED_END_STATE");
  if (!long_term_goal || !desired_end_state) return null;
  return {
    long_term_goal,
    desired_end_state,
    short_term_goal: value("SHORT_TERM_GOAL") || undefined,
    current_state: value("CURRENT_STATE") || undefined,
  };
}

async function promptForProjectVerifyIfNeeded(
  pi: ExtensionAPI,
  ctx: any,
  projectRoot: string,
  reason: string
): Promise<ProjectBindingDecisionV1> {
  const mode = getAttachmentRuntime().cfg?.vitalInfoPromptMode || "prompt";
  const promptEnabled = vitalPromptSurfaceEnabled("project_verify") && mode !== "off";
  const previous = currentProjectBindingDecision();
  const rootSafe = isProjectRootAuthoritySafe(projectRoot);
  const payload = {
    cwd: ctx?.cwd || projectRoot,
    project_root: projectRoot,
    persisted_project_root: previous?.selected_project_root,
  };
  const res = rootSafe
    ? await focusaFetch("/project/verify", { method: "POST", body: JSON.stringify(payload) }).catch(
        () => null
      )
    : null;
  const status = String(
    res?.project_identity?.status || res?.status || (rootSafe ? "unavailable" : "unsafe")
  );
  const verified = res?.verification?.verified === true || res?.canonical === true;
  const candidates = Array.isArray(res?.binding_candidates)
    ? res.binding_candidates
    : [
        {
          project_root: projectRoot,
          score: verified ? 1000 : 700,
          sources: [verified ? "project_verify" : "pi_detected_project_root"],
          markers: [],
        },
      ];
  const recoveryRef = `project-scope-recovery:${getAttachmentRuntime().sessionFrameKey || "no-session"}`;
  const decision = reconcileProjectBindingDecision({
    selectedProjectRoot: projectRoot,
    selectedWorktreeRoot: res?.project_identity?.active_worktree_root,
    verifiedWorkingSubpathId: res?.project_identity?.working_context?.working_subpath?.working_subpath_id,
    canonicalParentRoot: res?.project_identity?.canonical_parent_root || res?.project_root,
    continuityId: ensureContinuityId(projectRoot),
    candidates,
    ambiguous: res?.binding_decision?.ambiguous === true || status === "ambiguous_project_binding",
    selectedRootSafe: rootSafe,
    verificationCanonical: verified,
    verificationStatus: status,
    daemonAvailable: res !== null,
    evidenceFreshness: verified ? "current" : res ? "unknown" : "stale",
    repoFingerprint: res?.project_identity?.repo_fingerprint,
    projectFingerprint: res?.project_identity?.project_fingerprint,
    rejectionReasons: verified
      ? []
      : [String(res?.verification?.required_recovery || "project_verify_not_canonical")],
    recoveryPacketRef: recoveryRef,
    previousDecision: previous,
  });
  setCurrentProjectBindingDecision(decision);
  setLastProjectVerify({ ...(res || {}), binding_decision_v1: decision });
  if (decision.state === "BOUND") {
    getAttachmentRuntime().projectBindingTelemetry.automatic_resolution_count += 1;
    ctx.ui.setWidget("focusa-vital", undefined);
    focusaPost("/telemetry/trace", {
      event_type: "pi_project_binding_bound",
      payload: {
        reason,
        decision_id: decision.decision_id,
        evidence_revision: decision.evidence_revision,
        status,
      },
    });
    persistState();
    return decision;
  }

  const blockedReason = decision.rejection_reasons[0] || "scope_recovery_required";
  getAttachmentRuntime().projectBindingTelemetry.blocked_write_reasons[blockedReason] =
    (getAttachmentRuntime().projectBindingTelemetry.blocked_write_reasons[blockedReason] || 0) + 1;
  if (promptEnabled) {
    ctx.ui.setWidget(
      "focusa-vital",
      [
        `🧭 Focusa project binding: ${decision.state}`,
        `capability=${decision.permitted_capability_tier}; status=${status}`,
        "Conversation and diagnosis continue; project writes wait for canonical verification.",
      ],
      { placement: "belowEditor" }
    );
    const startupBlocked = reason === "session_start" || reason === "session_project_mismatch";
    if (startupBlocked) {
      const runtime = getAttachmentRuntime();
      const sessionId = runtime.sessionFrameKey;
      queueStartupReceptionistTurn(pi, ctx, {
        advisoryKey: `${recoveryRef}:receptionist:${getAttachmentRuntime().sessionFrameKey || "no-session"}`,
        advisoryKind: "startup_receptionist",
        title: "Focusa is helping orient this session",
        content: [
          "Act as Focusa's warm, environment-aware receptionist for an opened Pi session; never assume the operator is new to Focusa because trajectory or project state is missing.",
          "Before replying, refresh canonical operator awareness (preferred address, timezone, and current local time) using available agent-kb/operator context; never expose private details.",
          `In the background, perform a bounded read-only scan of the current directory, nearby project markers, known workspace roots, and recent verified Focusa project candidates. Search candidate workspace directories at least two levels deep, cap results at 20, and exclude dependency/build/cache/system trees such as .git, node_modules, target, vendor, cache, proc, sys, and dev. The coding agent launched from ${projectRoot || "an unknown directory"}; this launch location is not project intent, consent to bind Focusa, or proof that a project lives there. Project writes are not yet verified.`,
          "Use bounded predictive analysis to distinguish: continue an existing project, start a new project, jump directly to a task without setup, conversation-only help, or an optional quick guided orientation.",
          "A missing trajectory means only that trajectory is not configured; it does not mean the operator or project is new.",
          "Older Focusa projects may have no current project marker. Treat a missing marker as weak evidence only: inspect git identity/remotes, Beads, prior Pi sessions, persisted Workpoints, aliases, and legacy Focusa state before suggesting a new project.",
          "Never initialize, migrate, or add a project marker automatically during reception; explain any likely legacy-project match and ask before mutation.",
          "Your first emitted assistant text—before any planning narration or tool call—must immediately acknowledge the operator with an appropriate local-time greeting and preferred address, and say in one sentence what you are checking while they wait.",
          "After that acknowledgement, summarize any likely project match in one plain sentence when evidence is available.",
          "Use plain language only—do not mention HLT, MLG, STG, Workpoint, frontier, quarantine, scope envelopes, or internal Focusa mechanics.",
          "Do not echo internal Focusa advisories, tool routing, packet text, warnings, or planning scratchwork to the operator.",
          "During reception, do not call north-star, utility-card, Workpoint, Trajectory, or broad Focusa bootstrap tools. Use bounded read-only environment/directory inspection first; use project identity only for a specific evidence-backed candidate.",
          "If the operator already gave a clear, bounded task, follow it without a setup question. Keep the working objective and its restrictions in view; proceed with permitted read-only work even if no project is bound.",
          "If the operator wants a new project, ask where they want it. Offer two or three evidence-backed base-directory suggestions discovered from the environment, briefly flag system or broad home directories that are poor project homes, and always leave a custom path open without being overbearing.",
          "Do not bind Focusa to cwd or initialize any directory merely because Pi started there.",
          "The optional guided setup is a brief conversational CRIST-style experience, but never name internal frameworks or require it before ordinary help.",
          "Ask one tailored question only if there is no actionable request or a consequential ambiguity remains. Offer choices without forcing setup.",
          "Neither a clear request nor a project match grants durable project changes: require verified scope and authorization for the exact effect.",
        ].join("\n"),
        reason: blockedReason,
        projectRoot,
        sessionId,
      }, {
        isCurrent: () => getAttachmentRuntime() === runtime &&
          runtime.sessionFrameKey === sessionId && !runtime.currentAsk?.text.trim(),
        beforeDispatch: () => {
          runtime.startupReceptionistActive = true;
          runtime.startupReceptionistStartedAt = Date.now();
          runtime.startupReceptionistPreviousThinkingLevel = String(pi.getThinkingLevel?.() || "");
          pi.setThinkingLevel?.("off");
        },
      });
    } else if (shouldEmitProjectScopeRecoveryPacket(previous, decision)) {
      queueLifecycleAdvisory(pi, ctx, {
        advisoryKey: recoveryRef,
        advisoryKind: "project_scope_recovery",
        title: `Focusa project binding is ${decision.state}`,
        content: [
          `ProjectBindingDecisionV1=${decision.decision_id}`,
          `state=${decision.state}; capability=${decision.permitted_capability_tier}`,
          "Run focusa_project_identity, then focusa_project_verify, then resume or checkpoint the Workpoint.",
          "Do not perform durable project-aware writes until state=BOUND.",
        ].join("\n"),
        reason: blockedReason,
        projectRoot,
        sessionId: getAttachmentRuntime().sessionFrameKey,
      });
    }
  }
  focusaPost("/telemetry/trace", {
    event_type: "pi_project_binding_recovery_required",
    payload: {
      reason,
      decision_id: decision.decision_id,
      state: decision.state,
      capability: decision.permitted_capability_tier,
      evidence_revision: decision.evidence_revision,
      blocked_write_reason: blockedReason,
    },
  });
  persistState();
  return decision;
}

async function promptForWorkpointIfNeeded(ctx: any, projectRoot: string, reason: string): Promise<boolean> {
  const mode = getAttachmentRuntime().cfg?.vitalInfoPromptMode || "prompt";
  if (
    !vitalPromptSurfaceEnabled("workpoint") ||
    mode !== "prompt" ||
    !isProjectRootAuthoritySafe(projectRoot) ||
    getActiveWorkpointPacket()
  )
    return false;
  const mission =
    getAttachmentRuntime().currentAsk?.text ||
    getAttachmentRuntime().activeFrameGoal ||
    getAttachmentRuntime().lastFocusSnapshot.intent ||
    getAttachmentRuntime().lastFocusSnapshot.currentFocus;
  const nextSlice =
    getAttachmentRuntime().lastFocusSnapshot.currentFocus ||
    getAttachmentRuntime().activeFrameGoal ||
    getAttachmentRuntime().currentAsk?.text;
  if (!mission && !nextSlice) return false;
  const key = `workpoint:${projectRoot}:${reason}`;
  if (getAttachmentRuntime().vitalInfoPrompted[key]) return false;
  getAttachmentRuntime().vitalInfoPrompted[key] = Date.now();
  persistState();
  if (typeof ctx.ui?.select !== "function") {
    ctx.ui?.notify?.("Focusa Workpoint prompt skipped: Pi UI select is unavailable.", "warning");
    focusaPost("/telemetry/trace", {
      event_type: "pi_vital_workpoint_prompt_unavailable",
      payload: { reason, project_root: projectRoot, missing_ui: "select" },
    });
    return false;
  }
  const options = workpointDraftOptions(projectRoot);
  const choice = await ctx.ui.select(
    "Focusa Workpoint is missing — choose a checkpoint draft",
    options.map((option) => option.label)
  );
  if (!choice || String(choice).startsWith("D)")) return false;
  let draft = options.find((option) => option.label === choice)?.draft || null;
  if (String(choice).startsWith("E)")) {
    const seed = options[0]?.draft;
    const template = [
      `MISSION: ${seed?.mission || ""}`,
      `NEXT_SLICE: ${seed?.next_slice || ""}`,
      `ACTION_TYPE: ${seed?.action_type || "resume_workpoint"}`,
      `TARGET_REF: ${seed?.target_ref || "pi-session"}`,
    ].join("\n");
    const edited = await ctx.ui.editor("Define Focusa Workpoint", template);
    draft = parseWorkpointEditor(String(edited || ""));
    if (!draft) {
      ctx.ui.notify("Workpoint not saved: MISSION and NEXT_SLICE are required.", "warning");
      return false;
    }
  }
  if (!draft) return false;
  await ensureLowConfidenceWorkpoint(reason, draft);
  await refreshSessionWorkpointPacket(`${reason}_operator_selected_workpoint`);
  return Boolean(getActiveWorkpointPacket());
}

async function promptForTrajectoryIfNeeded(
  ctx: any, projectRoot: string, reason: string, lifecycleIsCurrent: () => boolean
): Promise<void> {
  if (!lifecycleIsCurrent()) return;
  const mode = getAttachmentRuntime().cfg?.vitalInfoPromptMode || "prompt";
  if (
    !vitalPromptSurfaceEnabled("trajectory") ||
    mode !== "prompt" ||
    !isProjectRootAuthoritySafe(projectRoot)
  )
    return;
  const clarity: any = trajectoryClarityForProject(projectRoot) || {};
  const priorProjectFallbackLoaded =
    clarity.fallback_prior_project_trajectory === true &&
    Boolean(clarity.long_term_goal || clarity.desired_end_state || clarity.trajectory_id);
  if (priorProjectFallbackLoaded) {
    focusaPost("/telemetry/trace", {
      event_type: "pi_trajectory_prompt_suppressed_prior_project_fallback",
      payload: {
        reason,
        project_root: projectRoot,
        continuity_id: getContinuityId() || null,
        session_id: getAttachmentRuntime().sessionFrameKey || null,
        trajectory_id: clarity.trajectory_id || null,
        fallback_source_continuity_id: clarity.fallback_source_continuity_id || null,
      },
    });
    return;
  }
  const status = String(clarity.status || "unknown");
  const action = String(clarity.recommended_action || "unknown");
  const unclear =
    ["unknown", "unclear", "not_found", "not_set", "missing"].includes(status) ||
    /define_goal|operator_required/.test(action);
  const key = `trajectory:${projectRoot}:${getContinuityId() || "no-continuity"}:${getAttachmentRuntime().sessionFrameKey || "no-session"}:${status}:${action}`;
  if (!unclear || getAttachmentRuntime().vitalInfoPrompted[key]) return;
  getAttachmentRuntime().vitalInfoPrompted[key] = Date.now();
  persistState();
  const promptRuntime = getAttachmentRuntime();
  const promptAttachment = currentAttachmentKey();
  const promptAsk = promptRuntime.currentAsk;
  const promptAskText = String(promptAsk?.text || "");
  const promptContinuity = getContinuityId();
  const promptSession = promptRuntime.sessionFrameKey;
  const promptStillCurrent = () =>
    lifecycleIsCurrent() &&
    getAttachmentRuntime() === promptRuntime &&
    currentAttachmentKey() === promptAttachment &&
    getAttachmentRuntime().currentAsk === promptAsk &&
    String(getAttachmentRuntime().currentAsk?.text || "") === promptAskText &&
    getAttachmentRuntime().sessionFrameKey === promptSession &&
    getContinuityId() === promptContinuity;
  const options = trajectoryDraftOptions(projectRoot);
  const choice = await ctx.ui.select(
    "Focusa trajectory is not set — choose a draft",
    options.map((option) => option.label)
  );
  if (!choice || !promptStillCurrent()) return;
  let parsed = options.find((option) => option.label === choice)?.draft || null;
  let restoreContinuity = "";
  if (String(choice).startsWith("D)")) {
    const attachedScope = promptAttachment?.workstream;
    const attachedContinuity = String(attachedScope?.continuity_id || "").trim();
    // Missing trajectory data may clear its mutable continuity projection. The
    // verified current SDK attachment still scopes this recovery read; it does
    // not grant goal-write authority or permit another actor/project's history.
    if (
      promptAttachment?.session_id !== ctx.sessionManager?.getSessionId?.() ||
      attachedScope?.root_scope.scope_kind !== "project" ||
      attachedScope.root_scope.root_path !== projectRoot ||
      !attachedContinuity || attachedContinuity === "extension-bootstrap" ||
      (promptContinuity && promptContinuity !== attachedContinuity)
    ) {
      ctx.ui.notify("The previous goal cannot be read before this project's session is verified. Nothing was changed.", "warning");
      return;
    }
    restoreContinuity = attachedContinuity;
    const query = new URLSearchParams({ project_root: projectRoot, continuity_id: restoreContinuity, limit: "50" });
    const history = await focusaFetch(`/hlt/history?${query}`).catch(() => null);
    if (!promptStillCurrent()) return;
    if (history?.status !== "completed" || !Array.isArray(history.entries)) {
      ctx.ui.notify("The previous goal could not be read. Nothing was changed.", "warning");
      return;
    }
    if (Array.isArray(history.entries) && history.entries.length > 1 && history.entries_order !== "newest_first") {
      ctx.ui.notify("The daemon cannot confirm newest-first goal history. Nothing was changed.", "warning");
      return;
    }
    const previous = Array.isArray(history.entries) ? history.entries[0] : null;
    if (!previous) {
      ctx.ui.notify("No previous accepted goal was found for this project. Nothing was changed.", "warning");
      return;
    }
    if (
      history.project_root !== projectRoot || history.continuity_id !== restoreContinuity ||
      previous.project_root !== projectRoot || previous.continuity_id !== restoreContinuity ||
      typeof previous.event_id !== "string" || !previous.event_id.trim() ||
      typeof previous.new_hlt !== "string" || !previous.new_hlt.trim() ||
      history.latest_valid_for_continuity !== previous.new_hlt
    ) {
      ctx.ui.notify("The previous-goal history does not match this project's latest accepted goal. Nothing was changed.", "warning");
      return;
    }
    parsed = {
      long_term_goal: previous.new_hlt,
      // HLT history stores the accepted goal, not an invented end-state template.
      desired_end_state: previous.new_hlt,
      goal_source: "previous_valid_fallback",
      supersession_evidence_refs: [`hlt-history-event:${previous.event_id}`],
    };
  }
  if (String(choice).startsWith("E)")) {
    const seed = options[0]?.draft;
    const template = [
      `LONG_TERM_GOAL: ${seed?.long_term_goal || ""}`,
      `DESIRED_END_STATE: ${seed?.desired_end_state || ""}`,
      `SHORT_TERM_GOAL: ${seed?.short_term_goal || ""}`,
      `CURRENT_STATE: ${seed?.current_state || ""}`,
    ].join("\n");
    const edited = await ctx.ui.editor("Define Focusa trajectory", template);
    parsed = parseTrajectoryEditor(String(edited || ""));
    if (!parsed) {
      ctx.ui.notify("Trajectory not saved: LONG_TERM_GOAL and DESIRED_END_STATE are required.", "warning");
      return;
    }
  }
  if (!parsed) return;
  const selectedContinuity = restoreContinuity || ensureContinuityId(projectRoot);
  const body = {
    ...parsed,
    project_root: projectRoot,
    continuity_id: selectedContinuity,
    session_id: getAttachmentRuntime().sessionFrameKey,
    goal_source: parsed.goal_source || "operator_selected_inference",
    operator_confirmed: true,
    current_ask: promptAskText || String(choice),
    session_identity: await buildFocusaSessionIdentity(projectRoot, "manual", {
      continuityId: selectedContinuity,
      sessionId: getAttachmentRuntime().sessionFrameKey,
    }),
  };
  if (!promptStillCurrent()) return;
  const res = await focusaFetch("/trajectory/define-goal", {
    method: "POST",
    body: JSON.stringify(body),
  }).catch(() => null);
  if (!promptStillCurrent()) return;
  if (res?.canonical === true || res?.persisted === true) {
    ctx.ui.notify("Focusa trajectory defined for this project.", "info");
    await refreshTrajectoryClarityLifecycle(`${reason}_trajectory_defined`, projectRoot);
    await refreshOntologyContextLifecycle(`${reason}_ontology_refreshed`);
    persistState();
  } else {
    ctx.ui.notify(
      `Trajectory define_goal did not persist: ${res?.failure_class || res?.status || "unknown"}`,
      "warning"
    );
  }
}

function seedCurrentAskFromPersistedState(ctx: any, data: any) {
  // session_start clears prior input before asynchronous binding. Any input
  // captured since that boundary wins, including empty/meta steering.
  if (getAttachmentRuntime().currentAsk) return;
  const restoredAsk = data?.currentAsk;
  // Only the verified sidecar declares complete request text. A native preview
  // or legacy snapshot of unknown completeness cannot become request authority.
  if (!restoredAsk || restoredAsk.textIsPreview !== false) return;
  const cleanedRestoredAsk = stripQuotedFocusaContext(restoredAsk?.text || "");
  const cwd = adoptPiProjectRoot(ctx?.cwd || getSessionCwd() || process.cwd());
  if (cleanedRestoredAsk && !isNonTaskStatusLikeText(cleanedRestoredAsk)) {
    if (restoredAsk.sessionId && restoredAsk.sessionId !== getAttachmentRuntime().sessionFrameKey) return;
    if (restoredAsk.projectRoot && adoptPiProjectRoot(restoredAsk.projectRoot) !== cwd) return;
    if (restoredAsk.continuityId && restoredAsk.continuityId !== getContinuityId()) return;
    getAttachmentRuntime().currentAsk = {
      text: cleanedRestoredAsk,
      kind: restoredAsk.kind || classifyCurrentAsk(cleanedRestoredAsk),
      sourceTurnId: restoredAsk.sourceTurnId || "restored",
      updatedAt: restoredAsk.updatedAt || Date.now(),
      sessionId: restoredAsk.sessionId || getAttachmentRuntime().sessionFrameKey,
      projectRoot: restoredAsk.projectRoot || cwd,
      continuityId: restoredAsk.continuityId || getContinuityId(),
    };
    if (data?.queryScope) getAttachmentRuntime().queryScope = data.queryScope;
    return;
  }

  // Frame titles/goals remain orientation context, not substitutes for the
  // original instruction. Missing exact text must use its original source.
  return;
}

// Select once, before looking at project hints. A damaged newest anchor must
// not revive older scope or intent. Forks do not inherit their parent's actor.
function nativeRecoveryForSession(entries: readonly any[], sessionId: string) {
  if (!sessionId) return null;
  for (let i = entries.length - 1; i >= 0; i--) {
    const entry = entries[i];
    if (entry.type !== "custom" || !["focusa-state", "focusa-wbm-state"].includes(entry.customType) ||
        entry.data?.sessionId !== sessionId) continue;
    const data = loadPersistedRecoveryState(entry.data);
    if (!data || data.sessionId !== sessionId) return null;
    const binding = data.projectBindingDecisions?.[sessionId];
    const decision = binding?.continuity_id && binding.continuity_id === data.continuityId &&
      normalizeProjectRoot(binding.canonical_parent_root || binding.selected_project_root) === normalizeProjectRoot(data.projectRoot)
      ? binding as ProjectBindingDecisionV1 : null;
    return { anchor: entry.data, data, decision };
  }
  return null;
}

function seedAdHocRequestFromNativeRecovery(anchor: any, recovered: any, sessionId: string): void {
  const runtime = getAttachmentRuntime();
  const key = currentAttachmentKey();
  if (runtime.currentAsk || !isSessionBootstrapAttachment(key) || key?.session_id !== sessionId ||
      (anchor.schema !== COMPACTION_PERSISTENCE_ANCHOR_SCHEMA &&
        anchor.schema !== COMPACTION_PERSISTENCE_ANCHOR_REF_SCHEMA) || recovered.sessionId !== sessionId) return;
  const ask = recovered.currentAsk;
  if (ask?.sessionRoute !== "ad_hoc" || ask.sessionId !== sessionId || ask.textIsPreview !== false ||
      ask.kind === "meta" || typeof ask.text !== "string" || !ask.text.trim()) return;
  // Restore the precise request, not any project binding, grant or Workpoint.
  runtime.currentAsk = {
    text: ask.text, kind: ask.kind, sourceTurnId: ask.sourceTurnId,
    updatedAt: ask.updatedAt, sessionId, sessionRoute: "ad_hoc",
  };
  if (recovered.queryScope?.sourceTurnId === ask.sourceTurnId) runtime.queryScope = recovered.queryScope;
}

async function ensureActiveFrame(ctx: any, sessionId?: string) {
  return ensurePiFrame(adoptPiProjectRoot(ctx.cwd), sessionId, "pi-auto");
}

async function ensureFocusaSession(ctx: any) {
  const status = await focusaFetch("/status").catch(() => null);
  if (status?.session?.status === "active") return status.session;
  const cwd = adoptPiProjectRoot(ctx.cwd || getSessionCwd() || "pi-workspace");
  return focusaFetch("/session/start", {
    method: "POST",
    body: JSON.stringify({
      adapter_id: "pi",
      workspace_id: cwd,
      project_root: cwd,
      continuity_id: ensureContinuityId(cwd),
    }),
  });
}

function connectSSE() {
  if (sseReconnectTimer) {
    clearTimeout(sseReconnectTimer);
    sseReconnectTimer = null;
  }
  if (sseAbort) sseAbort.abort();
  if (!getAttachmentRuntime().focusaAvailable) return;

  const base = getAttachmentRuntime().cfg?.focusaApiBaseUrl || "http://127.0.0.1:8787/v1";
  const controller = new AbortController();
  sseAbort = controller;

  fetch(`${base}/events/stream`, { signal: controller.signal })
    .then(async (res) => {
      if (!res.body) return;
      const reader = res.body.getReader();
      const decoder = new TextDecoder();
      let buffer = "";
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        buffer += decoder.decode(value, { stream: true });
        const lines = buffer.split("\n");
        buffer = lines.pop() || "";
        for (const line of lines) {
          if (!line.startsWith("data: ")) continue;
          try {
            const evt = JSON.parse(line.slice(6));
            handleSSEEvent(evt);
          } catch {
            /* malformed SSE */
          }
        }
      }
    })
    .catch(() => {
      if (controller.signal.aborted || !getAttachmentRuntime().focusaAvailable) return;
      // §30: "If background work fails, the extension shows nothing (fail silent)"
      // Reconnect with backoff — use same exponential backoff as health checks (§11)
      sseReconnectTimer = setTimeout(() => {
        sseReconnectTimer = null;
        if (getAttachmentRuntime().focusaAvailable) connectSSE();
      }, getAttachmentRuntime().healthBackoffMs);
    });
  if (!getAttachmentRuntime().bgSeeded) {
    getAttachmentRuntime().bgSeeded = true;
    bgSeedFromLedger();
  }
}

// §30: Metacognitive awareness indicators + §37.10: Cross-surface events
function handleSSEEvent(evt: any) {
  // docs/165 v2 §3 — background jobs deliver to the front terminal;
  // the agent never polls or tails logs.
  const bgType = String(evt?.event_type || "");
  if (bgType === "background_job_started") {
    handleBgStarted(evt);
  } else if (bgType === "background_job_completion") {
    handleBgCompletion(evt);
  }
  const scopedRefreshEvents = new Set([
    "project_bound",
    "project_verified",
    "trajectory_goal_defined",
    "trajectory_updated",
    "workpoint_checkpointed",
    "workpoint_updated",
    "evidence_linked",
    "bead_updated",
    "focus_state_updated",
    "work_loop_updated",
  ]);
  if (scopedRefreshEvents.has(String(evt?.type || ""))) {
    const eventRoot = normalizeProjectRoot(
      evt?.scope?.project_root || evt?.project_root || evt?.data?.project_root
    );
    const eventContinuity = String(
      evt?.scope?.continuity_id || evt?.continuity_id || evt?.data?.continuity_id || ""
    ).trim();
    const currentRoot = normalizeProjectRoot(getSessionCwd());
    const currentContinuity = getContinuityId();
    if (
      eventRoot &&
      eventRoot === currentRoot &&
      (!eventContinuity || !currentContinuity || eventContinuity === currentContinuity)
    ) {
      publishScopedStateChange({
        source: "sse",
        mutation_kind: String(evt.type),
        project_root: currentRoot,
        continuity_id: currentContinuity,
        working_subpath_id: String(evt?.scope?.working_subpath_id || evt?.data?.working_subpath_id || "").trim() || undefined,
        status: "observed",
        evidence_revision: String(evt?.revision || evt?.event_id || "").trim() || undefined,
        effective_at: new Date().toISOString(),
      });
    }
  }
  switch (evt.type) {
    case "worker_started":
      getAttachmentRuntime().lastMetacogEvent = "thinking...";
      break;
    case "extraction_complete":
      getAttachmentRuntime().lastMetacogEvent = `extracted ${evt.count || "N"} items`;
      setTimeout(() => {
        getAttachmentRuntime().lastMetacogEvent = "";
      }, 5000);
      break;
    case "thesis_updated":
      getAttachmentRuntime().lastMetacogEvent = "thesis updated";
      setTimeout(() => {
        getAttachmentRuntime().lastMetacogEvent = "";
      }, 5000);
      break;
    case "quality_flag":
      getAttachmentRuntime().lastMetacogEvent = `⚠️ ${evt.message || "quality issue"}`;
      break;
    case "focus_state_updated":
      // §37.10: Cross-surface decision notification
      if (evt.source && evt.source !== "pi" && evt.decisions?.length) {
        getAttachmentRuntime()
          .pi?.exec("echo", [], { timeout: 1 })
          .catch(() => {}); // no-op to access ctx
      }
      break;
    case "trajectory_goal_defined":
      // §93: high-priority agent alert on HLT continuity change
      if (evt.data?.trajectory) {
        const t = evt.data.trajectory;
        const hlt = t.long_term_goal || "unknown";
        const display = hlt.length > 80 ? hlt.substring(0, 77) + "…" : hlt;
        getAttachmentRuntime().uiCtx?.notify(`[HLT CHANGED] ${display}`, "error");
        if (t.mid_level_goal) {
          getAttachmentRuntime().lastMetacogEvent = `[MLG] ${t.mid_level_goal}`;
          setTimeout(() => {
            getAttachmentRuntime().lastMetacogEvent = "";
          }, 15000);
        }
      }
      break;
    default:
      break;
  }
}

async function ensureProjectGenesis(
  projectRoot: string,
  reason: string,
  operatorConfirmed = false
): Promise<boolean> {
  const continuityId = ensureContinuityId(projectRoot);
  const idempotencyKey = `genesis:${continuityId}:project-bootstrap`;
  const status = await focusaFetch(
    `/project/genesis/status?project_root=${encodeURIComponent(projectRoot)}`
  ).catch(() => null);
  if (status?.status === "ready") return true;
  if (!operatorConfirmed) {
    focusaPost("/telemetry/trace", {
      event_type: "pi_project_genesis_next_action_preserved",
      payload: {
        reason,
        project_root: projectRoot,
        continuity_id: continuityId,
        status: status?.status || "incomplete",
        next_action: status?.next_action || "run project bootstrap/genesis with explicit confirmation",
      },
    });
    return false;
  }

  const payload = {
    project_root: projectRoot,
    continuity_id: continuityId,
    idempotency_key: idempotencyKey,
    allow_task_decomposition: true,
  };
  const staged = await focusaFetch("/project/genesis/start", {
    method: "POST",
    body: JSON.stringify(payload),
  }).catch(() => null);
  if (staged?.status === "ready") return true;
  if (staged?.status !== "staged") {
    focusaPost("/telemetry/trace", {
      event_type: "pi_project_genesis_incomplete",
      payload: {
        reason,
        project_root: projectRoot,
        continuity_id: continuityId,
        status: staged?.status || "unavailable",
        missing_links: staged?.missing_links || [],
        next_action: staged?.next_action,
      },
    });
    return false;
  }

  const committed = await focusaFetch("/project/genesis/commit", {
    method: "POST",
    body: JSON.stringify({ ...payload, confirm: true }),
  }).catch(() => null);
  const ready = committed?.status === "ready";
  focusaPost("/telemetry/trace", {
    event_type: ready ? "pi_project_genesis_ready" : "pi_project_genesis_commit_blocked",
    payload: {
      reason,
      project_root: projectRoot,
      continuity_id: continuityId,
      status: committed?.status || "unavailable",
      next_action: committed?.next_action,
    },
  });
  return ready;
}

export function registerSession(pi: ExtensionAPI) {
  pi.registerEntryRenderer("focusa-bg-completion", (entry, { expanded }, theme) => {
    const data = (entry.data || {}) as any;
    if (data.schema !== PI_BACKGROUND_COMPLETION_ENTRY_SCHEMA || !data.attachment?.workstream?.root_scope) {
      return new Text("", 0, 0);
    }
    const rendered = formatBackgroundCompletion(data, expanded);
    const color = rendered.ok ? "success" : "error";
    return new Text(theme.fg(color, rendered.headline) + theme.fg("muted", rendered.details), 0, 0);
  });

  // ── session_start — single merged handler ──────────────────────────────────
  pi.on("session_start", async (event, ctx) => {
    const lifecycleGeneration = healthLifecycle.begin();
    const healthLifecycleIsCurrent = () => healthLifecycle.isCurrent(lifecycleGeneration);
    getAttachmentRuntime().pi = pi;
    getAttachmentRuntime().uiCtx = ctx.ui; // §93: SSE handler needs ctx.ui for high-priority agent alerts
    getAttachmentRuntime().sessionStartTime = Date.now();
    // Pi 0.81 SessionStartEvent carries a reason, not a synthetic sessionId.
    // sessionManager.getSessionId() is the stable temporal identity boundary.
    const eventSessionId = String(ctx.sessionManager.getSessionId());
    clearPublishedAttachmentEnvironment();
    const sessionStartReason = event.reason;
    getAttachmentRuntime().sessionFrameKey = eventSessionId;
    getAttachmentRuntime().sessionCwd = adoptPiProjectRoot(ctx.cwd);
    resetPiSessionScopedState("session_start");
    rehydrateScopedStateChanges(ctx.sessionManager.getBranch());
    syncRuntimeFieldsToScopeStore();

    // §37.5: Check CLI flags FIRST
    if (pi.getFlag("--no-focusa")) {
      getAttachmentRuntime().focusaAvailable = false;
      ctx.ui.setStatus("focusa", "⏸️ Focusa disabled");
      return;
    }
    if (pi.getFlag("--wbm")) getAttachmentRuntime().wbmEnabled = true;

    // Health check
    await checkFocusa();
    if (!healthLifecycleIsCurrent()) return;

    // §36.4 + §33.5: Restore decisions from Pi session entries.
    // CRITICAL §33.5: Never restore activeFrameId from previous sessions — that
    // points to Wirebot/TEP frames and pollutes Pi sessions with stale Wirebot
    // state. Pi ALWAYS gets its own FRESH frame. Only WBM mode may reuse frames.
    const entries = ctx.sessionManager.getEntries();
    refreshNativeSessionPressure(ctx, "session_start", entries);
    const recovery = nativeRecoveryForSession(entries, eventSessionId);
    const persistedBindingRoot = persistedProjectRootFromState(recovery?.data);
    const persistedBindingDecision = recovery?.decision ?? null;

    const bindingResolutionStartedAt = Date.now();
    getAttachmentRuntime().projectBindingTelemetry.startup_count += 1;
    const localBinding = resolvePiProjectRootCandidate(ctx.cwd);
    const bindingQuery = new URLSearchParams({ cwd: String(ctx.cwd || process.cwd()) });
    if (persistedBindingRoot) bindingQuery.set("persisted_project_root", persistedBindingRoot);
    const bindingPayload = await focusaFetch(`/project/identity?${bindingQuery.toString()}`, {
      method: "GET",
    }).catch(() => null);
    if (!healthLifecycleIsCurrent()) return;
    const bindingDecision = bindingPayload?.binding_decision || null;
    const bindingCandidates = Array.isArray(bindingPayload?.binding_candidates)
      ? bindingPayload.binding_candidates
      : localBinding.candidates || [];
    const apiBindingAmbiguous =
      bindingDecision?.ambiguous === true || bindingPayload?.status === "ambiguous_project_binding";
    const selectedBindingRoot = normalizeProjectRoot(
      bindingDecision?.selected_project_root || localBinding.projectRoot
    );
    const selectedBindingCandidate = bindingCandidates.find(
      (candidate: any) => normalizeProjectRoot(candidate?.project_root) === selectedBindingRoot
    );
    const persistedBindingCandidate = bindingCandidates.find(
      (candidate: any) =>
        normalizeProjectRoot(candidate?.project_root) === normalizeProjectRoot(persistedBindingRoot)
    );
    const sameRepoFingerprint =
      !!selectedBindingCandidate?.repo_fingerprint &&
      selectedBindingCandidate.repo_fingerprint === persistedBindingCandidate?.repo_fingerprint;
    const sameProjectFingerprint =
      !!selectedBindingCandidate?.project_fingerprint &&
      selectedBindingCandidate.project_fingerprint === persistedBindingCandidate?.project_fingerprint;
    const sameCanonicalParent =
      !!selectedBindingCandidate?.canonical_parent_root &&
      normalizeProjectRoot(selectedBindingCandidate.canonical_parent_root) ===
        normalizeProjectRoot(persistedBindingCandidate?.canonical_parent_root);
    const sameCanonicalProject = sameRepoFingerprint || sameProjectFingerprint || sameCanonicalParent;
    const persistedConflict =
      !!persistedBindingRoot &&
      !!selectedBindingRoot &&
      normalizeProjectRoot(persistedBindingRoot) !== selectedBindingRoot &&
      !!persistedBindingCandidate &&
      Number(persistedBindingCandidate.score || 0) >= 800 &&
      Number(selectedBindingCandidate?.score || 0) >= 800 &&
      !sameCanonicalProject;
    const bindingAmbiguous = apiBindingAmbiguous || persistedConflict;
    if (selectedBindingRoot) {
      const score = Number(selectedBindingCandidate?.score || localBinding.confidenceScore * 1000 || 0);
      setLastProjectRootResolution({
        projectRoot: selectedBindingRoot,
        confidence: score >= 900 ? "high" : score >= 700 ? "medium" : "low",
        confidenceScore: Math.min(1, score / 1000),
        source: "core_api_binding_candidates",
        reason: String(bindingDecision?.reason || localBinding.reason),
        safe: isProjectRootAuthoritySafe(selectedBindingRoot),
        requiresOperatorConfirmation: bindingAmbiguous || bindingDecision?.requires_confirmation === true,
        markers: Array.isArray(selectedBindingCandidate?.markers)
          ? selectedBindingCandidate.markers.map(String)
          : localBinding.markers,
        candidates: bindingCandidates.map((candidate: any) => ({
          projectRoot: normalizeProjectRoot(candidate?.project_root),
          confidenceScore: Number(candidate?.score || 0) / 1000,
          markers: Array.isArray(candidate?.markers) ? candidate.markers.map(String) : [],
          source: Array.isArray(candidate?.sources)
            ? candidate.sources.map(String).join("+")
            : "binding_candidate",
        })),
      });
    }

    // Reconcile the saved session before creating a provisional continuity. A
    // read selector, a different checkout, or a foreign native ID cannot bind it.
    let sameSessionRecovery = false;
    if (!bindingAmbiguous && recovery && persistedBindingDecision?.state === "BOUND" &&
        selectedBindingRoot && selectedBindingRoot === normalizeProjectRoot(recovery.data.projectRoot) &&
        selectedBindingRoot === normalizeProjectRoot(persistedBindingRoot) &&
        normalizeProjectRoot(persistedBindingDecision.selected_worktree_root) === normalizeProjectRoot(selectedBindingCandidate?.active_worktree_root) &&
        !!persistedBindingDecision.selected_worktree_root &&
        recovery.data.activeWorkpointPacket?.canonical === true &&
        workpointMatchesCheckout(recovery.data.activeWorkpointPacket, persistedBindingDecision.working_subpath_id || "primary",
          selectedBindingRoot === normalizeProjectRoot(persistedBindingDecision.selected_worktree_root)) &&
        (recovery.anchor.schema === COMPACTION_PERSISTENCE_ANCHOR_SCHEMA ||
          recovery.anchor.schema === COMPACTION_PERSISTENCE_ANCHOR_REF_SCHEMA)) {
      const caller = currentAttachmentKey();
      if (caller?.session_id === eventSessionId && (isSessionBootstrapAttachment(caller) ||
          (caller.workstream.root_scope.scope_kind === "project" &&
           caller.workstream.root_scope.root_path === selectedBindingRoot &&
           caller.workstream.continuity_id === persistedBindingDecision.continuity_id))) {
        sameSessionRecovery = true;
      }
    }
    const previousBindingDecision = currentProjectBindingDecision(eventSessionId);
    const offlineBindingReuse =
      bindingPayload === null &&
      canReuseFreshVerifiedBindingOffline(previousBindingDecision, {
        selectedProjectRoot: selectedBindingRoot,
        repoFingerprint: selectedBindingCandidate?.repo_fingerprint,
        projectFingerprint: selectedBindingCandidate?.project_fingerprint,
      });
    const provisionalBindingDecision = reconcileProjectBindingDecision({
      selectedProjectRoot: selectedBindingRoot || undefined,
      selectedWorktreeRoot: selectedBindingCandidate?.active_worktree_root,
      verifiedWorkingSubpathId: offlineBindingReuse &&
        previousBindingDecision?.selected_worktree_root === selectedBindingCandidate?.active_worktree_root
        ? previousBindingDecision?.working_subpath_id : undefined,
      canonicalParentRoot: selectedBindingCandidate?.canonical_parent_root,
      continuityId: sameSessionRecovery && persistedBindingDecision ? persistedBindingDecision.continuity_id :
        selectedBindingRoot ? ensureContinuityId(selectedBindingRoot) : "unbound",
      candidates: bindingCandidates,
      ambiguous: bindingAmbiguous,
      selectedRootSafe: !!selectedBindingRoot && isProjectRootAuthoritySafe(selectedBindingRoot),
      verificationCanonical: offlineBindingReuse,
      verificationStatus: String(
        offlineBindingReuse
          ? "offline_fresh_verified_binding"
          : bindingPayload?.status || bindingDecision?.status || "identity_discovered"
      ),
      daemonAvailable: bindingPayload !== null || offlineBindingReuse,
      evidenceFreshness: sameCanonicalProject && persistedBindingRoot ? "current" : "unknown",
      rejectionReasons: persistedConflict
        ? ["persisted_binding_conflicts_with_current_repo"]
        : bindingAmbiguous
          ? ["conflicting_strong_candidates"]
          : [],
      recoveryPacketRef: `project-scope-recovery:${eventSessionId}`,
      previousDecision: previousBindingDecision,
    });
    setCurrentProjectBindingDecision(provisionalBindingDecision, eventSessionId);

    if (!bindingAmbiguous && selectedBindingRoot && isProjectRootAuthoritySafe(selectedBindingRoot)) {
      getAttachmentRuntime().sessionCwd = selectedBindingRoot;
    }
    let persistedStateFound = false;
    let persistedProjectRoot = "";
    let projectMismatchDetected = bindingAmbiguous;
    if (recovery) {
      const { anchor, data: d } = recovery;
      seedAdHocRequestFromNativeRecovery(anchor, d, eventSessionId);
      const currentProjectRoot = selectedBindingRoot || normalizeProjectRoot(localBinding.projectRoot);
      const exactRootMatch = normalizeProjectRoot(persistedBindingRoot) === normalizeProjectRoot(currentProjectRoot);
      if (persistedBindingRoot && currentProjectRoot && !exactRootMatch && !sameCanonicalProject) {
        projectMismatchDetected = true;
      } else if (sameSessionRecovery && adoptPersistedContinuityForSession(d, eventSessionId, selectedBindingRoot)) {
        persistedStateFound = true;
        persistedProjectRoot = persistedBindingRoot;
        // §33.5 + §33.7: restore resumable session metadata and safe local shadow,
        // but do not blindly reuse stale frame identity outside WBM mode.
        getAttachmentRuntime().localDecisions = d.decisions || [];
        setTurnCount(d.turnCount || 0);
        getAttachmentRuntime().wbmEnabled = d.wbmEnabled || getAttachmentRuntime().wbmEnabled;
        getAttachmentRuntime().wbmNoCatalogue = d.wbmNoCatalogue || false;
        getAttachmentRuntime().cataloguedDecisions = d.cataloguedDecisions || [];
        getAttachmentRuntime().cataloguedFacts = d.cataloguedFacts || [];
        setTotalCompactions(d.totalCompactions || 0);
        getAttachmentRuntime().lastCompactResumeKey = d.lastCompactResumeKey || "";
        getAttachmentRuntime().lastCompactResumeAt = d.lastCompactResumeAt || 0;
        getAttachmentRuntime().activeFrameTitle = d.frameTitle || "";
        getAttachmentRuntime().activeFrameGoal = d.frameGoal || "";
        getAttachmentRuntime().lastFocusSnapshot = {
          decisions: d.authoritativeDecisions || [],
          constraints: d.authoritativeConstraints || [],
          failures: d.authoritativeFailures || [],
          intent: d.intent || "",
          currentFocus: d.currentFocus || "",
        };
        // Stable ProjectIdentity ScopeRef must be registered before any scoped
        // recovery shadow is restored. Rolling session ids never grant authority.
        if (d.lastProjectVerify) setLastProjectVerify(d.lastProjectVerify);
        if (d.lastProjectIdentity) setLastProjectIdentity(d.lastProjectIdentity);
        if (d.projectRootResolution) setLastProjectRootResolution(d.projectRootResolution);
        if (d.lastTrajectoryClarity) setLastTrajectoryClarity(d.lastTrajectoryClarity);
        if (d.latestReportSummary?.handle) setLatestReportSummary(d.latestReportSummary);
        if (d.toolOutputPressure?.recapRequired)
          getAttachmentRuntime().toolOutputPressure = d.toolOutputPressure;
        if (Array.isArray(d.projectSwitchLedger))
          getAttachmentRuntime().projectSwitchLedger = d.projectSwitchLedger.slice(0, 12);
        if (d.vitalInfoPrompted) getAttachmentRuntime().vitalInfoPrompted = d.vitalInfoPrompted;
        if (d.pendingLifecycleAdvisories)
          getAttachmentRuntime().pendingLifecycleAdvisories = d.pendingLifecycleAdvisories;
        if (d.sessionProjectClassification)
          getAttachmentRuntime().sessionProjectClassification = d.sessionProjectClassification;
        if (d.piSessionProjectRegistry)
          getAttachmentRuntime().piSessionProjectRegistry = d.piSessionProjectRegistry;
        // The existing identity/continuity owners must be adopted before the
        // request's exact scope is compared; captured input still takes priority.
        if (d.currentAsk?.sessionRoute !== "ad_hoc") seedCurrentAskFromPersistedState(ctx, d);
        // Explicitly clear stale pollution — do NOT carry across sessions
        getAttachmentRuntime().localConstraints = [];
        getAttachmentRuntime().localFailures = [];
      } else if (sameSessionRecovery) {
        projectMismatchDetected = true;
      }
    }

    const sessionProjectClassification = projectMismatchDetected
      ? "session_project_mismatch"
      : classifyPiSessionProject({
          reason: sessionStartReason,
          currentProjectRoot: selectedBindingRoot || normalizeProjectRoot(localBinding.projectRoot),
          markerExists:
            (Array.isArray(selectedBindingCandidate?.markers) &&
              selectedBindingCandidate.markers.length > 0) ||
            markerExistsAtCwd(selectedBindingRoot || localBinding.projectRoot),
          persistedStateFound,
          persistedProjectRoot,
          bindingAmbiguous,
          sameCanonicalProject,
          bindingCandidateRoots: (localBinding.candidates || []).map((candidate) => candidate.projectRoot),
          explicitContinuationMetadata: sessionStartReason === "fork",
        });
    getAttachmentRuntime().sessionProjectClassification = sessionProjectClassification;
    if (sessionProjectClassification === "new_session_new_project") {
      queueUnboundProjectNag(pi, ctx, "new_session_new_project");
    }
    const classifiedRoot = selectedBindingRoot || normalizeProjectRoot(localBinding.projectRoot);
    getAttachmentRuntime().piSessionProjectRegistry[eventSessionId] = {
      project_root: classifiedRoot,
      continuity_id: ensureContinuityId(classifiedRoot),
      latest_workpoint_id: getActiveWorkpointPacket()?.workpoint_id,
      classification: sessionProjectClassification,
      last_seen_at: Date.now(),
      provenance: persistedStateFound ? "native_focusa_anchor" : "pi_session_start_plus_project_evidence",
    };
    if (sessionProjectClassification === "resumed_session_recoverable_project") {
      // Missing marker on a verified same-root resume is repaired in runtime
      // without blocking the operator with onboarding/continue UI.
      confirmPiProjectRoot(classifiedRoot);
    }
    focusaPost("/telemetry/trace", {
      event_type: "pi_session_project_classified",
      payload: {
        session_id: eventSessionId,
        reason: sessionStartReason,
        classification: sessionProjectClassification,
        project_root: classifiedRoot,
        persisted_state_found: persistedStateFound,
        marker_exists: markerExistsAtCwd(ctx.cwd),
      },
    });
    if (sessionProjectClassification !== "session_project_mismatch") {
      persistState();
    }

    // §33.5: Always NULL out activeFrameId — force-push fresh Pi frame.
    // This prevents Wirebot/TEP frame state from leaking into Pi sessions.
    // WBM mode may override this via --wbm flag above.
    if (!getAttachmentRuntime().wbmEnabled) getAttachmentRuntime().activeFrameId = null;
    syncRuntimeFieldsToScopeStore();

    if (!getAttachmentRuntime().focusaAvailable) {
      ctx.ui.setStatus("focusa", "📡 Focusa offline");
      return;
    }

    const detectedProjectRoot = adoptPiProjectRoot(ctx.cwd);
    if (sessionProjectClassification === "session_project_mismatch") {
      getAttachmentRuntime().projectBindingTelemetry.recovery_duration_ms =
        Date.now() - bindingResolutionStartedAt;
      ctx.ui.setWidget(
        "focusa-vital",
        [
          "🧭 Focusa project binding: QUARANTINED",
          "Conversation and diagnosis continue in unbound/read-only mode.",
          "Candidate selection is deferred until a project-aware mutation is requested.",
        ],
        { placement: "belowEditor" }
      );
      focusaPost("/telemetry/trace", {
        event_type: "pi_session_project_mismatch_blocked",
        payload: { session_id: eventSessionId, project_root: detectedProjectRoot },
      });
      return;
    }
    const projectRoot = await promptForConfirmedProjectRoot(ctx, detectedProjectRoot, "session_start");
    if (!projectRoot) {
      focusaPost("/telemetry/trace", {
        event_type: "pi_session_state_bind_blocked_unconfirmed_project_root",
        payload: {
          project_root: detectedProjectRoot,
          summary: projectRootConfirmationSummary(detectedProjectRoot),
          session_id: eventSessionId,
          prompt_mode: getAttachmentRuntime().cfg?.vitalInfoPromptMode || "prompt",
        },
      });
      queueProjectIdentityBootstrapTurn(pi, ctx, detectedProjectRoot, "session_start");
      return;
    }
    ensureContinuityId(projectRoot);
    const projectBindingDecisionV1 = await promptForProjectVerifyIfNeeded(
      pi,
      ctx,
      projectRoot,
      "session_start"
    );
    const projectVerified = projectBindingDecisionV1.state === "BOUND";
    getAttachmentRuntime().projectBindingTelemetry.recovery_duration_ms =
      Date.now() - bindingResolutionStartedAt;
    if (!projectVerified) {
      setActiveWorkpointPacket(null);
      setActiveWorkpointSummary("");
      // Receptionist UX already explains the wait in plain language. Keep
      // internal binding state in telemetry/agent context, not operator warnings.
      focusaPost("/telemetry/trace", {
        event_type: "pi_project_startup_waiting_for_binding",
        payload: { state: projectBindingDecisionV1.state, project_root: projectRoot },
      });
      // Progressive receptionist status owns startup UI until the operator has
      // chosen a project path; hide internal hierarchy and empty work-rail data.
      ctx.ui.setWidget("focusa-north-star", undefined);
      ctx.ui.setWidget("focusa-mission-canvas-work-rail", undefined);
      return;
    }
    promoteCurrentSessionAttachment({
      projectRoot,
      continuityId: ensureContinuityId(projectRoot),
      sessionId: eventSessionId,
    });
    await ensureFocusaSession({ ...ctx, cwd: projectRoot });
    await ensureActiveFrame(
      { ...ctx, cwd: projectRoot },
      (event as any).sessionId || `pi-session-${Date.now()}`
    );
    // North-star order is binding → HLT/MLG/STG/waypoints → Workpoint.
    // A Workpoint loaded before trajectory refresh can be canonical for a stale
    // saved ask while lacking authority for the current session.
    await refreshTrajectoryClarityLifecycle("session_start", projectRoot);
    if (!healthLifecycleIsCurrent()) return;
    await promptForTrajectoryIfNeeded(ctx, projectRoot, "session_start", healthLifecycleIsCurrent);
    if (!healthLifecycleIsCurrent()) return;
    await refreshSessionWorkpointPacket("session_start", healthLifecycleIsCurrent);
    if (!healthLifecycleIsCurrent()) return;
    if (!getActiveWorkpointPacket()) {
      await refreshTrajectoryClarityLifecycle("session_start_genesis", projectRoot);
      if (!healthLifecycleIsCurrent()) return;
      const genesisReady = await ensureProjectGenesis(projectRoot, "session_start");
      if (!healthLifecycleIsCurrent()) return;
      if (genesisReady) {
        await refreshSessionWorkpointPacket("session_start_genesis_ready", healthLifecycleIsCurrent);
        if (!healthLifecycleIsCurrent()) return;
        await refreshTrajectoryClarityLifecycle("session_start_genesis_ready", projectRoot);
      } else {
        ctx.ui.notify(
          "Project preparation is incomplete; Focusa preserved the Genesis packet and next action without creating a placeholder Workpoint.",
          "warning"
        );
      }
    }
    await refreshOntologyContextLifecycle("session_start");
    updateNorthStarCard(ctx, "session_start_ready_check");

    // §35.8: Pi owns the session display name (/name, session selector).
    // Focusa may cache its scoped frame title for context/status, but must not call the Pi session naming API.
    const data = await getFocusState().catch(() => null);
    if (data?.frame?.title) {
      getAttachmentRuntime().activeFrameTitle = data.frame.title;
      getAttachmentRuntime().activeFrameGoal = data.frame.goal || getAttachmentRuntime().activeFrameGoal;
    }

    // §37.9: Context Core activity signal + wb me --set pi_active
    focusaPost("/telemetry/activity", { surface: "pi", event: "session_start", cwd: ctx.cwd });
    pi.exec("wb", ["me", "--set", "pi_active=true"]).catch(() => {});

    // §30 + §37.10: Start SSE connection for metacognitive + cross-surface events
    connectSSE();

    // Keep Pi footer task label fresh between explicit commands.
    // Default is event-driven (no periodic polling); polling can be enabled explicitly.
    if (getAttachmentRuntime().footerSyncInterval) clearInterval(getAttachmentRuntime().footerSyncInterval);
    getAttachmentRuntime().footerSyncInterval = null;
    const bridgeSyncMode = getAttachmentRuntime().cfg?.bridgeSyncMode || "event-driven";
    if (bridgeSyncMode === "polling") {
      const footerRefreshMs = Math.max(5_000, getAttachmentRuntime().cfg?.bridgePollMs || 15_000);
      let footerSyncInFlight = false;
      getAttachmentRuntime().footerSyncInterval = setInterval(async () => {
        if (!getAttachmentRuntime().focusaAvailable || footerSyncInFlight) return;
        footerSyncInFlight = true;
        try {
          await getFocusState().catch(() => null);
        } finally {
          footerSyncInFlight = false;
        }
      }, footerRefreshMs);
    }

    // Flapping remains in holdover until a bounded recovery probation passes.
    const daemonRecovery = new DaemonRecoveryGate();

    // §38.3 + §11: Health check with exponential backoff via recursive setTimeout
    function scheduleHealthCheck() {
      if (!healthLifecycleIsCurrent()) return;
      if (getAttachmentRuntime().healthInterval) clearTimeout(getAttachmentRuntime().healthInterval);
      getAttachmentRuntime().healthInterval = setTimeout(() => {
        if (!healthLifecycleIsCurrent()) return;
        void (async () => {
          refreshNativeSessionPressure(ctx, "health_tick");
          await checkFocusa();
          if (!healthLifecycleIsCurrent()) return;
          const recovery = daemonRecovery.observe(
            getAttachmentRuntime().focusaAvailable,
            getAttachmentRuntime().healthFailCount
          );

          if (recovery.enteredOutage) {
            // Confirmed outage (not single blip) — preserve tool availability, enter holdover, and kickstart daemon.
            ctx.ui.setStatus("focusa", "🛟 Focusa holdover · restarting");
            if (recovery.notifyOutage) {
              ctx.ui.notify(
                `Focusa daemon unavailable (${getAttachmentRuntime().healthFailCount} checks) — holdover active; bounded daemon recovery started without restarting session`,
                "warning"
              );
            }
            if (sseAbort) {
              sseAbort.abort();
              sseAbort = null;
            }
            if (recovery.kickstart) await kickstartFocusaDaemon("session_health_check");
          } else if (!getAttachmentRuntime().focusaAvailable && recovery.outage) {
            ctx.ui.setStatus("focusa", "🛟 Focusa holdover · retrying");
            if (recovery.notifyOutage) {
              ctx.ui.notify(
                `Focusa daemon remains unavailable — holdover preserved; the next recovery attempt is cooldown-bounded`,
                "warning"
              );
            }
            if (recovery.kickstart) await kickstartFocusaDaemon("session_health_retry");
          } else if (getAttachmentRuntime().focusaAvailable && recovery.outage) {
            ctx.ui.setStatus(
              "focusa",
              `🛟 Focusa holdover · verifying recovery ${recovery.recoveryHealthyChecks}/3`
            );
          } else if (recovery.stableRecovered) {
            // Came back stably — reconnect SSE and reconcile holdover state; tools were never disabled.
            ctx.ui.setStatus("focusa", getAttachmentRuntime().wbmEnabled ? "🤖 Focusa WBM" : "🧭 Focusa");
            ctx.ui.notify(
              "Focusa daemon stably reconnected — holdover reconciled; session preserved",
              "info"
            );
            await ensureFocusaSession(ctx);
            await ensureActiveFrame(ctx);
            connectSSE();

            // §11/§25.7: Soft resync — reconcile local shadow with Focusa on reconnect
            if (getAttachmentRuntime().activeFrameId) {
              // Push any local shadow accumulated during outage
              if (
                getAttachmentRuntime().localDecisions.length ||
                getAttachmentRuntime().localConstraints.length ||
                getAttachmentRuntime().localFailures.length
              ) {
                await pushDelta({
                  decisions: getAttachmentRuntime().localDecisions.slice(-10),
                  constraints: getAttachmentRuntime().localConstraints.slice(-10),
                  failures: getAttachmentRuntime().localFailures.slice(-5),
                  notes: ["Reconciled after Focusa outage"],
                }).catch(() => null);
              }
              // Fetch fresh state + recent candidates
              const data = await getFocusState();
              if (data?.fs) {
                ctx.ui.notify(
                  `Resync complete — ${data.fs.decisions?.length || 0} decisions, ${data.fs.constraints?.length || 0} constraints`,
                  "info"
                );
              }
              // Fetch recent Focus Gate candidates
              focusaFetch("/focus-gate/candidates?limit=5")
                .then((r: any) => {
                  if (r?.candidates?.length) {
                    ctx.ui.notify(`Focus Gate: ${r.candidates.length} pending candidates`, "info");
                  }
                })
                .catch(() => {});
            }
          }

          // Schedule next check with (possibly updated) backoff interval
          scheduleHealthCheck();
        })().catch(() => {
          if (healthLifecycleIsCurrent()) scheduleHealthCheck();
        });
      }, getAttachmentRuntime().healthBackoffMs);
    }
    scheduleHealthCheck();

    ctx.ui.setStatus("focusa", getAttachmentRuntime().wbmEnabled ? "🤖 Focusa WBM" : "🧭 Focusa");
  });

  // ── session_shutdown — single handler (§33.8, §34.2A, §37.9) ──────────────
  pi.on("session_shutdown", async (_event, _ctx) => {
    healthLifecycle.end();
    clearPublishedAttachmentEnvironment(currentAttachmentKey()?.session_id);
    if (getAttachmentRuntime().healthInterval) {
      clearTimeout(getAttachmentRuntime().healthInterval);
      getAttachmentRuntime().healthInterval = null;
    }
    await persistAuthoritativeState();

    // §37.9: Tell Context Core Pi is no longer active
    getAttachmentRuntime()
      .pi?.exec("wb", ["me", "--set", "pi_active=false"])
      .catch(() => {});

    // Close SSE
    if (sseReconnectTimer) {
      clearTimeout(sseReconnectTimer);
      sseReconnectTimer = null;
    }
    if (sseAbort) {
      sseAbort.abort();
      sseAbort = null;
    }

    if (getAttachmentRuntime().focusaAvailable) {
      await focusaFetch("/session/close", {
        method: "POST",
        body: JSON.stringify({ reason: "pi_session_shutdown" }),
      });
    }
    if (getAttachmentRuntime().focusaAvailable) {
      focusaPost("/instance/disconnect", { instance_id: `pi-${process.pid}` });
      focusaPost("/telemetry/activity", { surface: "pi", event: "session_shutdown" });
    }
    if (getAttachmentRuntime().footerSyncInterval) {
      clearInterval(getAttachmentRuntime().footerSyncInterval);
      getAttachmentRuntime().footerSyncInterval = null;
    }
  });

  // ── session_before_switch (§37.7) ─────────────────────────────────────────
  pi.on("session_before_switch", async (_event, _ctx) => {
    clearPublishedAttachmentEnvironment(currentAttachmentKey()?.session_id);
    await persistAuthoritativeState();
    if (getAttachmentRuntime().focusaAvailable && getAttachmentRuntime().activeFrameId) {
      await pushDelta({
        decisions: getAttachmentRuntime().localDecisions.slice(-5),
        constraints: getAttachmentRuntime().localConstraints.slice(-5),
      }).catch(() => null);
    }
    if (getAttachmentRuntime().focusaAvailable) {
      await focusaFetch("/session/close", {
        method: "POST",
        body: JSON.stringify({ reason: "pi_session_switch" }),
      });
    }
  });

  // ── session_before_fork (§36.5) ───────────────────────────────────────────
  pi.on("session_before_fork", async (_event, _ctx) => {
    if (getAttachmentRuntime().focusaAvailable) {
      await focusaFetch("/workpoint/checkpoint", {
        method: "POST",
        body: JSON.stringify({
          mission:
            getAttachmentRuntime().currentAsk?.text ||
            getAttachmentRuntime().activeFrameGoal ||
            getAttachmentRuntime().lastFocusSnapshot.intent ||
            "Pi fork boundary",
          next_slice:
            getAttachmentRuntime().lastFocusSnapshot.currentFocus ||
            "Resume from fork WorkpointResumePacket.",
          checkpoint_reason: "fork",
          canonical: true,
          promote: true,
          continuity_id: ensureContinuityId(getSessionCwd() || process.cwd()),
          session_id: getAttachmentRuntime().sessionFrameKey,
          project_root: getSessionCwd() || process.cwd(),
          source_turn_id: `pi-turn-${getTurnCount()}`,
          action_intent: {
            action_type: "resume_workpoint",
            target_ref: getAttachmentRuntime().activeFrameId || "pi-fork",
            verification_hooks: ["fork refreshes workpoint"],
            status: "ready",
          },
        }),
      }).catch(() => null);
      await refreshSessionWorkpointPacket("fork");
      await refreshTrajectoryClarityLifecycle("handoff_fork", getSessionCwd() || process.cwd());
      await refreshOntologyContextLifecycle("handoff_fork");
    }
    await persistAuthoritativeState();
    if (getAttachmentRuntime().focusaAvailable && getAttachmentRuntime().activeFrameId) {
      focusaPost("/focus/update", {
        frame_id: getAttachmentRuntime().activeFrameId,
        project_root: normalizeProjectRoot(getSessionCwd() || process.cwd()),
        continuity_id: ensureContinuityId(getSessionCwd() || process.cwd()),
        turn_id: `pi-turn-${getTurnCount()}`,
        delta: { meta: { event: "fork", timestamp: Date.now() } },
      });
    }
  });

  // ── session_before_tree (§36.5) ───────────────────────────────────────────
  pi.on("session_before_tree", async (_event, _ctx) => {
    await persistAuthoritativeState();
  });
}
