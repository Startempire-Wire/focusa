import { createHash } from "node:crypto";

interface OpenClawPluginApi {
  registerTool?(tool: {
    name: string;
    label: string;
    description: string;
    parameters: Record<string, unknown>;
    execute(callId: string, args: unknown, signal?: AbortSignal): Promise<{
      content: Array<{ type: "text"; text: string }>;
      details: Record<string, unknown>;
    }>;
  }): void;
  pluginConfig?: Record<string, unknown>;
  logger: {
    info(message: string): void;
    warn(message: string): void;
  };
  on(
    event: "before_prompt_build",
    handler: (
      event: unknown,
      ctx: { sessionKey?: string },
    ) => Promise<{ prependContext: string }>,
  ): void;
  on(
    event: "before_agent_finalize",
    handler: (
      event: unknown,
      ctx: Record<string, unknown>,
    ) => { action: "continue" } | { action: "finalize"; reason?: string } | {
      action: "revise";
      reason?: string;
      retry?: { instruction?: string; maxAttempts?: number; idempotencyKey?: string };
      retryCandidates?: Array<{ instruction?: string; maxAttempts?: number; idempotencyKey?: string }>;
    },
  ): void;
}

interface FocusaAwarenessConfig {
  focusaUrl?: string;
  adapterId?: string;
  workspaceId?: string;
  agentId?: string;
  operatorId?: string;
  projectRoot?: string;
  continuityId?: string;
  workingSubpathId?: string;
  remoteBindingId?: string;
  timeoutMs?: number;
  enabled?: boolean;
}

function cfg(api: OpenClawPluginApi): Required<FocusaAwarenessConfig> {
  const raw = (api.pluginConfig ?? {}) as FocusaAwarenessConfig;
  return {
    focusaUrl:
      raw.focusaUrl || process.env.FOCUSA_API_URL || "http://127.0.0.1:8787",
    adapterId: raw.adapterId || "openclaw",
    workspaceId: raw.workspaceId?.trim() || "",
    agentId: raw.agentId?.trim() || "",
    operatorId: raw.operatorId?.trim() || "",
    projectRoot: (raw.projectRoot || process.env.FOCUSA_PROJECT_ROOT || "").trim(),
    continuityId: (raw.continuityId || process.env.FOCUSA_CONTINUITY_ID || "").trim(),
    workingSubpathId: raw.workingSubpathId?.trim() || "",
    remoteBindingId: raw.remoteBindingId?.trim() || "",
    timeoutMs: typeof raw.timeoutMs === "number" && Number.isFinite(raw.timeoutMs)
      ? Math.trunc(Math.max(100, Math.min(raw.timeoutMs, 5000)))
      : 1500,
    enabled: raw.enabled !== false,
  };
}

function sessionIdFromContext(
  ctx: { sessionKey?: string } | undefined,
): string {
  return typeof ctx?.sessionKey === "string" && ctx.sessionKey.length <= 240
    ? ctx.sessionKey.trim()
    : "";
}

function fallbackCard(
  c: Required<FocusaAwarenessConfig>,
  reason: string,
): string {
  return [
    "# Focusa Utility Card",
    "Status: degraded / scoped awareness unavailable; current execution admission unverified",
    `Agent: adapter=${c.adapterId} workspace=${c.workspaceId} agent=${c.agentId} operator=${c.operatorId}`,
    "Mission: use latest operator instruction and OpenClaw/Wirebot workspace context.",
    "Next anchor: preserve explicit operator intent; mark cognition_degraded=true. Fallback context is advisory, not replacement authority for governed effects.",
    `Configured lookup inputs (not verified binding): project_root=${c.projectRoot || "unbound"}; continuity_id=${c.continuityId || "unbound"}`,
    "Resolve actual Scope/Workstream/continuity/attachment and current operation/frontier through the supported installed adapter before dependent effects; configuration alone proves none of these.",
    "",
    "Use the cohesive project journey and contextual installed capabilities, not a mandatory tool sequence:",
    "- Initialize Bootstrap/Genesis only for missing/interrupted state; reuse valid existing intent, specifications, tasks and evidence.",
    "- Prepare/Act/Reconcile/Advance within existing grants; ordinary choices inside a verified grant do not require renewed permission.",
    "- Diagnose exact failed dependencies, perform supported recovery and verify resumption; independently admitted work continues.",
    "- Active development uses approved reload/deploy/consumer testing; Git push is project-specific and production signed-release controls remain.",
    "- First when uncertain/degraded: call /v1/doctor or run `focusa doctor --json`.",
    "- Before compaction/model switch/fork/risky continuation: checkpoint a project-bound Workpoint.",
    "- After compaction/reload/resume: fetch Workpoint resume; do not trust transcript tail over Workpoint.",
    "- After proof/tests/API/file evidence: capture or link evidence to the active Workpoint.",
    "- Before risky or uncertain next action: record a prediction; after outcome: evaluate it.",
    `- Degraded reason: ${reason}`,
    "Operator steering always wins; Focusa guides, preserves, and audits.",
  ].join("\n");
}

