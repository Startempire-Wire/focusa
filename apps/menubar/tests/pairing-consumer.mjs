// Run with node --test. Only the OS bridge, browser APIs and rune storage are fakes.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { test } from 'node:test';
import vm from 'node:vm';
const ts = createRequire(import.meta.url)('typescript');
const daemonUrl = 'https://alpha.example.test';
const other = 'https://beta.example.test';
const meta = { daemonUrl, deviceId: 'mac-A', deviceName: 'Mac', host: 'host', tokenExpiresAt: '2099-01-01T00:00:00Z' };
const key = 'focusa_paired_device_meta';
const sample = 'synthetic-fixture-only';
const response = (body, status = 200) => new Response(JSON.stringify(body), { status });
function deferred() {
  let resolve;
  const promise = new Promise(r => { resolve = r; });
  return { promise, resolve };
}
function setup() {
  const entries = new Map([['focusa_api_url', daemonUrl]]);
  const calls = [], reads = [], diagnostics = [];
  const io = { invoke: async () => sample, fetch: async () => response({ ok: true }) };
  const storage = { getItem: k => entries.get(k) ?? null, setItem: (k, v) => entries.set(k, v), removeItem: k => entries.delete(k) };
  const timers = new Set();
  const modules = {
    svelte: { onMount: fn => { io.mount = fn; } },
    '@tauri-apps/api/core': { invoke: async (cmd, args) => { calls.push(cmd); return io.invoke(cmd, args); } },
    '$lib/stores/diagnostics.svelte': { diagnosticsStore: { record: d => { diagnostics.push(d); return d; }, render: () => '' } },
    '@tauri-apps/plugin-notification': {},
  };
  const ctx = vm.createContext({ $state: value => value, $derived: value => value, localStorage: storage, URL, URLSearchParams, AbortSignal, crypto,
    setInterval: fn => { timers.add(fn); return fn; }, clearInterval: fn => timers.delete(fn),
    fetch: async (url, opts) => { reads.push({ url, opts }); return io.fetch(url, opts); } });
  function load(name) {
    if (modules[name]) return modules[name];
    const file = { wizard: 'components/FirstRunWizard.svelte', '$lib/firstRunEntitlement': 'firstRunEntitlement.ts', '$lib/activationPresenter': 'activationPresenter.ts', '$lib/api': 'api.ts', '$lib/stores/pairing.svelte': 'stores/pairing.svelte.ts', './generated/spec138-operations': 'generated/spec138-operations.ts' }[name];
    assert.ok(file, `Unexpected dependency: ${name}`);
    let source = readFileSync(new URL(`../src/lib/${file}`, import.meta.url), 'utf8');
    if (name === 'wizard') {
      // Exercise the component's actual handlers, without rendering or native IPC.
      source = source.split('<script lang="ts">')[1].split('</script>')[0] + `
        export function prepare(url, bridge) {
          discoveredUrl = url;
          invoke = bridge;
          entitlementState = { ...initialFirstRunState(), stage: 'pairing', authority: {
            state:'active', product:'focusa', sequence:1, signature_verified:true,
            channel_granted:true, terms_accepted:true, privacy_accepted:true } };
        }
        export function snapshot() { return { step, roomId, stage: entitlementState.stage, epoch: offerEpoch, nonce: macNonce }; }
        export { startIdleQr, cancelOffer, pollRoomsList, pollRoomStatus, completePairing };
      `;
    }
    const code = ts.transpileModule(source, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS } }).outputText;
    const exports = modules[name] = {};
    vm.runInContext(`(function(exports, require){${code}\n})`, ctx, { filename: file })(exports, load);
    return exports;
  }
  const api = load('$lib/api');
  const pairing = load('$lib/stores/pairing.svelte');
  return { entries, calls, reads, io, storage, diagnostics, api, ...pairing, store: pairing.pairingStore, timers,
    wizard: () => { const w = load('wizard'); w.prepare(daemonUrl, modules['@tauri-apps/api/core'].invoke); return w; } };
}

