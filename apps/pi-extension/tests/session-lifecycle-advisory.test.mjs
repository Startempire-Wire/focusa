import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import ts from "typescript";

const root = path.resolve(import.meta.dirname, "..");
const advisoryPath = path.join(root, "src", "lifecycle-advisory.ts");
const sessionPath = path.join(root, "src", "session.ts");
const turnsPath = path.join(root, "src", "turns.ts");
const source = fs.readFileSync(advisoryPath, "utf8");
const compiled = ts.transpileModule(source, {
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
  },
  fileName: advisoryPath,
}).outputText;
const module = { exports: {} };
vm.runInNewContext(compiled, {
  module,
  exports: module.exports,
  require: (specifier) => {
    if (specifier === "node:child_process")
      return {
        execFile: (_command, _args, _options, callback) =>
          callback(null, '{"operator":{"preferred_address":"Sir V3","timezone":"America/Los_Angeles","local_time":"2026-08-01T02:00:00-07:00"}}\n'),
      };
    throw new Error(`unexpected require: ${specifier}`);
  },
  Date,
  Error,
  Intl,
  process: { env: { TZ: "America/Los_Angeles", FOCUSA_PREFERRED_ADDRESS: "Sir V3" } },
  setTimeout: (fn) => fn(),
});
const { queueLifecycleAdvisory, queueStartupReceptionistTurn } = module.exports;

function input() {
  return {
    advisoryKey: "project:test:session:test",
    advisoryKind: "project_identity_bootstrap",
    title: "Project identity required.",
    content: "Verify project identity before project-aware writes.",
    reason: "session_start",
    projectRoot: "/projects/focusa",
    sessionId: "session:test",
  };
}

{
  const sent = [];
  const entries = [];
  const notices = [];
  const pi = {
    sendMessage(message, options) {
      sent.push({ message, options });
    },
    appendEntry(customType, data) {
      entries.push({ customType, data });
    },
  };
  const status = queueLifecycleAdvisory(
    pi,
    { hasUI: true, ui: { notify: (...args) => notices.push(args) } },
    input()
  );
  assert.equal(status, "queued");
  assert.equal(sent.length, 1);
  assert.equal(sent[0].message.customType, "focusa-lifecycle-advisory");
  assert.equal(sent[0].message.display, true);
  assert.equal(sent[0].options.triggerTurn, false);
  assert.equal(Object.keys(sent[0].options).length, 1);
  assert.equal(entries.length, 1);
  assert.equal(entries[0].customType, "focusa-lifecycle-advisory-outcome");
  assert.equal(entries[0].data.status, "queued");
  assert.equal(notices.length, 1);
}

{
  const sent = [];
  const entries = [];
  const status = queueLifecycleAdvisory(
    {
      sendMessage: (...args) => sent.push(args),
      appendEntry: (customType, data) => entries.push({ customType, data }),
    },
    { hasUI: false },
    input()
  );
  assert.equal(status, "skipped_headless");
  assert.equal(sent.length, 0);
  assert.equal(entries[0].data.status, "skipped_headless");
}

{
  const entries = [];
  const notices = [];
  const status = queueLifecycleAdvisory(
    {
      sendMessage() {
        throw new TypeError("simulated send failure");
      },
      appendEntry: (customType, data) => entries.push({ customType, data }),
    },
    { hasUI: true, ui: { notify: (...args) => notices.push(args) } },
    input()
  );
  assert.equal(status, "failed");
  assert.equal(entries[0].data.status, "failed");
  assert.equal(entries[0].data.failure_class, "TypeError");
  assert.equal(notices.length, 1);
  assert.match(notices[0][0], /no automatic agent turn was started/);
}

{
  const sent = [];
  const entries = [];
  const widgets = [];
  const notices = [];
  const receptionistInput = {
    ...input(),
    advisoryKey: "startup-receptionist:test",
    advisoryKind: "startup_receptionist",
    content: "Greet the operator and ask one friendly project question.",
  };
  const status = queueStartupReceptionistTurn(
    {
      sendMessage: (message, options) => sent.push({ message, options }),
      appendEntry: (customType, data) => entries.push({ customType, data }),
    },
    {
      hasUI: true,
      isIdle: () => true,
      ui: {
        setWidget: (...args) => widgets.push(args),
        notify: (...args) => notices.push(args),
      },
    },
    receptionistInput
  );
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(status, "queued");
  assert.equal(sent.length, 1);
  assert.equal(sent[0].message.customType, "focusa-startup-receptionist");
  assert.equal(sent[0].message.display, false);
  assert.equal(sent[0].options.triggerTurn, true);
  assert.equal(entries[0].data.status, "queued");
  assert.equal(widgets.length, 2);
  assert.match(widgets[0][1][0], /checking your recent projects and session context now/);
  assert.match(widgets[1][1][0], /Sir V3/);
  assert.match(widgets[1][1][0], /preparing a few clear options/);
  assert.equal(notices.length, 1);
}