async function fetchCard(
  c: Required<FocusaAwarenessConfig>,
  sessionId: string,
): Promise<string> {
  const qs = new URLSearchParams({
    adapter_id: c.adapterId,
    session_id: sessionId,
    project_root: c.projectRoot,
  });
  if (c.workspaceId) qs.set("workspace_id", c.workspaceId);
  if (c.agentId) qs.set("agent_id", c.agentId);
  if (c.operatorId) qs.set("operator_id", c.operatorId);
  if (c.continuityId) qs.set("continuity_id", c.continuityId);
  if (c.workingSubpathId) qs.set("working_subpath_id", c.workingSubpathId);
  const headers: Record<string, string> = { accept: "application/json" };
  if (c.remoteBindingId) headers["x-scope-remote-binding-id"] = c.remoteBindingId;
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), c.timeoutMs);
  try {
    const res = await fetch(
      `${c.focusaUrl.replace(/\/$/, "")}/v1/awareness/card?${qs.toString()}`,
      {
        signal: controller.signal,
        redirect: "error",
        headers,
      },
    );
    if (!res.ok) throw new Error(`Focusa awareness HTTP ${res.status}`);
    const body = (await res.json()) as {
      rendered_card?: string;
      canonical?: boolean;
      project_root?: string;
      continuity_id?: string;
      working_subpath_id?: string;
      remote_binding_id?: string;
    };
    if (typeof body?.rendered_card !== "string" || !body.rendered_card)
      throw new Error("Focusa awareness response missing rendered_card");
    // Older daemons can ignore new selectors. Never inject a different
    // worktree's canonical context just because HTTP succeeded.
    if ((c.workingSubpathId || c.remoteBindingId) && body.canonical !== false && (
        body.canonical !== true || body.project_root !== c.projectRoot || body.continuity_id !== c.continuityId ||
        (c.workingSubpathId && body.working_subpath_id !== c.workingSubpathId) ||
        (c.remoteBindingId && body.remote_binding_id !== c.remoteBindingId))) {
      throw new Error("Focusa awareness response did not verify the exact requested binding");
    }
    return body.rendered_card;
  } finally {
    clearTimeout(timer);
  }
}

type ReadTool = NonNullable<OpenClawPluginApi["registerTool"]> extends (tool: infer T) => void ? T : never;

function registerBoundedRead(
  api: OpenClawPluginApi,
  c: Required<FocusaAwarenessConfig>,
  metadata: Pick<ReadTool, "name" | "label" | "description">,
  path: string,
  project: (body: Record<string, unknown>) => Record<string, unknown>,
) {
  api.registerTool?.({
    ...metadata,
    parameters: {
      type: "object",
      additionalProperties: false,
      properties: { query: { type: "string", maxLength: 120 } },
    },
    async execute(_callId, args, signal) {
      const reply = (details: Record<string, unknown>) => ({
        content: [{ type: "text" as const, text: JSON.stringify(details) }], details,
      });
      const query = (args as { query?: unknown } | null)?.query;
      if (query !== undefined && (typeof query !== "string" || query.length > 120)) {
        return reply({ status: "invalid_input", message: "Use a search query of at most 120 characters." });
      }
      try {
        const expiry = AbortSignal.timeout(c.timeoutMs);
        const params = new URLSearchParams({ limit: "8", query: typeof query === "string" ? query.trim() : "" });
        const response = await fetch(`${c.focusaUrl.replace(/\/$/, "")}${path}?${params}`, {
          headers: { accept: "application/json" },
          redirect: "error",
          signal: signal ? AbortSignal.any([signal, expiry]) : expiry,
        });
        if (!response.ok) throw new Error("read rejected");
        const body = await response.json() as Record<string, unknown>;
        if (!body || typeof body !== "object" || body.ok === false || body.degraded === true) {
          throw new Error("read did not complete");
        }
        return reply(project(body));
      } catch {
        return reply({ status: signal?.aborted ? "cancelled" : "unavailable", message: "Focusa read did not complete. Other authorized work can continue." });
      }
    },
  });
}

