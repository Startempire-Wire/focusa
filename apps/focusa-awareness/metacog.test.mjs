import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import test, { after } from 'node:test';
import plugin from './dist/index.js';

// Typed key shape and path fingerprint match ScopeContext::require_workstream_key.
// Responses are controlled fixtures of the paired native route qualification;
// these tests do not claim a deployed Rust daemon or an active attachment.
const fixtureRoot = mkdtempSync(join(tmpdir(), 'focusa-metacog-'));
after(() => rmSync(fixtureRoot, { recursive: true, force: true }));
const projectRoot = join(fixtureRoot, 'project');
const siblingRoot = join(fixtureRoot, 'sibling');
const selectors = { project_root: projectRoot, continuity_id: 'life' };
function key(root = projectRoot, continuity = 'life') {
  const fingerprint = `sha256:${createHash('sha256').update(root).digest('hex')}`;
  return { root_scope: { scope_kind: 'project', scope_id: `project:${fingerprint}`,
    root_path: root, canonical_name: basename(root), fingerprint }, continuity_id: continuity };
}
function response(scope = key(), summary = 'Inspect the observed outcome before repeating the action') {
  return { scope, scope_integrity: { status: 'qualified', excluded_foreign_entries: 0,
    excluded_unqualified_entries: 0, full_record_scope_mismatches: 0, disk_read_status: "read", malformed_index_rows: 0 },
    total_candidates: 1, next_cursor: null,
    candidates: [{ capture_id: 'capture-existing', scope, kind: 'learning_signal', summary,
      summary_only: true, score: 2, rank: 1, confidence: 0.7, strategy_class: 'verify-first',
      tags: ['outcome'], evidence_refs: [], qualification_warnings: [],
      storage_path: join(fixtureRoot, 'private-storage-path'), internal_payload: 'private-internal-payload' }] };
}
function tool(config = {}, ctx = {}) {
  let factory;
  plugin.register({ pluginConfig: { focusaUrl: 'https://focusa.invalid', ...config },
    logger: { info() {}, warn() {} }, on() {},
    registerTool(candidate, options) { if (options?.name === 'focusa_metacog_retrieve') factory = candidate; } });
  assert.equal(factory?.contextVersion, 2, 'native retrieval must use the host invocation contract');
  assert.equal(typeof factory.create, 'function', 'native retrieval must be callable, not catalog-only');
  return factory.create({ assertInvocationCurrent() {}, ...ctx });
}
const success = body => ({ ok: true, status: 200, json: async () => structuredClone(body) });

test('native metacognition retrieval sends exact scope and only returns historical advisory summaries', async (t) => {
  const body = response();
  t.mock.method(globalThis, 'fetch', async (url, options) => {
    assert.equal(url, 'https://focusa.invalid/v1/metacognition/retrieve');
    assert.equal(options.method, 'POST');
    assert.equal(options.redirect, 'error');
    assert.equal(options.headers['x-scope-project-root'], projectRoot);
    assert.equal(options.headers['x-scope-continuity-id'], 'life');
    assert.equal(options.headers['x-scope-session-id'], 'host-session');
    assert.deepEqual(JSON.parse(options.body), { current_ask: 'what changed', scope_tags: ['outcome'], k: 5, summary_only: true });
    return success(body);
  });
  const result = (await tool({}, { sessionKey: 'host-session' }).execute('read', { ...selectors, current_ask: ' what changed ', scope_tags: ['outcome'] })).details;
  assert.equal(result.status, 'completed');
  assert.equal(result.advisory_only, true);
  assert.equal(result.execution_admission, false);
  assert.equal(result.degraded, false);
  assert.deepEqual(result.scope, key());
  assert.equal(result.candidates[0].summary, body.candidates[0].summary);
  assert.deepEqual(result.candidates[0].evidence_refs, []);
  assert.doesNotMatch(JSON.stringify(result), /private-storage-path|private-internal-payload/);
});

