import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test, { after } from 'node:test';
import plugin from './dist/index.js';

// The request/response shapes are from Focusa be40021a:
// crates/focusa-api/src/routes/workpoint.rs (WorkpointResumeRequest,
// workpoint_packet, resume); native tool factory context is OpenClaw
// ba32dcf src/plugins/tool-types.ts and plugin-api.types.ts. Transport is
// controlled here; these are adapter tests, not live attachment/daemon proof.
const ID = 'a1111111-1111-4111-8111-111111111111';
const OTHER_ID = 'b2222222-2222-4222-8222-222222222222';
const fixtureRoot = mkdtempSync(join(tmpdir(), 'focusa-native-workpoint-'));
after(() => rmSync(fixtureRoot, { recursive: true, force: true }));
const LIFE_ROOT = join(fixtureRoot, 'life');
const BUSINESS_ROOT = join(fixtureRoot, 'business');
const CONFIGURED_ROOT = join(fixtureRoot, 'configured');
const OTHER_ROOT = join(fixtureRoot, 'other');
const NEW_ROOT = join(fixtureRoot, 'new');
const scope = { project_root: LIFE_ROOT, continuity_id: 'life-admin' };

function packet(selectors = scope, changes = {}) {
  return {
    status: 'completed', operation_status: 'completed', workpoint_status: 'active',
    schema_version: 'focusa.workpoint_resume_packet.v2', canonical: true, workpoint_id: ID,
    canonical_for_saved_scope: true, matches_current_ask_scope: true,
    action_authority_for_current_ask: true, degraded: false,
    resume_packet: {
      canonical: true, workpoint_id: ID, ...selectors, working_subpath_id: 'primary',
      status: 'active', mission: 'Complete the current authorized task',
      next_slice: 'Inspect the existing result', updated_at: '2026-12-13T10:00:00Z',
      verification_records: [], stale_note: null,
    },
    details: { tool_result_v1: { ok: true, canonical: true, side_effects: [], retry: { safe: true } } },
    ...changes,
  };
}

function registration(config = {}) {
  const registrations = [];
  const hooks = new Map();
  plugin.register({
    pluginConfig: { focusaUrl: 'https://focusa.invalid', ...config },
    logger: { info() {}, warn() {} },
    on(name, handler) { hooks.set(name, handler); },
    registerTool(tool, options) { registrations.push({ tool, options }); },
  });
  const entry = registrations.find(row => row.options?.name === 'focusa_workpoint_resume');
  assert.ok(entry, 'a callable native Workpoint tool must be registered, not just cataloged');
  assert.equal(entry.tool.contextVersion, 2);
  assert.equal(typeof entry.tool.create, 'function');
  return { create: (ctx = {}) => entry.tool.create({ assertInvocationCurrent() {}, ...ctx }), entry, registrations, hooks };
}

const success = body => ({ ok: true, status: 200, json: async () => structuredClone(body) });

test('declared native tool is reachable through the current host factory contract', () => {
  const { create, entry, registrations } = registration();
  const names = registrations.map(row => row.options?.name || row.tool.name);
  const manifest = JSON.parse(readFileSync(new URL('./openclaw.plugin.json', import.meta.url)));
  assert.deepEqual(names, manifest.contracts.tools);
  assert.equal(create().name, 'focusa_workpoint_resume');
  assert.equal(entry.options.workspaceAccess, false);
});

test('exact native request uses host session metadata and returns intact saved-state qualifiers', async (t) => {
  const native = packet();
  t.mock.method(globalThis, 'fetch', async (url, options) => {
    assert.equal(url, 'https://focusa.invalid/v1/workpoint/resume');
    assert.equal(options.method, 'POST');
    assert.equal(options.redirect, 'error');
    assert.equal(options.headers['x-scope-project-root'], scope.project_root);
    assert.equal(options.headers['x-scope-continuity-id'], scope.continuity_id);
    assert.equal(options.headers['x-scope-session-id'], 'native-session');
    assert.deepEqual(JSON.parse(options.body), { ...scope, working_subpath_id: 'primary',
      session_id: 'native-session', mode: 'compact_prompt', current_ask: 'Continue the task' });
    return success(native);
  });
  const result = (await registration().create({ sessionKey: 'native-session' })
    .execute('read', { ...scope, current_ask: 'Continue the task' })).details;
  assert.equal(result.status, 'completed');
  assert.equal(result.projection_only, true);
  assert.equal(result.execution_admission, false);
  assert.deepEqual(result.native_result, native);
  assert.equal(result.native_result.workpoint_status, 'active');
});