const room = { room_id: 'own-room', device_id: meta.deviceId, offer_matched: true, status: 'consumed' };
const tick = () => new Promise(resolve => setImmediate(resolve));
async function offered(rooms = [room]) {
  const a = setup(), w = a.wizard();
  let callback;
  a.io.invoke = async cmd => {
    if (cmd === 'focusa_start_bridge_callback') return 'http://fixture.invalid/callback';
    if (cmd === 'focusa_take_bridge_completion') return callback;
    assert.fail('unexpected credential operation');
  };
  a.io.fetch = async url => response(url.pathname === '/v1/connect/rooms' ? { rooms } : { status:'consumed' });
  await w.startIdleQr();
  await tick();
  const { epoch, nonce } = w.snapshot();
  for (const {opts} of a.reads) {
    assert.equal(opts.headers['x-focusa-mac-nonce'], nonce);
    assert.equal(opts.redirect, 'error');
  }
  const payload = { protocol:'focusa-connect-v1', role:'mac_completion_payload', mac_nonce:nonce,
    connect_id:room.room_id, device_id:room.device_id, server_url:daemonUrl, token:sample, token_expires_at:meta.tokenExpiresAt };
  callback = JSON.stringify(payload);
  return {a,w,epoch,payload};
}

test('wizard rejects ambiguous or unbound rooms and mismatched completions', async () => {
  for (const rooms of [[], [room, {...room, room_id:'other'}], [{...room, offer_matched:false}], [{...room, device_id:''}]]) {
    const {a,w,epoch,payload} = await offered(rooms);
    assert.equal(w.snapshot().roomId, '');
    await w.completePairing(payload, epoch);
    assert.ok(!a.calls.includes('focusa_save_pairing_token'));
    w.cancelOffer();
  }
  const {a,w,epoch,payload} = await offered();
  assert.equal(w.snapshot().roomId, room.room_id);
  for (const patch of [{connect_id:'other'}, {device_id:'other'}, {server_url:other}, {mac_nonce:'other'}, {token_expires_at:'invalid'}]) {
    await w.completePairing({...payload,...patch}, epoch);
  }
  w.cancelOffer();
  await w.completePairing(payload, epoch);
  assert.ok(!a.calls.includes('focusa_save_pairing_token'));
  assert.equal(a.getCurrentAuthToken(), null);
});

test('wizard callback for an already consumed room commits once before protected reads', async () => {
  const {a,w,epoch,payload} = await offered();
  const save = deferred(), bridge = a.io.invoke;
  a.io.invoke = (cmd,args) => cmd === 'focusa_save_pairing_token' ? save.promise : bridge(cmd,args);
  const pending = Promise.all([...a.timers].map(fn => fn()));
  await tick();
  await w.completePairing(payload, epoch);
  const read = a.api.fetchJson('/v1/project/current');
  assert.equal(a.calls.filter(cmd => cmd === 'focusa_save_pairing_token').length, 1);
  assert.equal(w.snapshot().stage, 'pairing');
  assert.equal(a.getCurrentAuthToken(), null);
  assert.ok(!a.reads.some(r => String(r.url).includes('/project/current')));
  save.resolve();
  await Promise.all([pending,read]);
  assert.equal(a.reads.at(-1).opts.headers.Authorization, `Bearer ${sample}`);
  assert.equal(w.snapshot().stage, 'project');
  assert.equal(w.snapshot().nonce, '');
  assert.equal(a.timers.size, 0);
  assert.ok(!JSON.stringify([...a.entries]).includes(sample));
});

test('wizard status delivery cannot publish after cancellation, a server change or failed storage', async () => {
  for (const mode of ['cancel','switch','locked','ok']) {
    const {a,w,payload} = await offered([{...room, status:'completed'}]);
    const save = deferred();
    a.io.fetch = async () => response({...payload,status:'completed'});
    a.io.invoke = async () => { if (mode === 'locked') throw new Error('locked'); await save.promise; };
    const pending = w.pollRoomStatus();
    await tick();
    assert.ok(a.calls.includes('focusa_save_pairing_token'));
    if (mode === 'cancel') w.cancelOffer();
    if (mode === 'switch') a.api.setApiUrl(other);
    save.resolve();
    await pending;
    assert.equal(w.snapshot().stage, mode === 'ok' ? 'project' : 'pairing');
    assert.equal(a.getCurrentAuthToken(), mode === 'ok' ? sample : null);
    assert.equal(a.entries.has(key), mode === 'ok');
  }
});

