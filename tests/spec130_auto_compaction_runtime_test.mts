import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { makeAttachmentKey, runWithAttachmentRuntime } from "../apps/pi-extension/src/state.ts";
import { registerVerifiedScopeRef } from "../apps/pi-extension/src/scoped-state.ts";
import { selectFrozenCompactionPolicy } from "../apps/pi-extension/src/compaction-policy-adapter.ts";
import {
  proactiveCompactionDecision,
  registerAutoCompaction,
} from "../apps/pi-extension/src/auto-compaction.ts";
import {
  loadConfig,
  saveConfigOverrides,
} from "../apps/pi-extension/src/config.ts";

function assert(condition: any, message: string): asserts condition {
  if (!condition) throw new Error(message);
}

const below = proactiveCompactionDecision({
  tokens: 250_000,
  contextWindow: 372_000,
  percent: 67.2,
});
assert(!below.trigger, "below-threshold context triggered compaction");
assert(below.reserveTokens === 37_200, "adaptive reserve mismatch");
assert(below.triggerAtTokens === 256_000, "balanced/absolute trigger mismatch");

const pressured = proactiveCompactionDecision({
  tokens: 371_566,
  contextWindow: 372_000,
  percent: 99.88,
});
assert(pressured.trigger, "pressure context did not trigger compaction");
assert(pressured.reason === "context_pressure", "pressure reason mismatch");

const smallWindow = proactiveCompactionDecision({
  tokens: 112_000,
  contextWindow: 128_000,
  percent: 87.5,
});
assert(smallWindow.reserveTokens === 16_384, "minimum reserve mismatch");
assert(
  smallWindow.triggerAtTokens === 89_600,
  "small-window balanced trigger mismatch",
);
assert(smallWindow.trigger, "small-window pressure did not trigger");

const unknown = proactiveCompactionDecision({
  tokens: null,
  contextWindow: 372_000,
  percent: null,
});
assert(
  !unknown.trigger && unknown.reason === "unknown_usage",
  "unknown usage was not fail-open",
);

const disabled = proactiveCompactionDecision(
  { tokens: 371_566, contextWindow: 372_000, percent: 99.88 },
  {
    enabled: false,
    triggerPercent: 70,
    tokenCap: 256_000,
    reserveTokens: 16_384,
    reservePercent: 10,
    cooldownMs: 60_000,
  },
);
assert(
  !disabled.trigger && disabled.reason === "disabled",
  "disabled policy triggered compaction",
);

const customized = proactiveCompactionDecision(
  { tokens: 121_000, contextWindow: 200_000, percent: 60.5 },
  {
    enabled: true,
    triggerPercent: 60,
    tokenCap: 0,
    reserveTokens: 8_192,
    reservePercent: 5,
    cooldownMs: 30_000,
  },
);
assert(
  customized.triggerAtTokens === 120_000,
  "custom trigger percentage was ignored",
);
assert(customized.trigger, "custom compaction policy did not trigger");

const configRoot = mkdtempSync(
  join(tmpdir(), "focusa-auto-compaction-config-"),
);
try {
  const saved = saveConfigOverrides(configRoot, {
    autoCompactionEnabled: false,
    compactPct: 60,
    autoCompactionTokenCap: 192_000,
    autoCompactionReserveTokens: 32_768,
    autoCompactionReservePct: 15,
    autoCompactionCooldownMs: 120_000,
  });
  assert(
    saved.errors.length === 0,
    `saved compaction config was invalid: ${saved.errors.join(", ")}`,
  );
  const reloaded = loadConfig(configRoot).config;
  assert(!reloaded.autoCompactionEnabled, "enabled option did not persist");
  assert(reloaded.compactPct === 60, "trigger percentage did not persist");
  assert(
    reloaded.autoCompactionTokenCap === 192_000,
    "token cap did not persist",
  );
  assert(
    reloaded.autoCompactionReserveTokens === 32_768,
    "reserve tokens did not persist",
  );
  assert(
    reloaded.autoCompactionReservePct === 15,
    "reserve percent did not persist",
  );
  assert(
    reloaded.autoCompactionCooldownMs === 120_000,
    "cooldown did not persist",
  );
} finally {
  rmSync(configRoot, { recursive: true, force: true });
}