test('life and business scopes do not inherit the configured remote/worktree binding', async (t) => {
  const seen = [];
  t.mock.method(globalThis, 'fetch', async (_url, options) => {
    const body = JSON.parse(options.body);
    seen.push(body);
    assert.equal(options.headers['x-scope-remote-binding-id'], undefined);
    assert.equal(body.working_subpath_id, 'primary');
    return success(packet({ project_root: body.project_root, continuity_id: body.continuity_id }));
  });
  const tool = registration({ projectRoot: CONFIGURED_ROOT, continuityId: 'default',
    remoteBindingId: 'remote-default', workingSubpathId: 'linked-default' }).create();
  const business = { project_root: BUSINESS_ROOT, continuity_id: 'revenue' };
  const outputs = await Promise.all([tool.execute('life', scope), tool.execute('business', business)]);
  assert.deepEqual(outputs.map(row => row.details.native_result.resume_packet.project_root), [scope.project_root, business.project_root]);
  assert.deepEqual(seen.map(body => body.continuity_id).sort(), ['life-admin', 'revenue']);
});

test('a new native session resumes the same durable scope without inventing identity', async (t) => {
  const sessions = [];
  t.mock.method(globalThis, 'fetch', async (_url, options) => {
    const body = JSON.parse(options.body);
    sessions.push(body.session_id);
    assert.equal(body.continuity_id, scope.continuity_id);
    assert.equal(body.session_identity, undefined);
    return success(packet());
  });
  const { create } = registration({ projectRoot: scope.project_root, continuityId: scope.continuity_id });
  const first = await create({ sessionKey: 'session-before-reset' }).execute('first', {});
  const second = await create({ sessionKey: 'session-after-reset' }).execute('second', {});
  const noSession = await create().execute('lookup', {});
  assert.deepEqual(sessions, ['session-before-reset', 'session-after-reset', undefined]);
  for (const result of [first, second, noSession]) assert.equal(result.details.native_result.workpoint_id, ID);
});

test('missing, partial, malformed, or caller-authored session inputs do not reach the daemon', async (t) => {
  const fetch = t.mock.method(globalThis, 'fetch', async () => assert.fail('invalid selection must not fetch'));
  const bare = registration().create();
  const configured = registration({ projectRoot: CONFIGURED_ROOT, continuityId: 'default' }).create();
  for (const args of [{}, { project_root: NEW_ROOT }, { continuity_id: 'new' }]) {
    assert.equal((await bare.execute('missing', args)).details.status, 'scope_required');
  }
  assert.equal((await configured.execute('partial', { continuity_id: 'new' })).details.status, 'scope_required');
  for (const args of [null, [], { ...scope, session_id: 'invented' }, { ...scope, current_ask: 'x'.repeat(2001) },
    { ...scope, workpoint_id: 'not-an-id' }, { ...scope, continuity_id: '' },
    Object.defineProperty({ ...scope }, '__proto__', { value: 'unexpected', enumerable: true })]) {
    assert.equal((await bare.execute('invalid', args)).details.status, 'invalid_input');
  }
  assert.equal(fetch.mock.callCount(), 0);
});

test('foreign or legacy replies never expose another Workstream next action', async (t) => {
  let body = packet();
  t.mock.method(globalThis, 'fetch', async () => success(body));
  const tool = registration().create();
  const corrupt = [
    p => { p.resume_packet.project_root = OTHER_ROOT; },
    p => { p.resume_packet.continuity_id = 'other'; },
    p => { p.resume_packet.working_subpath_id = 'linked'; },
    p => { p.canonical = false; },
    p => { delete p.canonical; },
    p => { p.resume_packet.canonical = false; },
    p => { delete p.schema_version; },
    p => { p.workpoint_id = OTHER_ID; },
  ];
  for (const change of corrupt) {
    body = packet(); change(body); body.resume_packet.next_slice = 'foreign private action';
    const result = await tool.execute('foreign', scope);
    assert.equal(result.details.status, 'unverified');
    assert.doesNotMatch(JSON.stringify(result), /foreign private action/);
  }
});