test('protected reads wait for Keychain commit and share one restore on restart', async () => {
  const a = setup();
  const save = deferred();
  a.io.invoke = (cmd, args) => {
    assert.equal(cmd, 'focusa_save_pairing_token');
    assert.equal(args.deviceId, meta.deviceId);
    assert.equal(args.daemonUrl, daemonUrl);
    return save.promise;
  };
  const committed = a.store.complete(meta, sample);
  const read = a.api.fetchJson('/v1/workpoint/current');
  assert.equal(a.getCurrentAuthToken(), null);
  assert.equal(a.reads.length, 0);
  assert.ok(!a.entries.has(key));
  save.resolve();
  await Promise.all([committed, read]);
  assert.equal(a.reads[0].opts.headers.Authorization, `Bearer ${sample}`);
  assert.ok(!JSON.stringify([...a.entries]).includes(sample));
  const b = setup();
  b.entries.set(key, a.entries.get(key));
  const restore = deferred();
  b.io.invoke = (cmd, args) => {
    assert.equal(cmd, 'focusa_load_pairing_token');
    assert.equal(args.daemonUrl, daemonUrl);
    assert.equal(args.deviceId, meta.deviceId);
    return restore.promise;
  };
  const both = Promise.all([b.api.fetchJson('/v1/project/current'), b.store.list('host')]);
  assert.equal(b.reads.length, 0);
  assert.equal(b.calls.length, 1);
  restore.resolve(sample);
  await both;
  assert.equal(b.reads.length, 2);
  for (const {opts} of b.reads) {
    assert.equal(opts.headers.Authorization, `Bearer ${sample}`);
    assert.equal(opts.redirect, 'error');
  }
});

test('failed Keychain or metadata writes and cancelled offers cannot publish', async () => {
  for (const failure of ['keychain', 'metadata', 'cancel', 'switch']) {
    const a = setup();
    let valid = true;
    a.io.invoke = async () => { if (failure === 'keychain') throw new Error('locked'); };
    if (failure === 'metadata') a.storage.setItem = () => { throw new Error('full'); };
    const pending = a.store.complete(meta, sample, () => valid);
    if (failure === 'cancel') valid = false;
    if (failure === 'switch') a.api.setApiUrl(other);
    await assert.rejects(pending);
    assert.equal(a.getCurrentAuthToken(), null);
    assert.ok(!a.entries.has(key));
    assert.notEqual(a.store.state.kind, 'completed');
  }
});

test('same-device replacement cannot change the committed credential on cancellation, storage failure or interrupted save', async () => {
  for (const mode of ['cancel', 'metadata', 'success']) {
    const slots = new Map();
    const a = setup(), saved = deferred(), release = deferred();
    const bridge = async (cmd, {daemonUrl: base, deviceId, credentialId, token}) => {
      assert.match(credentialId, /^[0-9a-f]{32}$/);
      const slot = JSON.stringify([base, deviceId, credentialId]);
      if (cmd === 'focusa_load_pairing_token') return slots.get(slot);
      if (cmd === 'focusa_clear_pairing_token') return slots.delete(slot);
      assert.equal(cmd, 'focusa_save_pairing_token');
      slots.set(slot, token);
      if (token !== sample) { saved.resolve(); await release.promise; }
    };
    async function restart() {
      const b = setup();
      b.entries.set(key, a.entries.get(key));
      b.io.invoke = bridge;
      await b.api.fetchJson('/v1/project/current');
      return b.reads[0].opts.headers.Authorization;
    }
    a.io.invoke = bridge;
    await a.store.complete(meta, sample);
    let valid = true;
    const pending = a.store.complete(meta, 'replacement-fixture', () => valid);
    await saved.promise;
    assert.equal(slots.size, 2);
    assert.equal(await restart(), `Bearer ${sample}`);
    if (mode === 'cancel') valid = false;
    if (mode === 'metadata') a.storage.setItem = () => { throw new Error('full'); };
    release.resolve();
    if (mode === 'success') await pending;
    else await assert.rejects(pending);
    assert.equal(slots.size, 1);
    assert.equal(await restart(), `Bearer ${mode === 'success' ? 'replacement-fixture' : sample}`);
  }
});

test('legacy records and a changed durable pointer cannot publish a credential', async () => {
  const a = setup();
  const record = { daemon_url: daemonUrl, device_id: meta.deviceId, token_expires_at: meta.tokenExpiresAt };
  a.entries.set(key, JSON.stringify(record));
  await assert.rejects(a.api.fetchJson('/v1/project/current'), /Pair this Mac/);
  assert.equal(a.calls.length, 0);
  const restore = deferred();
  a.io.invoke = () => restore.promise;
  a.entries.set(key, JSON.stringify({...record, credential_id:'a'.repeat(32)}));
  const pending = a.api.fetchJson('/v1/project/current');
  a.entries.set(key, JSON.stringify({...record, credential_id:'b'.repeat(32)}));
  restore.resolve(sample);
  await assert.rejects(pending);
  assert.equal(a.calls.length, 1);
  assert.equal(a.reads.length, 0);
  assert.equal(a.getCurrentAuthToken(), null);
});

