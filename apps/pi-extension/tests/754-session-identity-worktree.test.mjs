import assert from 'node:assert/strict';
import test from 'node:test';
import { loadPureSourceModule, loadSourceSection } from './helpers/source-section-harness.mjs';

const { verifiedResumeCheckout } = loadPureSourceModule('workpoint-request-binding.ts');
const parent = '/home/fixture/project';
const linked = '/home/fixture/project-pr';
const session = 'native-session';
const continuity = 'existing-continuity';
const normalizeProjectRoot = value => {
  let root = String(value || '').trim();
  while (root.length > 1 && root.endsWith('/')) root = root.slice(0, -1);
  return root;
};

function fixture({ primary = false, remote = false, marker = parent, wrongReply = false, switchDuringRead = false } = {}) {
  const worktree = primary ? parent : linked;
  const subpath = primary ? 'primary' : 'working-subpath:fixture';
  const decision = { state: 'BOUND', selected_project_root: parent, canonical_parent_root: parent,
    selected_worktree_root: worktree, continuity_id: continuity, working_subpath_id: subpath };
  const runtime = { sessionCwd: parent, sessionFrameKey: session, continuityId: continuity,
    projectBindingDecisions: { [session]: decision }, sessionStartTime: 0, piSessionProjectRegistry: {} };
  const cached = { status: 'verified', project_root: parent, fingerprint: 'parent-fingerprint',
    ...(remote ? { remote_context: { remote_host: 'fixture-remote' } } : {}) };
  const process = { cwd: () => '/root', pid: 1, env: {} };
  const reads = [], accepted = [];
  const build = loadSourceSection('state.ts', 'export async function buildFocusaSessionIdentity(',
    'export async function refreshTrajectoryClarityLifecycle(', {
      process, normalizeProjectRoot, getAttachmentRuntime: () => runtime,
      isProjectRootAuthoritySafe: value => value === parent, verifiedResumeCheckout,
      getLastProjectIdentity: () => cached, resolveCanonicalMarkerProjectRoot: () => marker,
      resolveProjectIdentityLookupCwd: () => assert.fail('verified binding must supply working context'),
      focusaFetch: async path => {
        const query = new URL(path, 'http://fixture.invalid').searchParams;
        reads.push(Object.fromEntries(query));
        // Reproduce the daemon resolve_start precedence: explicit project_root
        // wins over cwd; a selected Git worktree resolves to its common parent.
        // The remote path is not changed by this local-routing correction.
        const actual = wrongReply ? parent : remote ? worktree : query.get('project_root') || query.get('cwd');
        if (switchDuringRead) runtime.projectBindingDecisions[session] = { ...decision, state: 'VERIFY' };
        return { project_identity: { status: 'verified', project_root: parent, canonical_parent_root: parent,
          active_worktree_root: actual, working_context: { active_worktree_root: actual,
            working_subpath: { working_subpath_id: actual === parent ? 'primary' : subpath } } } };
      },
      setLastProjectIdentity: identity => accepted.push(identity),
      ensureContinuityId: () => continuity,
      getLastProjectRootResolution: () => ({ projectRoot: parent, requiresOperatorConfirmation: false }),
      resolvePiProjectRootCandidate: () => assert.fail('existing resolution must be retained'),
      getSessionCwd: () => parent, projectRootAuthorityFailure: () => 'unsafe_root',
    }, 'buildFocusaSessionIdentity');
  return { build, reads, accepted, runtime, process, worktree, subpath };
}

test('native identity refresh keeps a bound linked checkout distinct from canonical parent and launch cwd', async () => {
  const f = fixture();
  const result = await f.build(parent, 'session_switch', { continuityId: continuity, sessionId: session });
  assert.equal(f.reads.length, 1);
  assert.equal(f.reads[0].cwd, linked);
  assert.equal(f.reads[0].project_root, linked);
  assert.equal(f.reads[0].persisted_project_root, parent);
  assert.equal(f.reads[0].persisted_project_fingerprint, 'parent-fingerprint');
  assert.equal(f.reads[0].pi_session_id, session);
  assert.equal(result.canonical_scope, true);
  assert.equal(result.project_root, parent);
  assert.equal(result.active_worktree_root, linked);
  assert.equal(result.working_subpath_id, f.subpath);
  assert.equal(result.continuity_id, continuity);
  assert.equal(result.pi_session_id, session);
  assert.equal(f.process.cwd(), '/root');
  assert.equal(f.accepted.length, 1);
  assert.equal(f.process.env.FOCUSA_WORKING_SUBPATH_ID, f.subpath);
});

test('primary and enrolled-remote lookup conventions remain unchanged', async () => {
  for (const opts of [{ primary: true }, { remote: true }]) {
    const f = fixture(opts);
    const result = await f.build(parent, 'session_start');
    assert.equal(f.reads[0].project_root, parent);
    assert.equal(f.reads[0].cwd, f.worktree);
    assert.equal(f.reads[0].remote_host, opts.remote ? 'fixture-remote' : undefined);
    assert.equal(result.project_root, parent);
    assert.equal(result.working_subpath_id, f.subpath);
  }
});

test('wrong checkout readback and changed binding cannot publish identity or execution environment', async () => {
  for (const opts of [{ wrongReply: true }, { switchDuringRead: true }]) {
    const f = fixture(opts);
    const result = await f.build(parent, 'compaction');
    assert.equal(result.canonical_scope, false);
    assert.equal(result.scope_failure, opts.wrongReply ? 'working_subpath_not_verified' : 'working_subpath_changed');
    assert.equal(f.accepted.length, 0);
    assert.deepEqual(f.process.env, {});
  }
});

test('contradictory marker does not select another project or replace the existing binding', async () => {
  const f = fixture({ marker: '/home/fixture/foreign-project' });
  const result = await f.build(parent, 'manual');
  assert.equal(result.canonical_scope, false);
  assert.equal(result.scope_failure, 'working_subpath_not_verified');
  assert.equal(f.reads.length, 0);
  assert.equal(f.accepted.length, 0);
  assert.equal(f.runtime.projectBindingDecisions[session].selected_worktree_root, linked);
  assert.deepEqual(f.process.env, {});
});