test('wrong-ID native fallback is not relabeled as the requested Workpoint', async (t) => {
  let body = packet({}, { workpoint_id: OTHER_ID, fallback_used: true, requested_found: false });
  body.resume_packet = { ...packet().resume_packet, workpoint_id: OTHER_ID, next_slice: 'fallback private action' };
  t.mock.method(globalThis, 'fetch', async () => success(body));
  const tool = registration().create();
  const wrong = await tool.execute('wrong-id', { ...scope, workpoint_id: ID });
  assert.equal(wrong.details.status, 'unverified');
  assert.doesNotMatch(JSON.stringify(wrong), /fallback private action/);
  body = packet();
  assert.equal((await tool.execute('correct-id', { ...scope, workpoint_id: ID })).details.status, 'completed');
});

test('exact worktree and remote binding selectors must both be verified', async (t) => {
  const body = packet(scope, { remote_binding_id: 'enrolled', execution_admission: false,
    action_authority_for_current_ask: false, degraded: true });
  body.resume_packet.working_subpath_id = 'linked';
  body.resume_packet.stale_note = 'Recheck evidence after this older checkpoint';
  t.mock.method(globalThis, 'fetch', async (_url, options) => {
    assert.equal(options.headers['x-scope-remote-binding-id'], 'enrolled');
    assert.equal(JSON.parse(options.body).working_subpath_id, 'linked');
    assert.equal(JSON.parse(options.body).session_identity, undefined);
    return success(body);
  });
  const tool = registration().create({ sessionKey: 'native' });
  const args = { ...scope, working_subpath_id: 'linked', remote_binding_id: 'enrolled' };
  const result = (await tool.execute('remote', args)).details;
  assert.equal(result.status, 'completed');
  assert.equal(result.native_result.action_authority_for_current_ask, false);
  assert.equal(result.native_result.degraded, true);
  assert.equal(result.native_result.resume_packet.stale_note, body.resume_packet.stale_note);
  body.remote_binding_id = 'foreign';
  assert.equal((await tool.execute('foreign-remote', args)).details.status, 'unverified');
});

test('permission refusal remains distinct from unavailable or absent work', async (t) => {
  let status = 403;
  t.mock.method(globalThis, 'fetch', async () => ({ ok: false, status, json: async () => { throw Error('private'); } }));
  const tool = registration().create();
  for (status of [401, 403]) {
    const result = (await tool.execute('denied', scope)).details;
    assert.equal(result.status, 'denied');
    assert.equal(result.http_status, status);
    assert.equal(result.execution_admission, false);
  }
  status = 503;
  assert.equal((await tool.execute('offline', scope)).details.status, 'unavailable');
});

test('native not-found and current-ask conflict preserve refusal without saved intent', async (t) => {
  let body = { status: 'not_found', canonical: false, execution_admission: false };
  t.mock.method(globalThis, 'fetch', async () => success(body));
  const tool = registration().create();
  let result = (await tool.execute('missing', scope)).details;
  assert.equal(result.status, 'unverified');
  assert.equal(result.native_status, 'not_found');
  body = { status: 'rejected_current_ask_scope_conflict', failure_class: 'scope_conflict',
    canonical: false, resume_packet: { next_slice: 'foreign task' } };
  result = (await tool.execute('conflict', scope)).details;
  assert.equal(result.failure_class, 'scope_conflict');
  assert.doesNotMatch(JSON.stringify(result), /foreign task/);
});

test('cancelled or revoked invocation never returns retained continuation', async (t) => {
  const controller = new AbortController();
  const fetch = t.mock.method(globalThis, 'fetch', async () => { controller.abort(); return success(packet()); });
  const tool = registration().create();
  assert.equal((await tool.execute('already-cancelled', scope, AbortSignal.abort())).details.status, 'cancelled');
  assert.equal(fetch.mock.callCount(), 0);
  const missingGuard = registration().entry.tool.create({ sessionKey: 'native' });
  assert.equal((await missingGuard.execute('unsupported-host', scope)).details.status, 'unavailable');
  assert.equal(fetch.mock.callCount(), 0);
  assert.equal((await tool.execute('mid-read', scope, controller.signal)).details.status, 'cancelled');
  let checks = 0;
  fetch.mock.mockImplementation(async () => success(packet()));
  const stale = registration().create({ assertInvocationCurrent() { if (++checks > 1) throw Error('private revoked reason'); } });
  const result = await stale.execute('revoked', scope);
  assert.equal(result.details.status, 'unavailable');
  assert.doesNotMatch(JSON.stringify(result), /Inspect the existing result|private revoked reason/);
});