test('two continuities within one project and a sibling project remain separate', async (t) => {
  const requests = [];
  t.mock.method(globalThis, 'fetch', async (_url, options) => {
    const root = options.headers['x-scope-project-root'];
    const continuity = options.headers['x-scope-continuity-id'];
    requests.push([root, continuity]);
    return success(response(key(root, continuity), `lesson for ${continuity}`));
  });
  const read = tool({ projectRoot, continuityId: 'configured' });
  for (const [root, continuity] of [[projectRoot, 'life'], [projectRoot, 'business'], [siblingRoot, 'sibling']]) {
    const result = (await read.execute('scope', { project_root: root, continuity_id: continuity, current_ask: 'outcome' })).details;
    assert.equal(result.candidates[0].summary, `lesson for ${continuity}`);
    assert.equal(result.scope.root_scope.root_path, root);
  }
  assert.equal(requests.length, 3);
});

test('legacy, foreign, mixed, and full-value replies expose no candidate content', async (t) => {
  let body;
  t.mock.method(globalThis, 'fetch', async () => success(body));
  const read = tool();
  const corrupt = [
    b => { delete b.scope; },
    b => { delete b.candidates[0].scope; },
    b => { b.scope = key(siblingRoot); },
    b => { b.scope = key(projectRoot, 'foreign'); },
    b => { b.candidates[0].scope = key(projectRoot, 'foreign'); },
    b => { b.candidates[0].scope = structuredClone(key()); b.candidates[0].scope.root_scope.fingerprint = 'foreign-fingerprint'; },
    b => { b.candidates.push(response(key(siblingRoot)).candidates[0]); },
    b => { b.candidates[0].summary_only = false; },
  ];
  for (const change of corrupt) {
    body = response(); change(body);
    for (const item of body.candidates) item.summary = 'foreign private lesson';
    const result = await read.execute('bad', { ...selectors, current_ask: 'outcome' });
    assert.equal(result.details.status, 'unverified');
    assert.doesNotMatch(JSON.stringify(result), /foreign private lesson/);
  }
});

test('scope-integrity rejection remains visible even when no eligible lesson remains', async (t) => {
  const body = response();
  body.candidates = []; body.total_candidates = 0;
  body.scope_integrity = { status: 'partial', excluded_foreign_entries: 2,
    excluded_unqualified_entries: 1, full_record_scope_mismatches: 0, disk_read_status: "read", malformed_index_rows: 0 };
  t.mock.method(globalThis, 'fetch', async () => success(body));
  const result = (await tool().execute('partial', { ...selectors, current_ask: 'outcome' })).details;
  assert.equal(result.status, 'completed');
  assert.equal(result.degraded, true);
  assert.deepEqual(result.scope_integrity, body.scope_integrity);
  assert.deepEqual(result.candidates, []);
});

test('native HTTP and semantic error envelopes never look like healthy empty retrieval', async (t) => {
  let status = 403;
  let body = {};
  t.mock.method(globalThis, 'fetch', async () => ({ ok: status === 200, status, json: async () => structuredClone(body) }));
  const read = tool();
  for (status of [401, 403]) assert.equal((await read.execute('denied', { ...selectors, current_ask: 'outcome' })).details.status, 'denied');
  status = 503;
  assert.equal((await read.execute('down', { ...selectors, current_ask: 'outcome' })).details.status, 'unavailable');
  status = 200;
  for (body of [{ error: 'read_failed', candidates: [] }, { ...response(), ok: false }, { ...response(), degraded: true }]) {
    assert.equal((await read.execute('error', { ...selectors, current_ask: 'outcome' })).details.status, 'unavailable');
  }
});