const boundedText = (value: unknown, max: number) => typeof value === "string" ? value.slice(0, max) : "";

function registerReads(api: OpenClawPluginApi, c: Required<FocusaAwarenessConfig>) {
  registerBoundedRead(api, c, {
    name: "focusa_capabilities", label: "Focusa capabilities",
    description: "Search the Focusa catalog. Catalog entries do not imply current OpenClaw tool access.",
  }, "/v1/agent/tools", body => {
    if (!Array.isArray(body.tools)) throw new Error("invalid catalog");
    return { status: "completed", catalog_only: true, total: body.total,
      capabilities: body.tools.slice(0, 8).map(row => ({ id: boundedText(row.capability_id, 160), description: boundedText(row.summary, 240) })) };
  });
  registerBoundedRead(api, c, {
    name: "focusa_reflex_primitives", label: "Focusa recovery guidance",
    description: "Find advisory recovery or evidence guidance for a situation. Does not authorize or execute actions.",
  }, "/v1/reflex/primitives", body => {
    if (body.status !== "completed" || body.degraded === true || body.read_only !== true || body.advisory_only !== true || !Array.isArray(body.items)) {
      throw new Error("unqualified guidance");
    }
    return { status: "completed", advisory_only: true, read_only: true, items: body.items.slice(0, 8).map(row => ({
      id: boundedText(row.primitive_id, 160), family: boundedText(row.family, 80),
      trigger: boundedText(row.trigger, 240), recommended_tool: boundedText(row.recommended_tool, 120),
    })) };
  });
}

// ---------------------------------------------------------------------------
// Natural-stop integration (before_agent_finalize).
//
// Verified harness contract (installed OpenClaw, not a guessed schema):
// - Hook name is registered in hook-types (2026.10.7 + 2026.11.3 fixtures).
// - Runner: lifecycle-hook-helpers runAgentHarnessBeforeAgentFinalizeHook
//   normalizes handler results via normalizeBeforeAgentFinalizeResult:
//   {action:"finalize"} | {action:"revise", retry?} | anything else = continue.
// - A single `retry` object is accepted (readBeforeAgentFinalizeRetryCandidates
//   accepts result.retry); hooks-Vp merge keeps retryCandidates bounded.
// - Per-instruction budget: the retry key is FIXED PER RUN
//   (runId + sessionId only, never message content), with maxAttempts: 1.
//   Any second dispatch in the same run normalizes to continue, even when
//   the final is rephrased. One revision per run is the intended bound.
// - Harness caps revisions at 3 per turn and skips the hook entirely when
//   the turn will retry, errored, has no visible assistant text, ran tool
//   calls, or yielded. This handler double-guards those states anyway.
//
// Dispatched hook event fields (verified in the installed host,
// builtin-openclaw onBeforeTerminalDelivery): runId, sessionId,
// sessionKey?, provider, model, cwd?, transcriptPath?, stopHookActive,
// lastAssistantMessage, messages (via loader). The runner's own skip
// states (willRetry/isError/empty visible text/tool calls/yield) live in
// the caller's closure and already prevent dispatch; a sessions_yield
// (end_turn) path bypasses this hook entirely by host design and is NOT
// covered here. The handler re-checks those names defensively so a future
// host that passes them through still fails safe, and treats an empty
// final text as continue (the practical hasAssistantVisibleText check).
//
// Design limits (fail open on any uncertainty):
// - Scoped to the main agent session only; every other session continues.
// - Pure synchronous inspection of the finalize event. No fetch, no timer,
//   no deferred/background effect; the only effect is the returned decision.
// - Never logs message content (no logger calls on this path at all).
// - Hold signals (pause/stop/cancel/approval/error/resource) always win:
//   over-matching them fails safe toward `continue`, never toward `revise`.
// - The pending-work detector is a text heuristic over the final answer
//   itself. It cannot verify authorization from inside this hook, so it
//   only fires when the final text explicitly narrates its own unfinished
//   task AND claims no completion. Anything ambiguous returns `continue`.
// ---------------------------------------------------------------------------