test('request timeout and native projection size refusal stay bounded', async (t) => {
  const fetch = t.mock.method(globalThis, 'fetch', async (_url, options) => new Promise((_resolve, reject) => {
    options.signal.addEventListener('abort', () => reject(options.signal.reason), { once: true });
  }));
  const tool = registration({ timeoutMs: 100 }).create();
  // Keep a test-only handle alive: AbortSignal.timeout intentionally uses an unref timer.
  const keepAlive = setTimeout(() => {}, 500);
  try { assert.equal((await tool.execute('timeout', scope)).details.status, 'unavailable'); }
  finally { clearTimeout(keepAlive); }
  const body = packet(); body.resume_packet.next_slice = 'x'.repeat(66000);
  fetch.mock.mockImplementation(async () => success(body));
  assert.equal((await tool.execute('oversized', scope)).details.status, 'unavailable');
});

test('new evidence and next_slice are read again after a session restart, with no sibling contamination', async (t) => {
  const state = new Map([
    ['life-admin', packet()],
    ['business', packet({ project_root: BUSINESS_ROOT, continuity_id: 'business' })],
  ]);
  t.mock.method(globalThis, 'fetch', async (_url, options) => success(state.get(JSON.parse(options.body).continuity_id)));
  const { create } = registration();
  const before = (await create({ sessionKey: 'before' }).execute('before', scope)).details.native_result;
  assert.equal(before.resume_packet.next_slice, 'Inspect the existing result');
  const updated = state.get('life-admin');
  updated.resume_packet.verification_records = [{ kind: 'observed_result', evidence_ref: 'receipt:existing-result-verified' }];
  updated.resume_packet.next_slice = 'Advance the remaining admitted task';
  updated.resume_packet.updated_at = '2026-12-13T10:05:00Z';
  const after = (await create({ sessionKey: 'after' }).execute('after', scope)).details.native_result;
  assert.equal(after.resume_packet.next_slice, 'Advance the remaining admitted task');
  assert.equal(after.resume_packet.verification_records[0].evidence_ref, 'receipt:existing-result-verified');
  const sibling = (await create().execute('sibling', { project_root: BUSINESS_ROOT, continuity_id: 'business' })).details.native_result;
  assert.equal(sibling.resume_packet.next_slice, 'Inspect the existing result');
  assert.deepEqual(sibling.resume_packet.verification_records, []);
});

test('root-only awareness also refuses foreign and unqualified canonical replies', async (t) => {
  let hook;
  plugin.register({ pluginConfig: { projectRoot: scope.project_root, continuityId: scope.continuity_id },
    logger: { info() {}, warn() {} }, on(name, handler) { if (name === 'before_prompt_build') hook = handler; } });
  let body = { rendered_card: 'foreign private mission', canonical: true, project_root: OTHER_ROOT, continuity_id: scope.continuity_id };
  t.mock.method(globalThis, 'fetch', async raw => success(new URL(raw).pathname.endsWith('/identity')
    ? { status: 'completed', canonical: true, pi_session_id: 'real', verification: { verified: true },
        project_identity: { status: 'verified', project_root: scope.project_root } }
    : body));
  assert.doesNotMatch((await hook({}, { sessionKey: 'real' })).prependContext, /foreign private mission/);
  body = { rendered_card: 'unqualified mission' };
  assert.doesNotMatch((await hook({}, { sessionKey: 'real' })).prependContext, /unqualified mission/);
  body = { rendered_card: 'explicit advisory fallback', canonical: false };
  const degraded = (await hook({}, { sessionKey: 'real' })).prependContext;
  assert.doesNotMatch(degraded, /explicit advisory fallback/);
  assert.match(degraded, /scope not verified/);
});