for (const provider of ["openai-codex", "openai-codex-account-2", "openai-codex-account-12"]) {
  const decide = (tokens: number, window = 1_000_000) => proactiveCompactionDecision(
    { tokens, contextWindow: 1_000_000, percent: tokens / 10_000 }, undefined,
    { provider, contextWindow: window }
  );
  assert(!decide(499_999).trigger && decide(500_000).trigger, `${provider}: wrong 500k boundary`);
  assert(decide(256_000, 272_000).trigger, "smaller active window lost its safety threshold");
  assert(!decide(Number.NaN).trigger, "invalid usage triggered compaction");
}
assert(proactiveCompactionDecision({ tokens: 256_000, contextWindow: 1_000_000, percent: 25.6 },
  undefined, { provider: "other" }).trigger, "unrelated provider lost its cap");

const handlers = new Map<string, Function[]>();
const appendedEntries: Array<{ type: string; data: any }> = [];
const pi = {
  on(name: string, handler: Function) {
    const current = handlers.get(name) || [];
    current.push(handler);
    handlers.set(name, current);
  },
  appendEntry(type: string, data: any) { appendedEntries.push({ type, data }); },
  sendUserMessage() { throw new Error("auto rollover/prompt replay must not be used"); },
};
registerAutoCompaction(pi as any, undefined, () => ({ focusaExtensionBuild: "test-current" } as any));
assert(handlers.has("agent_end"), "agent_end fallback not registered");
assert(
  handlers.has("agent_settled"),
  "agent_settled idle-boundary fallback not registered",
);
assert(handlers.has("session_compact"), "session_compact reset not registered");
assert(handlers.has("input"), "input passthrough guard not registered");

let usage: any = { tokens: 371_566, contextWindow: 372_000, percent: 99.88 };
let compactCalls = 0;
let compactOptions: any;
let idle = true;
const statuses: Array<[string, string | undefined]> = [];
const branch = [
  { type: "message", id: "a", message: { role: "user", content: "x".repeat(100_000) } },
  { type: "message", id: "b", message: { role: "assistant", content: "x".repeat(100_000) } },
  { type: "message", id: "c", message: { role: "user", content: "x".repeat(100_000) } },
  { type: "message", id: "d", message: { role: "assistant", content: "x".repeat(100_000) } },
];
const ctx = {
  cwd: "/tmp/spec130-auto-compaction",
  hasUI: true,
  isIdle: () => idle,
  hasPendingMessages: () => false,
  getContextUsage: () => usage,
  sessionManager: {
    getSessionId: () => "spec130-auto-compaction-session",
    getSessionFile: () => "/tmp/spec130-auto-compaction-session.jsonl",
    getBranch: () => branch,
  },
  compact(options: any) {
    compactCalls += 1;
    compactOptions = options;
  },
  ui: {
    setStatus(key: string, value: string | undefined) {
      statuses.push([key, value]);
    },
    notify() {},
  },
};
const invoke = async (name: string, ...args: any[]) => {
  for (const handler of handlers.get(name) || []) await handler(...args);
};
await invoke("session_start", {}, ctx);
const inputResults = [];
for (const handler of handlers.get("input") || []) {
  inputResults.push(await handler({ text: "operator steering", images: [{ type: "image" }] }, ctx));
}
assert(inputResults.every((result: any) => result?.action === "continue"), "high-pressure input was intercepted");
assert(compactCalls === 0, "input hook attempted extension-owned emergency compaction");
assert(!appendedEntries.some((entry) => entry.type === "focusa-held-critical-input"), "input was held outside Pi prompt flow");
await invoke("agent_end", {}, ctx);
assert(compactCalls === 0, "agent_end raced Pi native post-run compaction");
await invoke("agent_settled", {}, ctx);
assert(compactCalls === 1, "settled pressure did not invoke ctx.compact");
assert(
  typeof compactOptions.onComplete === "function",
  "completion callback missing",
);
assert(typeof compactOptions.onError === "function", "error callback missing");
assert(
  statuses.some(([key]) => key === "focusa-auto-compaction"),
  "status not exposed",
);

await invoke("agent_settled", {}, ctx);
assert(compactCalls === 1, "pending compaction was duplicated");
compactOptions.onComplete({});

// A busy settled boundary remains suppressed; the next idle settled boundary
// rechecks pressure without using agent_end as a second compaction owner.
await invoke("session_start", {}, ctx);
usage = { tokens: 371_566, contextWindow: 372_000, percent: 99.88 };
idle = false;
await invoke("agent_settled", {}, ctx);
assert(compactCalls === 1, "busy settled boundary should not compact");
idle = true;
await invoke("agent_settled", {}, ctx);
assert(
  compactCalls === 2,
  "settled idle boundary did not recover skipped compaction",
);
compactOptions.onComplete({});