{
  const entries = [];
  const status = queueStartupReceptionistTurn(
    {
      sendMessage() {
        throw new Error("must not send through stale context");
      },
      appendEntry: (customType, data) => entries.push({ customType, data }),
    },
    {
      hasUI: true,
      isIdle() {
        throw new Error("This extension ctx is stale after session replacement or reload");
      },
      ui: { setWidget() {}, notify() {} },
    },
    { ...input(), advisoryKey: "startup-receptionist:stale", advisoryKind: "startup_receptionist" }
  );
  await Promise.resolve();
  await Promise.resolve();
  assert.equal(status, "queued");
  assert.equal(entries.at(-1).data.status, "failed");
}

{
  const sent = [];
  const entries = [];
  let hasRequest = false;
  let dispatchPrepared = false;
  const pi = {
    sendMessage: (...args) => sent.push(args),
    appendEntry: (_type, data) => entries.push(data),
  };
  const ctx = { hasUI: true, isIdle: () => true };
  const controls = {
    isCurrent: () => !hasRequest,
    beforeDispatch: () => { dispatchPrepared = true; },
  };
  const advisory = { ...input(), advisoryKey: "startup-receptionist:operator-task", advisoryKind: "startup_receptionist" };
  assert.equal(queueStartupReceptionistTurn(pi, ctx, advisory, controls), "queued");
  hasRequest = true;
  await Promise.resolve();
  assert.deepEqual(sent, [], "the operator task supersedes the scheduled receptionist turn");
  assert.equal(dispatchPrepared, false, "must not alter thinking level for the operator's turn");
  assert.equal(entries.at(-1).status, "superseded");
  assert.equal(queueStartupReceptionistTurn(pi, ctx, advisory, controls), "superseded");
}

