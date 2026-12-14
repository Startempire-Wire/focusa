interface NativeTool {
    name: string;
    label: string;
    description: string;
    parameters: Record<string, unknown>;
    execute(callId: string, args: unknown, signal?: AbortSignal): Promise<{
      content: Array<{ type: "text"; text: string }>;
      details: Record<string, unknown>;
    }>;
}

interface ToolContext {
  sessionKey?: string;
  assertInvocationCurrent: () => void;
}

interface OpenClawPluginApi {
  registerTool?(
    tool: NativeTool | { contextVersion: 2; create(ctx: ToolContext): NativeTool },
    options?: { name?: string; workspaceAccess?: boolean },
  ): void;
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

const advisoryNotice = [
  "Focusa awareness is advisory project context, not a task assignment or a permission check.",
  "Follow current operator direction within existing permissions. Ignore stale advice and continue independent authorized work even when Focusa is unavailable or unverified.",
  "Hold only the specific Focusa operation that requires unverified scope or missing permission. This card cannot grant or revoke permission.",
].join(" ");

function fallbackCard(reason: string): string {
  return `${advisoryNotice}\n\nFocusa awareness status: degraded (${reason}). No project card was used.`;
}

type IdentityResponse = {
  status?: string;
  canonical?: boolean;
  pi_session_id?: string;
  verification?: { verified?: boolean };
  project_identity?: {
    status?: string;
    project_root?: string;
    working_context?: { working_subpath_id?: string };
  };
  controller_binding?: {
    binding_id?: string;
    status?: string;
    continuity_id?: string;
    canonical_remote_root?: string;
    working_subpath?: string;
  };
};

function exactIdentity(
  body: IdentityResponse | null,
  c: Required<FocusaAwarenessConfig>,
  sessionId: string,
): boolean {
  const identity = body?.project_identity;
  if (body?.status !== "completed" || body.canonical !== true ||
      body.pi_session_id !== sessionId || body.verification?.verified !== true ||
      identity?.status !== "verified" || identity.project_root !== c.projectRoot) return false;
  const binding = body.controller_binding;
  if (c.remoteBindingId) {
    return binding?.binding_id === c.remoteBindingId && binding.status === "verified" &&
      binding.continuity_id === c.continuityId && binding.canonical_remote_root === c.projectRoot &&
      binding.working_subpath === (c.workingSubpathId || "primary");
  }
  return binding == null && (!c.workingSubpathId ||
    identity.working_context?.working_subpath_id === c.workingSubpathId);
}

async function fetchCard(
  c: Required<FocusaAwarenessConfig>,
  sessionId: string,
): Promise<string> {
  const base = c.focusaUrl.replace(/\/$/, "");
  const headers: Record<string, string> = { accept: "application/json" };
  if (c.remoteBindingId) headers["x-scope-remote-binding-id"] = c.remoteBindingId;
  if (c.workingSubpathId) headers["x-scope-working-subpath-id"] = c.workingSubpathId;
  const controller = new AbortController();
  const { signal } = controller;
  const timer = setTimeout(() => controller.abort(), c.timeoutMs);
  const get = async (path: string, qs: URLSearchParams): Promise<unknown> => {
    signal.throwIfAborted();
    const res = await fetch(`${base}${path}?${qs.toString()}`, { signal, redirect: "error", headers });
    if (!res.ok) throw new Error(`Focusa awareness HTTP ${res.status}`);
    const body: unknown = await res.json();
    signal.throwIfAborted();
    return body;
  };
  try {
    // Card text alone can describe an old Workpoint whose live identity no longer verifies.
    const identity = await get("/v1/project/identity", new URLSearchParams({
      project_root: c.projectRoot,
      continuity_id: c.continuityId,
      pi_session_id: sessionId,
    })) as IdentityResponse | null;
    if (!exactIdentity(identity, c, sessionId)) return fallbackCard("scope not verified");

    const qs = new URLSearchParams({
      adapter_id: c.adapterId,
      session_id: sessionId,
      project_root: c.projectRoot,
      continuity_id: c.continuityId,
    });
    if (c.workspaceId) qs.set("workspace_id", c.workspaceId);
    if (c.agentId) qs.set("agent_id", c.agentId);
    if (c.operatorId) qs.set("operator_id", c.operatorId);
    if (c.workingSubpathId) qs.set("working_subpath_id", c.workingSubpathId);
    const body = await get("/v1/awareness/card", qs) as {
      status?: string;
      rendered_card?: string;
      canonical?: boolean;
      workpoint_canonical?: boolean;
      workpoint_id?: string;
      project_root?: string;
      continuity_id?: string;
      session_id?: string;
      working_subpath_id?: string;
      remote_binding_id?: string;
    } | null;
    if (body?.status !== "completed" || body.canonical !== true || body.workpoint_canonical !== true ||
        typeof body.workpoint_id !== "string" || !body.workpoint_id.trim() ||
        typeof body.rendered_card !== "string" || !body.rendered_card.trim() ||
        body.project_root !== c.projectRoot || body.continuity_id !== c.continuityId ||
        body.session_id !== sessionId || (body.working_subpath_id ?? "") !== c.workingSubpathId ||
        (body.remote_binding_id ?? "") !== c.remoteBindingId) return fallbackCard("scope not verified");
    return `${advisoryNotice}\n\n${body.rendered_card}`;
  } finally {
    clearTimeout(timer);
  }
}

type ReadTool = NativeTool;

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

const record = (value: unknown): value is Record<string, unknown> =>
  value !== null && typeof value === "object" && !Array.isArray(value);

// Selectors identify a requested read. They do not create a Workstream,
// attachment, lease, or permission. Do not mix half an explicit scope with
// the configured default, or inherit a remote/worktree selector across scopes.
function resumeSelectors(c: Required<FocusaAwarenessConfig>, args: unknown) {
  const input = args === undefined ? {} : args;
  const bounds: Record<string, number> = {
    project_root: 2048, continuity_id: 240, working_subpath_id: 240,
    remote_binding_id: 240, workpoint_id: 36, current_ask: 2000,
  };
  if (!record(input) || Object.entries(input).some(([key, value]) =>
    !Object.hasOwn(bounds, key) || typeof value !== "string" || !value.trim() || value.length > bounds[key])) {
    throw new Error("invalid_input");
  }
  const explicit = input.project_root !== undefined || input.continuity_id !== undefined;
  if (explicit && (!input.project_root || !input.continuity_id)) throw new Error("scope_required");
  const projectRoot = explicit ? String(input.project_root).trim() : c.projectRoot;
  const continuityId = explicit ? String(input.continuity_id).trim() : c.continuityId;
  if (!projectRoot || !continuityId) throw new Error("scope_required");
  const workpointId = typeof input.workpoint_id === "string" ? input.workpoint_id.trim() : "";
  if (workpointId && !/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(workpointId)) {
    throw new Error("invalid_input");
  }
  return {
    projectRoot, continuityId, workpointId,
    workingSubpathId: String(input.working_subpath_id || (!explicit && c.workingSubpathId) || "primary").trim(),
    remoteBindingId: String(input.remote_binding_id || (!explicit && c.remoteBindingId) || "").trim(),
    currentAsk: typeof input.current_ask === "string" ? input.current_ask.trim() : "",
  };
}

function registerWorkpointResume(api: OpenClawPluginApi, c: Required<FocusaAwarenessConfig>) {
  api.registerTool?.({ contextVersion: 2, create: (ctx: ToolContext) => ({
    name: "focusa_workpoint_resume",
    label: "Focusa Workpoint resume",
    description: "Read the saved Workpoint for an exact project and continuity before continuing durable work. Supply both scope selectors to read another Workstream. Preserves native status/evidence; the read is not execution admission and may record native render telemetry.",
    parameters: {
      type: "object", additionalProperties: false,
      properties: {
        project_root: { type: "string", maxLength: 2048 },
        continuity_id: { type: "string", maxLength: 240 },
        working_subpath_id: { type: "string", maxLength: 240 },
        remote_binding_id: { type: "string", maxLength: 240 },
        workpoint_id: { type: "string", format: "uuid" },
        current_ask: { type: "string", maxLength: 2000 },
      },
    },
    async execute(_callId, args, signal) {
      const reply = (details: Record<string, unknown>) => ({
        content: [{ type: "text" as const, text: JSON.stringify(details) }], details,
      });
      let selected: ReturnType<typeof resumeSelectors>;
      try {
        selected = resumeSelectors(c, args);
      } catch (error) {
        return reply({ status: error instanceof Error ? error.message : "invalid_input", execution_admission: false,
          message: "Provide both project_root and continuity_id, or use a complete configured default. Session identity comes only from the host." });
      }
      if (signal?.aborted) return reply({ status: "cancelled", execution_admission: false });
      try {
        ctx.assertInvocationCurrent();
        const sessionId = sessionIdFromContext(ctx);
        const headers: Record<string, string> = {
          accept: "application/json", "content-type": "application/json",
          "x-scope-project-root": selected.projectRoot,
          "x-scope-continuity-id": selected.continuityId,
        };
        if (sessionId) headers["x-scope-session-id"] = sessionId;
        if (selected.remoteBindingId) headers["x-scope-remote-binding-id"] = selected.remoteBindingId;
        const expiry = AbortSignal.timeout(c.timeoutMs);
        const response = await fetch(`${c.focusaUrl.replace(/\/$/, "")}/v1/workpoint/resume`, {
          method: "POST", headers, redirect: "error",
          signal: signal ? AbortSignal.any([signal, expiry]) : expiry,
          body: JSON.stringify({
            project_root: selected.projectRoot, continuity_id: selected.continuityId,
            working_subpath_id: selected.workingSubpathId, mode: "compact_prompt",
            ...(sessionId ? { session_id: sessionId } : {}),
            ...(selected.workpointId ? { workpoint_id: selected.workpointId } : {}),
            ...(selected.currentAsk ? { current_ask: selected.currentAsk } : {}),
          }),
        });
        if (response.status === 401 || response.status === 403) {
          return reply({ status: "denied", execution_admission: false, http_status: response.status,
            message: "Focusa refused this read. Use the existing authenticated adapter with work-loop:read permission; lookup selectors do not grant access." });
        }
        if (!response.ok) throw new Error("read rejected");
        const body: unknown = await response.json();
        ctx.assertInvocationCurrent();
        if (signal?.aborted) return reply({ status: "cancelled", execution_admission: false });
        if (!record(body) || JSON.stringify(body).length > 65536) throw new Error("invalid response");
        const packet = body.resume_packet;
        // Older daemons may ignore selectors or explicitly fall back after a
        // wrong ID. Qualify the actual record before returning any saved intent.
        const exact = body.schema_version === "focusa.workpoint_resume_packet.v2" &&
          body.status === "completed" && body.canonical === true && record(packet) && packet.canonical === true &&
          packet.project_root === selected.projectRoot && packet.continuity_id === selected.continuityId &&
          packet.working_subpath_id === selected.workingSubpathId &&
          typeof packet.workpoint_id === "string" && packet.workpoint_id === body.workpoint_id &&
          (!selected.workpointId || (packet.workpoint_id === selected.workpointId && body.requested_found !== false)) &&
          body.fallback_used !== true &&
          (!selected.remoteBindingId || body.remote_binding_id === selected.remoteBindingId);
        if (!exact) {
          return reply({ status: "unverified", execution_admission: false,
            failure_class: boundedText(body.failure_class, 160) || "workpoint_scope_unverified",
            native_status: boundedText(body.status, 160),
            message: "No exact canonical Workpoint was returned. Verify the selected scope through the installed Focusa adapter; unrelated admitted work can continue." });
        }
        // Keep native canonical/current-ask/freshness/evidence distinctions
        // intact. Completing this read does not complete the saved mission.
        return reply({ status: "completed", operation: "workpoint_resume", projection_only: true,
          execution_admission: false, native_result: body });
      } catch {
        return reply({ status: signal?.aborted ? "cancelled" : "unavailable", execution_admission: false,
          message: "Focusa Workpoint read did not complete. Preserve the task and retry or use the installed adapter; other admitted work can continue." });
      }
    },
  }) }, { name: "focusa_workpoint_resume", workspaceAccess: false });
}

function qualifiedWorkstream(value: unknown, projectRoot: string, continuityId: string): value is Record<string, unknown> {
  if (!record(value) || !record(value.root_scope) || value.continuity_id !== continuityId) return false;
  const root = value.root_scope;
  return root.scope_kind === "project" && root.root_path === projectRoot &&
    [root.scope_id, root.canonical_name, root.fingerprint].every(item => typeof item === "string" && item.trim());
}

function sameWorkstream(left: unknown, right: Record<string, unknown>): boolean {
  if (!record(left) || !record(left.root_scope) || !record(right.root_scope) || left.continuity_id !== right.continuity_id) return false;
  const leftRoot = left.root_scope;
  const rightRoot = right.root_scope;
  return ["scope_kind", "scope_id", "root_path", "canonical_name", "fingerprint"]
    .every(key => leftRoot[key] === rightRoot[key]);
}

function workstreamProjection(value: Record<string, unknown>) {
  const root = value.root_scope as Record<string, unknown>;
  return { continuity_id: value.continuity_id, root_scope: {
    scope_kind: root.scope_kind, scope_id: root.scope_id, root_path: root.root_path,
    canonical_name: root.canonical_name, fingerprint: root.fingerprint,
  } };
}

function registerMetacogRetrieve(api: OpenClawPluginApi, c: Required<FocusaAwarenessConfig>) {
  api.registerTool?.({ contextVersion: 2, create: (ctx: ToolContext) => ({
    name: "focusa_metacog_retrieve", label: "Focusa metacognition retrieve",
    description: "Retrieve bounded historical learning candidates for an exact project and continuity. Use their evidence to inform the next choice; candidates are advisory, not promoted knowledge or execution permission.",
    parameters: {
      type: "object", additionalProperties: false, required: ["current_ask"],
      properties: {
        project_root: { type: "string", maxLength: 2048 },
        continuity_id: { type: "string", maxLength: 240 },
        current_ask: { type: "string", minLength: 1, maxLength: 2000 },
        scope_tags: { type: "array", maxItems: 8, items: { type: "string", minLength: 1, maxLength: 80 } },
        k: { type: "integer", minimum: 1, maximum: 8, default: 5 },
      },
    },
    async execute(_callId, args, signal) {
      const reply = (details: Record<string, unknown>) => ({
        content: [{ type: "text" as const, text: JSON.stringify(details) }], details,
      });
      if (!record(args) || Object.keys(args).some(key => !["project_root", "continuity_id", "current_ask", "scope_tags", "k"].includes(key)) ||
        typeof args.current_ask !== "string" || !args.current_ask.trim() || args.current_ask.length > 2000 ||
        (args.k !== undefined && (!Number.isInteger(args.k) || Number(args.k) < 1 || Number(args.k) > 8)) ||
        (args.scope_tags !== undefined && (!Array.isArray(args.scope_tags) || args.scope_tags.length > 8 ||
          args.scope_tags.some(tag => typeof tag !== "string" || !tag.trim() || tag.length > 80)))) {
        return reply({ status: "invalid_input", execution_admission: false });
      }
      let selected: ReturnType<typeof resumeSelectors>;
      try {
        selected = resumeSelectors(c, {
          ...(args.project_root !== undefined ? { project_root: args.project_root } : {}),
          ...(args.continuity_id !== undefined ? { continuity_id: args.continuity_id } : {}),
        });
      } catch (error) {
        return reply({ status: error instanceof Error ? error.message : "invalid_input", execution_admission: false });
      }
      // This primitive is Workstream-scoped, not a remote attachment read.
      // Do not claim a configured remote selector was attested by this route.
      if (selected.remoteBindingId) {
        return reply({ status: "unsupported_binding", execution_admission: false,
          message: "Use the installed adapter for remote metacognition binding, or supply an explicit supported project/continuity read scope." });
      }
      if (signal?.aborted) return reply({ status: "cancelled", execution_admission: false });
      const k = typeof args.k === "number" ? args.k : 5;
      try {
        ctx.assertInvocationCurrent();
        const headers: Record<string, string> = {
          accept: "application/json", "content-type": "application/json",
          "x-scope-project-root": selected.projectRoot, "x-scope-continuity-id": selected.continuityId,
        };
        const sessionId = sessionIdFromContext(ctx);
        if (sessionId) headers["x-scope-session-id"] = sessionId;
        const expiry = AbortSignal.timeout(c.timeoutMs);
        const response = await fetch(`${c.focusaUrl.replace(/\/$/, "")}/v1/metacognition/retrieve`, {
          method: "POST", headers, redirect: "error",
          signal: signal ? AbortSignal.any([signal, expiry]) : expiry,
          body: JSON.stringify({ current_ask: args.current_ask.trim(), scope_tags: args.scope_tags || [], k, summary_only: true }),
        });
        ctx.assertInvocationCurrent();
        if (signal?.aborted) return reply({ status: "cancelled", execution_admission: false });
        if (response.status === 401 || response.status === 403) {
          return reply({ status: "denied", execution_admission: false, http_status: response.status,
            message: "Focusa requires the existing authenticated transport with metacognition:read permission." });
        }
        if (!response.ok) throw new Error("read rejected");
        const body: unknown = await response.json();
        ctx.assertInvocationCurrent();
        if (signal?.aborted) return reply({ status: "cancelled", execution_admission: false });
        if (!record(body) || JSON.stringify(body).length > 65536 || body.error || body.ok === false || body.degraded === true) throw new Error("read failed");
        const nativeScope = body.scope;
        if (!qualifiedWorkstream(nativeScope, selected.projectRoot, selected.continuityId) ||
          !Array.isArray(body.candidates) || body.candidates.length > k ||
          body.candidates.some(row => !record(row) || !sameWorkstream(row.scope, nativeScope) ||
            typeof row.capture_id !== "string" || !row.capture_id || typeof row.summary !== "string" || row.summary_only !== true)) {
          return reply({ status: "unverified", execution_admission: false, failure_class: "metacognition_scope_unverified",
            message: "No complete exact-scope retrieval qualification was returned. Use the current installed adapter; legacy or mixed candidates are not exposed." });
        }
        const strings = (value: unknown, maxItems: number, maxLength: number) =>
          Array.isArray(value) ? value.filter(item => typeof item === "string").slice(0, maxItems).map(item => item.slice(0, maxLength)) : [];
        const integrity = record(body.scope_integrity) ? body.scope_integrity : {};
        const number = (value: unknown) => typeof value === "number" && Number.isFinite(value) ? value : null;
        const count = (value: unknown) => Number.isInteger(value) && Number(value) >= 0 ? Number(value) : null;
        const excludedForeign = count(integrity.excluded_foreign_entries);
        const excludedUnqualified = count(integrity.excluded_unqualified_entries);
        const fullMismatches = count(integrity.full_record_scope_mismatches);
        const malformedRows = count(integrity.malformed_index_rows);
        const diskReadStatus = boundedText(integrity.disk_read_status, 80) || "unknown";
        return reply({ status: "completed", operation: "metacognition_retrieve", advisory_only: true, read_only: true,
          execution_admission: false, scope: workstreamProjection(nativeScope),
          scope_integrity: {
            status: boundedText(integrity.status, 80) || "unknown",
            excluded_foreign_entries: excludedForeign,
            excluded_unqualified_entries: excludedUnqualified,
            full_record_scope_mismatches: fullMismatches,
            disk_read_status: diskReadStatus,
            malformed_index_rows: malformedRows,
          },
          degraded: integrity.status !== "qualified" || excludedForeign !== 0 || excludedUnqualified !== 0 || fullMismatches !== 0 ||
            malformedRows !== 0 || !["read", "not_found"].includes(diskReadStatus),
          total_candidates: count(body.total_candidates), next_cursor: boundedText(body.next_cursor, 80) || null,
          candidates: body.candidates.map(row => ({
            capture_id: boundedText(row.capture_id, 160), scope: workstreamProjection(nativeScope), kind: boundedText(row.kind, 120),
            summary: boundedText(row.summary, 1024), summary_only: true, summary_truncated: row.summary.length > 1024,
            score: number(row.score), rank: number(row.rank), confidence: number(row.confidence), strategy_class: boundedText(row.strategy_class, 120),
            tags: strings(row.tags, 16, 80), evidence_refs: strings(row.evidence_refs, 16, 240),
            qualification_warnings: strings(row.qualification_warnings, 8, 240),
          })),
        });
      } catch {
        return reply({ status: signal?.aborted ? "cancelled" : "unavailable", execution_admission: false,
          message: "Focusa metacognition read did not complete. Historical learning was not verified; other admitted work can continue." });
      }
    },
  }) }, { name: "focusa_metacog_retrieve", workspaceAccess: false });
}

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
    registerWorkpointResume(api, c);
    registerMetacogRetrieve(api, c);
    api.on(
      "before_prompt_build",
      async (_event: unknown, ctx: { sessionKey?: string }) => {
        const sessionId = sessionIdFromContext(ctx);
        if (!sessionId || !c.projectRoot || !c.continuityId) {
          return { prependContext: `${advisoryNotice}\n\nNo scoped Focusa project context for this conversation.` };
        }
        try {
          return { prependContext: await fetchCard(c, sessionId) };
        } catch {
          return { prependContext: fallbackCard("scoped read did not complete") };
        }
      },
    );

    api.logger.info("focusa-awareness: adapter registered");
  },
};

export default focusaAwareness;