test('missing scope, remote binding, excessive inputs, and synthetic session arguments do not fetch', async (t) => {
  const fetch = t.mock.method(globalThis, 'fetch', async () => assert.fail('invalid input must not fetch'));
  const bare = tool();
  for (const args of [{ current_ask: 'outcome' }, { project_root: projectRoot, current_ask: 'outcome' }]) {
    assert.equal((await bare.execute('missing', args)).details.status, 'scope_required');
  }
  const remote = tool({ projectRoot, continuityId: 'life', remoteBindingId: 'enrolled' });
  assert.equal((await remote.execute('remote', { current_ask: 'outcome' })).details.status, 'unsupported_binding');
  for (const args of [null, {}, { ...selectors, current_ask: 'outcome', session_id: 'invented' },
    { ...selectors, current_ask: 'outcome', k: 9 }, { ...selectors, current_ask: 'outcome', k: 1.5 },
    { ...selectors, current_ask: 'x'.repeat(2001) }, { ...selectors, current_ask: 'outcome', scope_tags: ['x'.repeat(81)] }]) {
    assert.equal((await bare.execute('invalid', args)).details.status, 'invalid_input');
  }
  assert.equal(fetch.mock.callCount(), 0);
});

test('eligible later outcomes are reread after session reset without promoting them to knowledge or effects', async (t) => {
  let body = response();
  const sessions = [];
  t.mock.method(globalThis, 'fetch', async (_url, options) => { sessions.push(options.headers['x-scope-session-id']); return success(body); });
  const args = { ...selectors, current_ask: 'what happened to the action' };
  const initial = (await tool({}, { sessionKey: 'first' }).execute('first', args)).details;
  body = response(key(), 'The observed receipt confirms the action already happened; inspect remaining work');
  body.candidates[0].evidence_refs = ['receipt:observed-effect'];
  const next = (await tool({}, { sessionKey: 'after-reset' }).execute('next', args)).details;
  assert.notEqual(next.candidates[0].summary, initial.candidates[0].summary);
  assert.deepEqual(next.candidates[0].evidence_refs, ['receipt:observed-effect']);
  assert.equal(next.advisory_only, true);
  assert.equal(next.execution_admission, false);
  assert.deepEqual(sessions, ['first', 'after-reset']);
});

test('cancellation and host revocation withhold retained learning content', async (t) => {
  const controller = new AbortController();
  const fetch = t.mock.method(globalThis, 'fetch', async () => { controller.abort(); return success(response()); });
  const read = tool();
  const args = { ...selectors, current_ask: 'outcome' };
  assert.equal((await read.execute('cancelled', args, AbortSignal.abort())).details.status, 'cancelled');
  assert.equal(fetch.mock.callCount(), 0);
  assert.equal((await read.execute('during', args, controller.signal)).details.status, 'cancelled');
  fetch.mock.mockImplementation(async () => success(response()));
  let checks = 0;
  const revoked = tool({}, { assertInvocationCurrent() { if (++checks > 1) throw Error('private revocation'); } });
  const result = await revoked.execute('revoked', args);
  assert.equal(result.details.status, 'unavailable');
  assert.doesNotMatch(JSON.stringify(result), /Inspect the observed outcome|private revocation/);
});

test('candidate counts, projection size, and scalar metadata cannot smuggle internal payload', async (t) => {
  let body = response();
  t.mock.method(globalThis, 'fetch', async () => success(body));
  const read = tool();
  const args = { ...selectors, current_ask: 'outcome', k: 1 };
  body.candidates.push(response().candidates[0]);
  assert.equal((await read.execute('too-many', args)).details.status, 'unverified');
  body = response(); body.candidates[0].summary = 'x'.repeat(66000);
  assert.equal((await read.execute('too-large', args)).details.status, 'unavailable');
  body = response(); body.candidates[0].score = { private: 'hidden-value' };
  body.scope.root_scope.internal = 'hidden-scope-value';
  const result = (await read.execute('scalars', args)).details;
  assert.equal(result.candidates[0].score, null);
  assert.doesNotMatch(JSON.stringify(result), /hidden-value|hidden-scope-value/);
});