const sessionSource = fs.readFileSync(sessionPath, "utf8");
assert.doesNotMatch(sessionSource, /\.sendUserMessage\s*\(/);
assert.equal((sessionSource.match(/queueLifecycleAdvisory\s*\(/g) || []).length, 3);
assert.match(sessionSource, /project_scope_recovery/);
assert.match(sessionSource, /pi_unbound_project_advisory_outcome/);
assert.match(sessionSource, /pi_vital_project_root_advisory_outcome/);
assert.match(sessionSource, /queueStartupReceptionistTurn/);
assert.doesNotMatch(sessionSource, /Ask exactly one friendly, tailored question/);
assert.match(sessionSource, /follow it without a setup question/);
assert.match(sessionSource, /proceed with permitted read-only work even if no project is bound/);
assert.match(sessionSource, /only if there is no actionable request or a consequential ambiguity remains/);
assert.match(sessionSource, /require verified scope and authorization for the exact effect/);
assert.match(sessionSource, /preferred address, timezone, and current local time/);
assert.match(sessionSource, /never assume the operator is new to Focusa/);
assert.match(sessionSource, /bounded read-only scan/);
assert.match(sessionSource, /at least two levels deep/);
assert.match(sessionSource, /cap results at 20/);
assert.match(sessionSource, /optional guided setup/);
assert.match(sessionSource, /jump directly to a task without setup/);
assert.match(sessionSource, /Do not start project setup for an authorized ad hoc read/);
assert.match(sessionSource, /different repositories may be read without selecting one/);
assert.match(sessionSource, /Older Focusa projects may have no current project marker/);
assert.match(sessionSource, /git identity\/remotes, Beads, prior Pi sessions, persisted Workpoints/);
assert.match(sessionSource, /Never initialize, migrate, or add a project marker automatically/);
assert.match(sessionSource, /launch location is not project intent, consent to bind Focusa/);
assert.match(sessionSource, /Do not bind Focusa to cwd/);
assert.match(sessionSource, /ask where they want it/);
assert.match(sessionSource, /evidence-backed base-directory suggestions/);
assert.doesNotMatch(sessionSource, /North-star gate blocked durable project startup/);
assert.match(sessionSource, /Do not echo internal Focusa advisories/);
const turnsSource = fs.readFileSync(turnsPath, "utf8");
assert.match(turnsSource, /startupReceptionistTurn/);
assert.match(turnsSource, /contextMessages\.slice\(-8\)/);
assert.match(turnsSource, /Do not append internal Focusa packets/);

{
  const ast = ts.createSourceFile(turnsPath, turnsSource, ts.ScriptTarget.Latest, true);
  const projection = ast.statements.filter((node) => ts.isFunctionDeclaration(node) &&
    ["isCurrentAdHocRequest", "formatAdHocWorkingObjective"].includes(node.name?.text));
  assert.equal(projection.length, 2, "use the real Pi route projection");
  const statePath = path.join(root, "src", "state.ts");
  const stateAst = ts.createSourceFile(statePath, fs.readFileSync(statePath, "utf8"), ts.ScriptTarget.Latest, true);
  const bootstrap = stateAst.statements.filter((node) => ts.isFunctionDeclaration(node) &&
    ["makeSessionBootstrapAttachmentKey", "isSessionBootstrapAttachment"].includes(node.name?.text));
  const helpers = bootstrap.map(node => node.getText(stateAst).replace(/^export /, "")).join("\n");
  const js = ts.transpileModule(`${helpers}\n${projection.map(node => node.getText(ast)).join("\n")}`, {
    compilerOptions: { target: ts.ScriptTarget.ES2022 },
  }).outputText;
  const { render, makeKey } = vm.runInNewContext(`${js}\n({ render: formatAdHocWorkingObjective, makeKey: makeSessionBootstrapAttachmentKey })`, { process });
  const key = makeKey("pi-a");
  const ask = { sessionId: "pi-a", kind: "instruction", sessionRoute: "ad_hoc", text: "Investigate test repos A and B. Do not change either." };
  const route = render(key, ask);
  assert.match(route, /goal-directed ad hoc work/);
  assert.ok(route.includes(ask.text), "preserve the full objective and its restrictions");
  assert.match(route, /not a project goal or authorization/);
  const correction = { ...ask, kind: "correction", text: "Only investigate B. Keep it read-only." };
  assert.ok(render(key, correction).includes(correction.text));
  assert.ok(!render(key, correction).includes(ask.text), "the current request replaces stale direction");
  assert.equal(render(undefined, ask), "");
  assert.equal(render(key, { ...ask, sessionId: "pi-b" }), "");
  assert.equal(render(key, { ...ask, kind: "meta" }), "");
  assert.equal(render(key, { ...ask, sessionRoute: undefined }), "", "an unavailable formal route cannot silently become ad hoc");
  assert.equal(render({ ...key, attachment_id: "not-bootstrap" }, ask), "");
  assert.equal(render({ ...key, instance_id: "pi-other-process" }, ask), "");
  for (const scope_kind of ["project", "host"]) {
    assert.equal(render({ ...key, workstream: { ...key.workstream, root_scope: { scope_kind, scope_id: `${scope_kind}:verified` } } }, ask), "");
  }
}

{
  const ast = ts.createSourceFile(turnsPath, turnsSource, ts.ScriptTarget.Latest, true);
  const guard = ast.statements.find((node) =>
    ts.isFunctionDeclaration(node) && node.name?.text === "projectBrowserScopeBlock");
  const js = ts.transpileModule(guard.getText(ast), {
    compilerOptions: { target: ts.ScriptTarget.ES2022 },
  }).outputText;
  const project = { workstream: { root_scope: { scope_kind: "project", scope_id: "project:fixture", root_path: "/fixture" }, continuity_id: "thread" } };
  const privateSession = { workstream: { root_scope: { scope_kind: "host" } } };
  const point = { canonical: true, project_root: "/fixture", continuity_id: "thread", workpoint_id: "current" };
  const block = vm.runInNewContext(`${js}\nprojectBrowserScopeBlock`, {
    getAttachmentRuntime: () => ({}), isCurrentAdHocRequest: key => key === privateSession,
    getScopedWorkpointPacket: () => point,
  });
  const exact = { project_ref: "project:fixture", continuity_id: "thread", workpoint_ref: "current" };
  for (const tool of ["uiai_search", "uiai_source_to_markdown", "uiai_browser_open", "uiai_browser_read", "uiai_browser_screenshot", "uiai_screenshot"]) {
    assert.match(block(project, tool, {}), /verified Focusa evidence scope/);
    assert.match(block(project, tool, { focusa_scope: { unrelated: true } }), /cannot turn project work/);
    assert.equal(block(project, tool, { focusa_scope: exact }), undefined);
    assert.equal(block(project, tool, { focusa_scope: { project_root: "/fixture", continuity_ref: "thread", workpoint_id: "current" } }), undefined);
    for (const conflict of [{ project_ref: "other" }, { project_root: "/foreign" }, { project: "other" },
      { continuity_ref: "foreign" }, { workpoint_id: "old" }, { workstream_key: "/other::thread" }]) {
      assert.match(block(project, tool, { focusa_scope: { ...exact, ...conflict } }), /verified Focusa/);
    }
    assert.match(block(project, tool, { focusa_scope: { project_ref: "project:fixture" } }), /verified Focusa/);
    assert.match(block(project, "mcp", { tool, args: JSON.stringify({ session_mode: "ad_hoc" }) }), /verified Focusa/);
    assert.equal(block(project, "mcp__uiai_browser", { tool, args: { focusa_scope: exact } }), undefined);
    assert.equal(block(privateSession, tool, {}), undefined);
    assert.match(block(privateSession, tool, { focusa_scope: exact }), /unsealed/);
    assert.match(block(undefined, tool, {}), /verified Focusa/);
  }
  assert.equal(block(project, "uiai_browser_close", {}), undefined, "cleanup must not require evidence scope");
}

console.log("PASS: startup yields; ad hoc objectives are isolated; project browser scope cannot be omitted");
