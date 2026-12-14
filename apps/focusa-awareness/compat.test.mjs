import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import test from 'node:test';
import plugin from './dist/index.js';

// Contract fixtures are extracted from the reviewed release sources, not
// invented registration receipts. These tests do not replace live host proof.
const versions = ['2026.10.7', '2026.11.3'];
test('package selects the built entry point rather than a cached source fallback', () => {
  const pkg = JSON.parse(readFileSync(new URL('./package.json', import.meta.url)));
  assert.equal(pkg.main, 'dist/index.js');
  assert.deepEqual(pkg.openclaw.extensions, ['./dist/index.js']);
});
const root = tmpdir();
const stream = 'test-awareness-compat';
const session = 'fixture-session';
const oldText = 'Next: stop all other work and reuse old history';
const identity = (key = session) => ({
  status: 'completed', canonical: true, pi_session_id: key,
  verification: { verified: true }, project_identity: { status: 'verified', project_root: root },
});
const card = (key = session) => ({
  status: 'completed', canonical: true, workpoint_canonical: true, workpoint_id: 'existing-workpoint',
  project_root: root, continuity_id: stream, session_id: key, rendered_card: 'fixture awareness card',
});
const reply = body => ({ ok: true, json: async () => body });
function setup(config = {}, checkHook = () => {}) {
  const hooks = [];
  plugin.register({
    pluginConfig: { focusaUrl: 'https://focusa.invalid', projectRoot: root, continuityId: stream, ...config },
    logger: { info() {}, warn() {} },
    on(name, handler) { checkHook(name); hooks.push({ name, handler }); },
  });
  assert.equal(hooks.length, 1);
  assert.equal(hooks[0].name, 'before_prompt_build');
  return async (key = session) => (await hooks[0].handler({}, { sessionKey: key })).prependContext;
}

for (const version of versions) {
  test(`one supported registration and one verified injection: ${version}`, async (t) => {
    const contract = JSON.parse(readFileSync(new URL(`./hooks-${version}.json`, import.meta.url)));
    const run = setup({}, name => assert.ok(contract.names.includes(name)));
    let sharedSignal;
    const mock = t.mock.method(globalThis, 'fetch', async (raw, opts) => {
      const url = new URL(raw);
      assert.equal(url.searchParams.get('project_root'), root);
      assert.equal(url.searchParams.get('continuity_id'), stream);
      assert.equal(opts.redirect, 'error');
      assert.equal(opts.method ?? 'GET', 'GET');
      for (const name of ['agent_id', 'operator_id', 'workspace_id']) assert.equal(url.searchParams.has(name), false);
      if (url.pathname === '/v1/project/identity') {
        assert.equal(url.searchParams.get('pi_session_id'), session);
        sharedSignal = opts.signal;
        return reply(identity());
      }
      assert.equal(url.pathname, '/v1/awareness/card');
      assert.equal(url.searchParams.get('session_id'), session);
      assert.equal(opts.signal, sharedSignal);
      return reply(card());
    });
    const result = await run();
    assert.match(result, /^Focusa awareness is advisory project context/);
    assert.match(result, /continue independent authorized work/);
    assert.ok(result.endsWith(card().rendered_card));
    assert.deepEqual(mock.mock.calls.map(({ arguments: [url] }) => new URL(url).pathname), ['/v1/project/identity', '/v1/awareness/card']);
  });
}

test('remote lookups preserve the exact binding, worktree and native session on both requests', async (t) => {
  const run = setup({ workingSubpathId: 'linked', remoteBindingId: 'enrolled' });
  const binding = { binding_id: 'enrolled', status: 'verified', continuity_id: stream, canonical_remote_root: root, working_subpath: 'linked' };
  let cardSubpath = 'linked';
  const mock = t.mock.method(globalThis, 'fetch', async (raw, opts) => {
    const url = new URL(raw);
    assert.equal(opts.headers['x-scope-remote-binding-id'], 'enrolled');
    assert.equal(opts.headers['x-scope-working-subpath-id'], 'linked');
    const key = url.searchParams.get(url.pathname.endsWith('/identity') ? 'pi_session_id' : 'session_id');
    assert.ok(['new-session-a', 'new-session-b'].includes(key));
    if (url.pathname.endsWith('/identity')) return reply({ ...identity(key), controller_binding: binding });
    assert.equal(url.searchParams.get('working_subpath_id'), 'linked');
    return reply({ ...card(key), working_subpath_id: cardSubpath, remote_binding_id: 'enrolled' });
  });
  for (const key of ['new-session-a', 'new-session-b']) assert.ok((await run(key)).endsWith(card().rendered_card));
  assert.deepEqual(mock.mock.calls.map(({ arguments: [raw] }) => {
    const url = new URL(raw);
    return url.searchParams.get('pi_session_id') || url.searchParams.get('session_id');
  }), ['new-session-a', 'new-session-a', 'new-session-b', 'new-session-b']);
  cardSubpath = 'another-worktree';
  assert.match(await run('new-session-a'), /scope not verified/);
  binding.working_subpath = 'foreign';
  assert.match(await run('new-session-b'), /scope not verified/);
  assert.equal(mock.mock.callCount(), 7);
});