test('locked or expired credentials stop a protected read before fetch', async () => {
  for (const expiry of [meta.tokenExpiresAt, 'invalid', '2001-01-01T00:00:00Z', '']) {
    const a = setup();
    a.entries.set(key, JSON.stringify({ daemon_url: daemonUrl, device_id: meta.deviceId, credential_id: 'a'.repeat(32), token_expires_at: expiry }));
    a.io.invoke = async () => { throw new Error('locked'); };
    await assert.rejects(a.api.fetchJson('/v1/project/current'));
    assert.equal(a.reads.length, 0);
    assert.equal(a.calls.length, expiry === meta.tokenExpiresAt ? 1 : 0);
  }
});

test('saved addresses and stale metadata cannot start dashboard reads; recovery stays reachable', async () => {
  for (const value of [null, '{', JSON.stringify({ daemon_url: other, device_id: 'mac-B', token_expires_at: meta.tokenExpiresAt })]) {
    const a = setup();
    a.api.saveConnection(daemonUrl);
    if (value) a.entries.set(key, value);
    for (const path of ['/v1/project/current', '/v1/workpoint/current', '/v1/state/dump']) {
      await assert.rejects(a.api.fetchJson(path), /Pair this Mac/);
    }
    assert.equal(a.calls.length, 0);
    assert.equal(a.reads.length, 0);
    await a.api.fetchJson('/v1/license/status');
    assert.equal(a.reads.length, 1);
    assert.equal(a.reads[0].opts.headers.Authorization, undefined);
  }
});

test('switching servers while Keychain restores cancels the first protected request', async () => {
  const a = setup(), restore = deferred();
  a.entries.set(key, JSON.stringify({ daemon_url: daemonUrl, device_id: meta.deviceId, credential_id: 'a'.repeat(32), token_expires_at: meta.tokenExpiresAt }));
  a.io.invoke = () => restore.promise;
  const pending = a.api.fetchJson('/v1/project/current');
  a.api.setApiUrl(other);
  restore.resolve(sample);
  await assert.rejects(pending);
  assert.equal(a.reads.length, 0);
  assert.equal(a.getCurrentAuthToken(), null);
});

test('diagnostics exclude query strings and raw response content', async () => {
  const a = setup();
  await a.store.complete(meta, sample);
  for (const reply of [new Response(sample), response({error:sample}, 500)]) {
    a.io.fetch = async () => reply;
    await assert.rejects(a.api.fetchJson(`/v1/project/current?probe=${sample}`));
  }
  assert.ok(a.diagnostics.length);
  assert.ok(!JSON.stringify(a.diagnostics).includes(sample));
  assert.ok(a.diagnostics.every(d => !d.error?.message?.includes(sample)));
});

test('a late revocation from the old daemon cannot clear the new pairing', async () => {
  const a = setup();
  await a.store.complete(meta, sample);
  const sent = deferred(), reply = deferred();
  a.io.fetch = () => { sent.resolve(); return reply.promise; };
  const old = a.api.fetchJson('/v1/project/current');
  await sent.promise;
  a.api.setApiUrl(other);
  assert.equal(a.getCurrentAuthToken(), null);
  await a.store.complete({ ...meta, daemonUrl: other }, 'second-fixture');
  reply.resolve(response({failure_class: 'pairing_revoked'}, 401));
  await assert.rejects(old, /Connection changed/);
  assert.equal(a.getCurrentAuthToken(), 'second-fixture');
  assert.equal(a.getCurrentAuthToken(daemonUrl), null);
  assert.ok(!a.calls.includes('focusa_clear_pairing_token'));
});

test('identically named devices remain separate and matching revocation clears both views', async () => {
  const a = setup();
  await a.store.complete(meta, sample);
  a.io.fetch = async () => response({ devices: ['A', 'B'].map(device_id => ({ device_id, name: 'Mac', platform: 'macos', host: 'host' })) });
  await a.store.list('host');
  assert.equal(a.store.paired.length, 2);
  a.io.fetch = async () => response({failure_class: 'pairing_revoked'}, 401);
  await assert.rejects(a.api.fetchJson('/v1/project/current'));
  assert.equal(a.store.paired.length, 0);
  assert.equal(a.getCurrentAuthToken(), null);
  assert.ok(!a.entries.has(key));
});