// Native Pi gets first chance: unknown usage at the authoritative settled
// boundary cannot issue a duplicate Focusa compaction.
await invoke("session_start", {}, ctx);
usage = { tokens: null, contextWindow: 372_000, percent: null };
await invoke("agent_end", {}, ctx);
await invoke("agent_settled", {}, ctx);
assert(compactCalls === 2, "unknown settled usage duplicated native compaction");

usage = { tokens: 279_413, contextWindow: 272_000, percent: 102.73 };
for (const reason of ["threshold", "overflow", "manual"]) {
  await invoke("session_start", {}, ctx);
  const preparation = { tokensBefore: usage.tokens, settings: { reserveTokens: 500_000 },
    messagesToSummarize: [], turnPrefixMessages: [branch[0].message] };
  for (const before of handlers.get("session_before_compact") || []) {
    const result = await before({ reason, preparation }, ctx);
    assert(!result?.cancel, "optional estimate cancelled native recovery");
  }
  await invoke("session_compact_failed", { reason, aborted: true }, ctx);
  await invoke("agent_settled", {}, ctx);
  assert(compactCalls === 2, "native failure raced a second compaction");
}
await invoke("session_start", {}, ctx);
await invoke("agent_settled", { aborted: true }, ctx);
assert(compactCalls === 2, "aborted turn was restarted");
const originalFetch = globalThis.fetch;
const resolutions: any[] = [];
const model = { provider: "openai-codex-account-2", id: "fixture-a", contextWindow: 1_000_000, maxTokens: 64000 };
const projectRoot = ctx.cwd;
registerVerifiedScopeRef({ scope_kind: "project", scope_id: "fixture", root_path: projectRoot,
  canonical_name: "fixture", fingerprint: "test-fingerprint" });
const attached = (continuityId: string) => makeAttachmentKey({ projectRoot, continuityId,
  sessionId: ctx.sessionManager.getSessionId(), attachmentId: "verified-attachment" });
const active = { ...ctx, model };
const selection = () => selectFrozenCompactionPolicy(active as any,
  { percent: 55, branchEntryCount: 4 } as any, { contextWindow: 1_000_000, nativeCompaction: "supported" } as any);
try {
  globalThis.fetch = async (url, opts) => {
    if (!String(url).endsWith("/compaction/policy/resolve")) return Response.json({ status: "observed" });
    const facts = JSON.parse(String(opts?.body)).runtime_facts;
    const stream = new Headers(opts?.headers).get("X-Scope-Continuity-Id");
    resolutions.push({ facts, stream });
    return Response.json({ schema: "focusa.compaction_policy_resolve_result.v1", status: "resolved",
      runtime_fingerprint: { segment_key: "segment" }, workstream_hash: stream,
      lease: { lease_id: "lease-" + stream, policy_id: "policy" },
      resolution: { selected: { policy_id: "policy", revision: "test", checkpoint_at_tokens: 1,
        compact_at_tokens: 500000, hard_at_tokens: 900000 } } });
  };
  await invoke("before_agent_start", {}, active);
  assert(!resolutions.length, "unbound startup sent a scoped resolution");
  await runWithAttachmentRuntime(attached("a"), async () => {
    await invoke("before_agent_start", {}, active);
    await invoke("before_agent_start", {}, active);
    assert(resolutions.length === 1 && resolutions[0].stream === "a", "wrong resolution count or scope");
    const facts = resolutions[0].facts;
    assert(facts.adapter_revision === "test-current" && facts.max_output_tokens === 64000 &&
      facts.attachment_id === "verified-attachment", "invented or stale adapter identity");
    assert(selection().deterministicKey === "lease-a:native_compact", "lease did not reach consumer");
    model.id = "fixture-b";
    await invoke("model_select", {}, active);
    assert(resolutions[1].facts.model_id_raw === model.id, "model switch left stale runtime facts");
  });
  await runWithAttachmentRuntime(attached("b"), async () => {
    assert(selection().reason !== "rust_policy_lease", "foreign lease crossed workstreams");
    await invoke("before_agent_start", {}, active);
    assert(selection().deterministicKey === "lease-b:native_compact", "new scope was not resolved");
  });
} finally { globalThis.fetch = originalFetch; }
console.log("PASS: Spec 130 automatic compaction fallback and scoped runtime delivery");