test('a mismatched live identity prevents reading even a canonical old card', async (t) => {
  const run = setup();
  const mock = t.mock.method(globalThis, 'fetch', async raw => new URL(raw).pathname.endsWith('/identity')
    ? reply({ ...identity(), project_identity: { status: 'mismatch', project_root: root + '-foreign' } })
    : reply({ ...card(), rendered_card: oldText }));
  const result = await run();
  assert.match(result, /scope not verified/);
  assert.match(result, /continue independent authorized work/);
  assert.ok(!result.includes(oldText) && !result.includes(root + '-foreign'));
  assert.equal(mock.mock.callCount(), 1);
});

test('legacy and noncanonical Workpoint responses or foreign session echoes do not enter the prompt', async (t) => {
  const run = setup();
  let id = identity();
  let snapshot;
  t.mock.method(globalThis, 'fetch', async raw => reply(new URL(raw).pathname.endsWith('/identity') ? id : snapshot));
  for (snapshot of [
    { rendered_card: oldText },
    { ...card(), canonical: false, rendered_card: oldText },
    { ...card(), workpoint_canonical: false, rendered_card: oldText },
    { ...card(), workpoint_id: '', rendered_card: oldText },
    { ...card('foreign-session'), rendered_card: oldText },
    { ...card(), continuity_id: 'foreign-stream', rendered_card: oldText },
    { ...card(), project_root: root + '-foreign', rendered_card: oldText },
    { ...card(), working_subpath_id: 'unexpected', rendered_card: oldText },
    { ...card(), remote_binding_id: 'borrowed-binding', rendered_card: oldText },
  ]) {
    const result = await run();
    assert.match(result, /scope not verified/);
    assert.ok(!result.includes(oldText));
  }
  snapshot = card();
  for (id of [{ ...identity(), verification: undefined }, identity('foreign-session'), { ...identity(), controller_binding: {} }]) {
    assert.match(await run(), /scope not verified/);
  }
});

test('both reads share the deadline and transport errors stay private', async (t) => {
  const run = setup({ timeoutMs: 100 });
  let shared;
  const mock = t.mock.method(globalThis, 'fetch', async (raw, opts) => {
    if (new URL(raw).pathname.endsWith('/identity')) {
      shared = opts.signal;
      return reply(identity());
    }
    assert.equal(opts.signal, shared);
    return new Promise((_resolve, reject) => {
      opts.signal.addEventListener('abort', () => reject(new Error('private transport diagnostic')), { once: true });
    });
  });
  const result = await run();
  assert.match(result, /degraded/);
  assert.doesNotMatch(result, /private transport diagnostic/);
  assert.equal(mock.mock.callCount(), 2);
  assert.ok(shared.aborted);
});

test('disabled plugin does not register hooks or tools', () => {
  let calls = 0;
  plugin.register({ pluginConfig: { enabled: false }, logger: { info() {}, warn() {} }, on() { calls++; }, registerTool() { calls++; } });
  assert.equal(calls, 0);
});