const NATURAL_STOP_SESSION_KEY = "agent:verious:main";
const NATURAL_STOP_AGENT_ID = "verious";

// Exact trusted identity: the main session key must equal agent:verious:main
// exactly. Substring matching is banned: similarly named sessions such as
// agent:verious:main-archive or agent:verious:main2 must NOT match. An
// explicit agentId that disagrees also fails closed. An absent agentId is
// accepted (the host does not guarantee it); reload proof must confirm the
// delivered ctx for the live main session, or this fails closed forever.
function isNaturalStopScope(ctx: Record<string, unknown>): boolean {
  if (ctx.sessionKey !== NATURAL_STOP_SESSION_KEY) return false;
  if (ctx.agentId !== undefined && ctx.agentId !== NATURAL_STOP_AGENT_ID) return false;
  return true;
}

const NATURAL_STOP_HOLD_RE = /\b(paus(?:e|ed|ing)|on hold|stop(?:ped|ping)?|cancel(?:led|ling)?|hold on|not now|stand ?by|awaiting .* approval|waiting for .* approval|needs? approval|approval (needed|required)|rate[ -]?limit|quota|token limit|context limit|out of credit|insufficient|timed? ?out|\berror\b|failed|failure|couldn['’]t|unable to|blocked|exception|traceback)\b/i;

const NATURAL_STOP_PENDING_RE = /\b(i still (need|have) to|i haven['’]t .*yet|i('ll| will) .*\b(next|tomorrow|later)\b|need to .*\b(still|next)\b|.*\bleft to do\b|remaining (work|tasks?|steps?|items?)|not yet (done|complete|finished|delivered)|pending tasks?|unfinished|pick (this|it) up (next|later|tomorrow))\b/i;

// A wait stated as the SOLE dependency preserves the exact wait: continue.
// A wait named alongside other pending work does NOT suppress the portfolio
// check here; the revision pass (which sees the trusted transcript) decides
// whether an independent authorized step exists. Yield/pause phrasing also
// continues: an actual sessions_yield bypasses this hook by host design,
// and explicit stops are never overridden.
const NATURAL_STOP_SOLE_WAIT_RE = /\b(can[’']t|cannot|won[’']t be able to) .*\buntil\b|\bnothing (else|more)\b.*\buntil\b|\bwill resume when\b|\bblocked until\b|waiting on .*\bbefore i can\b/i;
const NATURAL_STOP_YIELD_RE = /\b(yielding to|yielded .* to|pausing here|standing by for|handing back to you)\b/i;

const NATURAL_STOP_RETRY_INSTRUCTION = [
  "Ground in the requester's intended outcome and the verified current conditions:",
  "the last answer narrates remaining authorized work without delivering it and no continuation was accepted.",
  "Consult existing life/business portfolio evidence and owner priorities in the trusted turn context",
  "(transcript, tool results, prior steps), rank the changed needs,",
  "and take the single next independent authorized step if one is available.",
  "Do not infer permission from the final answer's wording: act only on work the trusted",
  "turn context shows as authorized and independent of any stated wait.",
  "A finished child slice or a wait on one slice is not a portfolio-wide blocker;",
  "if no independent authorized action exists, preserve the exact wait and finish.",
  "Maslow-style needs language is only a lens for ranking, never an authority for new work.",
  "Do not repeat completed work, rerun tools this request does not require, start new timers,",
  "log message content or any private life data,",
  "or override an explicit pause, stop, pending approval, error, or resource limit.",
  "If no authorized work remains, finish normally.",
].join(" ");

function naturalStopFinalText(event: Record<string, unknown>): string {
  const direct = typeof event.lastAssistantMessage === "string" ? event.lastAssistantMessage : "";
  if (direct.trim()) return direct;
  if (Array.isArray(event.assistantTexts)) {
    const joined = event.assistantTexts.filter((t): t is string => typeof t === "string").join("\n\n");
    if (joined.trim()) return joined;
  }
  return "";
}

function decideNaturalStop(
  event: Record<string, unknown>,
  ctx: Record<string, unknown>,
): { action: "continue" } | { action: "revise"; reason: string; retry: { instruction: string; maxAttempts: number; idempotencyKey: string } } {
  const cont = { action: "continue" } as const;
  try {
    // Scope: exact main-session identity only. Everything else continues.
    if (!isNaturalStopScope(ctx)) return cont;

    // Structured harness signals: mirror the runner's own skip conditions.
    if (event.willRetry || event.isError || event.incompleteTerminalAssistant) return cont;
    if (event.hasAssistantVisibleText === false) return cont;

    const finalText = naturalStopFinalText(event);
    if (!finalText.trim()) return cont;
    if (finalText.length > 8000) return cont; // too large to judge safely
    if (NATURAL_STOP_HOLD_RE.test(finalText)) return cont;
    if (NATURAL_STOP_YIELD_RE.test(finalText)) return cont; // yield/pause phrasing: never override
    if (NATURAL_STOP_SOLE_WAIT_RE.test(finalText)) return cont; // true sole dependency: preserve exact wait
    // Completion words never suppress on their own: "the first report is
    // finished, I still need to X" treats the finished item as a child
    // slice and routes the pending clause to the portfolio check. With no
    // pending assertion at all, there is nothing to revise: continue.
    if (!NATURAL_STOP_PENDING_RE.test(finalText)) return cont;

    const runId = typeof event.runId === "string" ? event.runId
      : typeof ctx.runId === "string" ? ctx.runId : "unknown-run";
    const sessionId = typeof event.sessionId === "string" ? event.sessionId
      : typeof ctx.sessionId === "string" ? ctx.sessionId : "";
    // Fixed per run: content-independent, so rephrasing cannot reset the
    // one-revision budget. Any second dispatch in this run normalizes to
    // continue via the host's (runId, idempotencyKey) budget.
    const idempotencyKey = `natural-stop:v1:${createHash("sha256")
      .update(`${runId}::${sessionId}`)
      .digest("hex")}`;
    return {
      action: "revise",
      reason: "Final answer narrates pending authorized work with no accepted continuation; requesting one bounded completion pass.",
      retry: { instruction: NATURAL_STOP_RETRY_INSTRUCTION, maxAttempts: 1, idempotencyKey },
    };
  } catch {
    return cont; // fail open: any inspection failure must not block finishing
  }
}

const focusaAwareness = {
  id: "focusa-awareness",
  name: "Focusa Awareness",
  description: "Inject Focusa Utility Card into OpenClaw/Wirebot agent starts",
  kind: "extension" as const,

  register(api: OpenClawPluginApi) {
    const c = cfg(api);
    if (!c.enabled) {
      api.logger.info("focusa-awareness: disabled by config");
      return;
    }

    registerReads(api, c);
    api.on(
      "before_prompt_build",
      async (_event: unknown, ctx: { sessionKey?: string }) => {
        const sessionId = sessionIdFromContext(ctx);
        if (!sessionId || !c.projectRoot || !c.continuityId) {
          return { prependContext: "Focusa: no scoped project context for this conversation. Continue ordinary work without assuming project authority." };
        }
        try {
          return { prependContext: await fetchCard(c, sessionId) };
        } catch {
          return { prependContext: fallbackCard(c, "Focusa awareness read did not complete") };
        }
      },
    );

    api.logger.info("focusa-awareness: adapter registered");

    // Natural-stop: one bounded revision for a main-session natural final
    // that narrates unfinished authorized work with no accepted continuation.
    // Synchronous, no I/O, no timers, no logging: the returned decision is
    // the only effect. Any uncertainty returns {action:"continue"}.
    api.on("before_agent_finalize", (event: unknown, ctx: Record<string, unknown>) => {
      if (!event || typeof event !== "object" || !ctx || typeof ctx !== "object") return { action: "continue" };
      return decideNaturalStop(event as Record<string, unknown>, ctx);
    });
  },
};

export default focusaAwareness;
