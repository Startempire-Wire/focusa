import assert from 'node:assert/strict';
import test from 'node:test';
import { LifecycleGenerationGuard } from '../src/lifecycle-guard.ts';
import { loadSourceSection } from './helpers/source-section-harness.mjs';

function deferred() {
  let resolve;
  const promise = new Promise(r => { resolve = r; });
  return { promise, resolve };
}

function healthFixture() {
  const guard = new LifecycleGenerationGuard();
  const entered = deferred(), reply = deferred();
  const runtime = {};
  const effects = { entryReads: 0, pressureRefreshes: 0 };
  const ctx = { cwd: '/tmp/startup-generation-fixture', ui: {}, sessionManager: {
    getSessionId: () => 'fixture-native-session', getBranch: () => [],
    getEntries: () => { effects.entryReads++; return []; },
  } };
  const run = loadSourceSection('session.ts',
    '    const lifecycleGeneration = healthLifecycle.begin();',
    '    let persistedBindingRoot = "";', {
      healthLifecycle: guard, getAttachmentRuntime: () => runtime,
      pi: { getFlag: () => false }, ctx, event: { reason: 'resume' },
      clearPublishedAttachmentEnvironment() {}, adoptPiProjectRoot: root => root,
      resetPiSessionScopedState() {}, rehydrateScopedStateChanges() {}, syncRuntimeFieldsToScopeStore() {},
      checkFocusa: async () => { entered.resolve(); await reply.promise; },
      refreshNativeSessionPressure: () => { effects.pressureRefreshes++; },
    }, 'undefined', true);
  return { guard, entered, reply, effects, run };
}

function bindingFixture() {
  const guard = new LifecycleGenerationGuard(), generation = guard.begin();
  const entered = deferred(), reply = deferred();
  const effects = { rootResolutions: 0 };
  const root = '/tmp/startup-generation-fixture';
  const run = loadSourceSection('session.ts',
    '    const bindingResolutionStartedAt = Date.now();',
    '    const previousBindingDecision = currentProjectBindingDecision(eventSessionId);', {
      healthLifecycleIsCurrent: () => guard.isCurrent(generation),
      getAttachmentRuntime: () => ({ projectBindingTelemetry: { startup_count: 0 } }),
      ctx: { cwd: root }, persistedBindingRoot: '',
      resolvePiProjectRootCandidate: () => ({ projectRoot: root, candidates: [], confidenceScore: 1, markers: [] }),
      focusaFetch: async () => { entered.resolve(); await reply.promise; return { binding_decision: { selected_project_root: root } }; },
      normalizeProjectRoot: root => String(root || ''),
      isProjectRootAuthoritySafe: candidate => candidate === root,
      setLastProjectRootResolution: () => { effects.rootResolutions++; },
    }, 'undefined', true);
  return { guard, entered, reply, effects, run };
}

for (const boundary of ['shutdown', 'replacement', 'current']) {
  for (const [name, fixture] of [['health', healthFixture], ['project binding', bindingFixture]]) {
    test(`actual awaited startup ${name} section fences ${boundary} before context effects`, async () => {
      const f = fixture();
      await f.entered.promise;
      if (boundary === 'shutdown') f.guard.end();
      if (boundary === 'replacement') f.guard.begin();
      f.reply.resolve();
      await f.run;
      const expected = boundary === 'current' ? 1 : 0;
      for (const [effect, count] of Object.entries(f.effects)) assert.equal(count, expected, effect);
    });
  }
}

// Exercise only cache selection: this does not claim native attachment proof.
test('persisted startup hint is qualified by native session, root and continuity, not insertion order', () => {
  const own = { selected_project_root: 'fixture-project', continuity_id: 'current-assignment' };
  const foreign = { ...own, continuity_id: 'other-assignment' };
  const pick = (sessionId, pairs, override = {}) => {
    const entries = [{ type: 'custom', customType: 'focusa-state', data: {
      sessionId, continuityId: own.continuity_id, projectRoot: own.selected_project_root,
      projectBindingDecisions: Object.fromEntries(pairs), ...override,
    } }];
    let selected = null;
    loadSourceSection('session.ts', '    let persistedBindingRoot = "";',
      '    const bindingResolutionStartedAt = Date.now();', {
        entries, eventSessionId: 'current', loadPersistedRecoveryState: data => data,
        persistedProjectRootFromState: data => data.projectRoot, normalizeProjectRoot: root => root,
        setCurrentProjectBindingDecision: value => { selected = value; },
      }, 'undefined');
    return selected;
  };
  const pairs = [['current', own], ['other', foreign]];
  assert.equal(pick('current', pairs), own);
  assert.equal(pick('current', [...pairs].reverse()), own);
  assert.equal(pick('other', pairs), null);
  assert.equal(pick('current', [['other', own]]), null);
  assert.equal(pick('current', pairs, { continuityId: 'stale' }), null);
  assert.equal(pick('current', pairs, { projectRoot: 'another-project' }), null);
});

test('#672 unassigned startup stops before project registry or commissioning', () => {
  const effects = [];
  const result = loadSourceSection('session.ts',
    '    if (sessionProjectClassification === "new_session_new_project")',
    '    const classifiedRoot =', {
      sessionProjectClassification: 'new_session_new_project', pi: {},
      ctx: { ui: { setStatus: () => effects.push('status') } },
      queueUnboundProjectNag: () => effects.push('advisory'),
    }, '"continued"');
  assert.equal(result, undefined);
  assert.deepEqual(effects, ['advisory', 'status']);
});