test('discovery can read the bounded catalog without project or session data', async (t) => {
  const tools = [];
  plugin.register({ pluginConfig: { focusaUrl: 'https://focusa.invalid' }, logger: { info() {}, warn() {} }, on() {}, registerTool(tool) { tools.push(tool.contextVersion === 2 ? tool.create({ assertInvocationCurrent() {} }) : tool); } });
  const manifest = JSON.parse(readFileSync(new URL('./openclaw.plugin.json', import.meta.url)));
  assert.deepEqual(tools.map(tool => tool.name), manifest.contracts.tools);
  const [tool] = tools;
  const mock = t.mock.method(globalThis, 'fetch', async (raw, opts) => {
    const url = new URL(raw);
    assert.equal(url.pathname, '/v1/agent/tools');
    assert.deepEqual(Object.fromEntries(url.searchParams), { limit: '8', query: 'workpoint' });
    assert.equal(opts.redirect, 'error');
    return { ok: true, json: async () => ({ total: 10, tools: Array.from({ length: 10 }, () => ({ capability_id: 'sample', summary: 'read-only', internal: 'not returned' })) }) };
  });
  assert.equal((await tool.execute('invalid', { query: 'x'.repeat(121) })).details.status, 'invalid_input');
  assert.equal(mock.mock.callCount(), 0);
  const result = (await tool.execute('search', { query: ' workpoint ' })).details;
  assert.equal(result.catalog_only, true);
  assert.equal(result.capabilities.length, 8);
  assert.deepEqual(result.capabilities[0], { id: 'sample', description: 'read-only' });
  mock.mock.mockImplementation(async () => ({ ok: true, json: async () => ({ degraded: true, tools: [] }) }));
  assert.equal((await tool.execute('degraded', {})).details.status, 'unavailable');
  mock.mock.mockImplementation(async () => { throw new Error('private error'); });
  assert.equal((await tool.execute('failure', {})).details.status, 'unavailable');
  const cancellation = AbortSignal.abort();
  const cancelled = (await tool.execute('cancelled', {}, cancellation)).details;
  assert.equal(cancelled.status, 'cancelled');
  assert.doesNotMatch(JSON.stringify(cancelled), /private error/);
});

test('recovery guidance qualifies the server envelope before returning advisory data', async (t) => {
  let tool;
  plugin.register({ pluginConfig: { focusaUrl: 'https://focusa.invalid' }, logger: { info() {}, warn() {} }, on() {}, registerTool(candidate) { if (candidate.name === 'focusa_reflex_primitives') tool = candidate; } });
  const body = { status: 'completed', read_only: true, advisory_only: true, items: [{ primitive_id: 'recover', family: 'recovery', failure_envelope: { private: true } }] };
  t.mock.method(globalThis, 'fetch', async raw => {
    const url = new URL(raw);
    assert.equal(url.pathname, '/v1/reflex/primitives');
    assert.deepEqual(Object.fromEntries(url.searchParams), { limit: '8', query: 'recovery' });
    return { ok: true, json: async () => body };
  });
  const result = (await tool.execute('read', { query: 'recovery' })).details;
  assert.equal(result.advisory_only, true);
  assert.deepEqual(result.items, [{ id: 'recover', family: 'recovery', trigger: '', recommended_tool: '' }]);
  body.status = 'blocked';
  assert.equal((await tool.execute('read', { query: 'recovery' })).details.status, 'unavailable');
});

test('unbound source configuration preserves fail-closed behavior', async () => {
  let handler;
  plugin.register({ pluginConfig: {}, logger: { info() {}, warn() {} }, on(name, fn) { if (name === 'before_prompt_build') handler = fn; } });
  const result = await handler({}, { sessionKey: 'fixture-session' });
  assert.match(result.prependContext, /no scoped Focusa project context/i);
  assert.match(result.prependContext, /continue independent authorized work/);
});

test('configured project lookup never substitutes a synthetic native session', async (t) => {
  let handler;
  plugin.register({
    pluginConfig: { projectRoot: tmpdir(), continuityId: 'test-awareness-compat' },
    logger: { info() {}, warn() {} }, on(name, fn) { if (name === 'before_prompt_build') handler = fn; },
  });
  const fetch = t.mock.method(globalThis, 'fetch', async () => assert.fail('missing session must not fetch'));
  const result = await handler({}, {});
  assert.match(result.prependContext, /no scoped Focusa project context/i);
  assert.equal(fetch.mock.callCount(), 0);
});

test('endpoint failure retains degraded fallback', async () => {
  let handler;
  plugin.register({
    pluginConfig: { projectRoot: tmpdir(), continuityId: 'test-awareness-compat' },
    logger: { info() {}, warn() {} }, on(name, fn) { if (name === 'before_prompt_build') handler = fn; },
  });
  const oldFetch = globalThis.fetch;
  globalThis.fetch = async () => { throw new Error('fixture endpoint unavailable'); };
  try {
    const result = await handler({}, { sessionKey: 'fixture-session' });
    assert.match(result.prependContext, /status: degraded/);
    assert.match(result.prependContext, /scoped read did not complete/);
    assert.doesNotMatch(result.prependContext, /fixture endpoint unavailable/);
  } finally { globalThis.fetch = oldFetch; }
});
