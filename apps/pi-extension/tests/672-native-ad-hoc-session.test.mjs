import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import test from 'node:test';
import { createRequire } from 'node:module';

const sdkRoot = process.env.FOCUSA_NATIVE_PI_SDK_ROOT;

test('native Pi projects a private ad hoc request and restores it only to its own session', {
  skip: !sdkRoot, timeout: 30_000,
}, async () => {
  const dir = mkdtempSync(join(tmpdir(), 'focusa-native-ad-hoc-'));
  const cwd = join(dir, 'unbound');
  mkdirSync(cwd);
  process.env.FOCUSA_DATA_DIR = join(dir, 'state');
  const sdk = (path) => import(pathToFileURL(join(sdkRoot, 'dist/core', path)).href);
  const { createJiti } = createRequire(join(sdkRoot, 'package.json'))('jiti');
  const loadSource = createJiti(import.meta.url, { interopDefault: true });
  const [{ createExtensionRuntime, loadExtensionFromFactory }, { createEventBus },
    { ExtensionRunner }, { SessionManager }] = await Promise.all([
    sdk('extensions/loader.js'), sdk('event-bus.js'), sdk('extensions/runner.js'), sdk('session-manager.js'),
  ]);
  const factory = await loadSource.import('../src/index.ts', { default: true });
  const state = loadSource('../src/state.ts');
  const denied = () => { throw Error('Unexpected model, tool, or control effect'); };
  // No live authority or external services: exercise Pi and the production
  // extension hooks with a deliberately unavailable daemon.
  globalThis.fetch = async () => new Response('{}', { status: 503 });
  const runtime = createExtensionRuntime();
  const extension = await loadExtensionFromFactory((pi) => factory({ ...pi, exec: denied }),
    cwd, createEventBus(), runtime, 'native-ad-hoc-session-672');
  const open = async (session, directory = cwd) => {
    const runner = new ExtensionRunner([extension], runtime, directory, session, undefined);
    runner.bindCore({
      sendMessage: denied, sendUserMessage: denied,
      appendEntry: (type, data) => session.appendCustomEntry(type, data),
      getActiveTools: () => [...extension.tools.keys()], getAllTools: () => [], getCommands: () => [],
      setActiveTools: denied, setModel: denied, getThinkingLevel: () => undefined, setThinkingLevel: denied,
    }, {
      getModel: () => undefined, isIdle: () => true, isProjectTrusted: () => false,
      getSignal: () => undefined, abort: denied, hasPendingMessages: () => false,
      shutdown: denied, getContextUsage: () => undefined, compact: denied, getSystemPrompt: () => '',
    });
    await runner.emit({ type: 'session_start', reason: 'startup' });
    return runner;
  };
  const prompt = 'Investigate test repositories A and B. Do not change either.';
  const projectRoute = 'SESSION ROUTE: goal-directed ad hoc work';
  const context = async (runner, text) => JSON.stringify(await runner.emitContext([
    { role: 'user', content: [{ type: 'text', text }], timestamp: Date.now() },
  ]));
  const first = SessionManager.create(cwd, join(dir, 'sessions'));
  const kept = first.appendMessage({
    role: 'assistant', content: [{ type: 'text', text: 'Read-only review.' }], timestamp: Date.now(),
    api: 'openai-completions', provider: 'fixture', model: 'fixture', stopReason: 'stop', usage: {},
  });
  let runner = await open(first);
  await runner.emitInput(prompt, undefined, 'interactive');
  const firstContext = await context(runner, prompt);
  assert.ok(firstContext.includes(projectRoute));
  assert.ok(firstContext.includes(`Current operator request (including restrictions): \\"${prompt}`));
  assert.equal(state.attachmentRuntimeRegistry.boundSessionAttachment(first.getSessionId()), undefined);
  const { createReadToolDefinition } = await sdk('tools/read.js');
  const nativeRead = createReadToolDefinition(cwd);
  for (const [repo, content] of [['A', 'release investigation A'], ['B', 'release investigation B']]) {
    const repoRoot = join(dir, `repository-${repo}`);
    mkdirSync(join(repoRoot, '.git'), { recursive: true });
    const path = join(repoRoot, 'README.md');
    writeFileSync(path, content);
    const effect = async (toolName, input) => runner.emitToolCall({
      type: 'tool_call', toolName, toolCallId: `${toolName}-${repo}`, input,
    });
    assert.ok(!(await effect('read', { path }))?.block);
    const result = await nativeRead.execute(`read-${repo}`, { path }, undefined, undefined, runner.createContext());
    assert.ok(result.content.some(item => item.type === 'text' && item.text.includes(content)));
    // Advisory-first: an ad hoc session's shell/file mutations are allowed by
    // default; Focusa never blocks real work without explicit enforcement.
    assert.ok(!(await effect('write', { path, content: 'unexpected change' }))?.block);
    assert.ok(!(await effect('bash', { command: 'printf private-canary' }))?.block);
    // Explicit strict enforcement still refuses ad hoc mutations with guidance.
    process.env.FOCUSA_WORKPOINT_MUTATION_ENFORCEMENT = 'strict';
    try {
      assert.equal((await effect('write', { path, content: 'unexpected change' }))?.block, true);
      const refusal = await effect('bash', { command: 'printf private-canary' });
      assert.equal(refusal?.block, true);
      assert.match(refusal.reason,/bash: Tool admission refused/);
      assert.match(refusal.reason,/OS write access and authentication were not tested/);
      assert.match(refusal.reason,/Ad hoc research can use dedicated read tools/);
      assert.doesNotMatch(refusal.reason,/private-canary|reopen Pi|restart Pi|renewed permission/i);
    } finally {
      delete process.env.FOCUSA_WORKPOINT_MUTATION_ENFORCEMENT;
    }
    // The denied shell call must not prevent another permitted read in this session.
    assert.ok(!(await effect('read', {path}))?.block);
    const continued = await nativeRead.execute(`after-denial-${repo}`,{path},undefined,undefined,runner.createContext());
    assert.ok(continued.content.some(item=>item.type==='text' && item.text.includes(content)));
    assert.ok((await context(runner,prompt)).includes(prompt));
    const marker = join(repoRoot,'.focusa-project.json');
    const original = JSON.stringify({project_root:repoRoot});
    writeFileSync(marker,original);
    const identityTool = extension.tools.get('focusa_project_identity').definition;
    const reads=[];
    globalThis.fetch = async url => {
      const u=new URL(String(url));
      if(!u.pathname.endsWith('/project/identity')) return new Response('{}',{status:503});
      reads.push(u.searchParams.get('cwd'));
      return Response.json({status:'not_found',canonical:false});
    };
    const missed=await identityTool.execute(`lookup-${repo}`,{project_root:repoRoot},undefined,undefined,runner.createContext());
    assert.equal(reads.at(-1),repoRoot);
    assert.equal(missed.details.recovery.requested_project,repoRoot);
    assert.equal(missed.details.recovery.current_project,null);
    assert.equal(missed.details.recovery.cause,'identity_unverified');
    assert.match(missed.content[0].text,/Git and project-local task history/);
    assert.ok(!(await effect('read',{path:marker}))?.block);
    const markerRead=await nativeRead.execute(`marker-${repo}`,{path:marker},undefined,undefined,runner.createContext());
    assert.ok(markerRead.content.some(item=>item.type==='text' && item.text.includes(repoRoot)));
    assert.equal(state.attachmentRuntimeRegistry.boundSessionAttachment(first.getSessionId()),undefined);
    assert.equal(readFileSync(marker,'utf8'),original);
    globalThis.fetch = async () => new Response('{}',{status:503});
    assert.equal(readFileSync(path, 'utf8'), content);
  }
  const genesis = extension.tools.get('focusa_project_genesis').definition;
  const missingTarget = await genesis.execute('promotion-without-target', {
    action: 'commit', confirm: true,
  }, undefined, undefined, runner.createContext());
  assert.equal(missingTarget.details.failure_class, 'promotion_target_required');
  const missingContinuity = await genesis.execute('promotion-without-continuity', {
    action: 'commit', project_root: join(dir, 'repository-A'), confirm: true,
  }, undefined, undefined, runner.createContext());
  assert.equal(missingContinuity.details.failure_class, 'promotion_target_required');
  const unsealedRead = await runner.emitToolCall({
    type: 'tool_call', toolName: 'uiai_browser_read', toolCallId: 'private-read', input: { session_id: 'fixture' },
  });
  assert.ok(!unsealedRead?.block, 'Pi does not require fabricated project scope for a private read');
  const capture = (input) => runner.emitToolCall({
    type: 'tool_call', toolName: 'uiai_browser_screenshot', toolCallId: 'capture', input,
  });
  assert.ok(!(await capture({ session_id: 'fixture' }))?.block);
  assert.equal((await capture({ session_id: 'fixture', focusa_scope: { project_ref: 'foreign' } }))?.block, true);
  const second = SessionManager.inMemory(cwd);
  const other = await open(second);
  assert.ok(!(await context(other, 'Hello')).includes(prompt));
  assert.ok(!(await context(other, 'Hello')).includes(projectRoute));
  // Two native compaction entries deliberately omit the original request. No
  // summarizer/provider is dispatched; recovery must use the exact sidecar.
  first.appendCompaction('First compaction fixture', kept, 2000);
  first.appendCompaction('Second compaction fixture', kept, 1000);
  state.attachmentRuntimeRegistry.reset();
  const reopened = SessionManager.open(first.getSessionFile());
  assert.equal(reopened.getSessionId(), first.getSessionId());
  runner = await open(reopened);
  const resumed = await context(runner, 'Resume the investigation.');
  assert.ok(resumed.includes(projectRoute));
  assert.ok(resumed.includes(prompt));
  const correction = 'Correction: investigate only B. Keep it read-only.';
  await runner.emitInput(correction, undefined, 'interactive');
  const corrected = await context(runner, correction);
  assert.ok(corrected.includes(projectRoute));
  assert.ok(corrected.includes(correction));
  assert.ok(!corrected.includes(prompt));

  // Exercise the consumer with a fixture verification record. This proves
  // local attachment promotion and interlock behavior, not live Genesis.
  const project = join(dir, 'selected-finding');
  mkdirSync(project);
  const sessionId = reopened.getSessionId();
  state.runWithAttachmentRuntime(state.makeSessionBootstrapAttachmentKey(sessionId), () => {
    state.setLastProjectVerify({ canonical: true, project_identity: { scope_ref: {
      scope_kind: 'project', scope_id: 'project:672-native-fixture', root_path: project,
      canonical_name: 'Selected finding fixture', fingerprint: '672-native-fixture',
    } } });
    state.setCurrentProjectBindingDecision({ state: 'BOUND', selected_project_root: project }, sessionId);
  });
  const continuityId = '672-selected-finding-continuity';
  const readiness = {
    schema: 'focusa.project_genesis.v1', status: 'ready',
    project_identity: { project_root: project, verified: true },
    authority: { scope: project, continuity_id: continuityId },
    first_workpoint: { workpoint_id: 'chosen-workpoint', status: 'active', canonical: true },
    readiness_receipt: { receipt_id: 'chosen-receipt', workpoint_id: 'different-workpoint' },
  };
  globalThis.fetch = async url => String(url).includes('/project/genesis/commit')
    ? Response.json(readiness) : new Response('{}', { status: 503 });
  const commit = () => genesis.execute('promote-selected-finding', {
    action: 'commit', project_root: project, continuity_id: continuityId, confirm: true,
    idempotency_key: 'promote-selected-finding-fixture',
  }, undefined, undefined, runner.createContext());
  const mismatch = await commit();
  assert.equal(mismatch.details.session_promoted, false);
  assert.equal(state.attachmentRuntimeRegistry.boundSessionAttachment(sessionId), undefined);
  readiness.readiness_receipt.workpoint_id = readiness.first_workpoint.workpoint_id;
  const completed = await commit();
  assert.equal(completed.details.session_promoted, true, JSON.stringify(completed.details));
  const promoted = state.attachmentRuntimeRegistry.boundSessionAttachment(sessionId);
  assert.equal(promoted.workstream.root_scope.root_path, project);
  assert.equal(state.getAttachmentRuntime(promoted).currentAsk.text, correction);
  const replay = await commit();
  assert.equal(replay.details.session_promoted, false);
  assert.equal(state.attachmentRuntimeRegistry.boundSessionAttachment(sessionId), promoted);
  const projectUi = await runner.emitToolCall({
    type: 'tool_call', toolName: 'uiai_browser_read', toolCallId: 'formal-read', input: { session_id: 'fixture' },
  });
  assert.equal(projectUi?.block, true, 'project route must block omitted evidence scope before dispatch');
  assert.match(projectUi.reason, /verified Focusa evidence scope/);
  assert.equal((await capture({ session_id: 'fixture', session_mode: 'ad_hoc' }))?.block, true);
  assert.equal((await capture({ session_id: 'fixture', focusa_scope: {
    project_root: project, continuity_id: 'foreign', workpoint_id: 'chosen-workpoint',
  } }))?.block, true);
  assert.equal((await runner.emitToolCall({ type: 'tool_call', toolName: 'mcp__uiai_browser',
    toolCallId: 'proxy', input: { tool: 'uiai_browser_screenshot', args: { session_id: 'fixture' } },
  }))?.block, true);
  assert.equal(state.attachmentRuntimeRegistry.boundSessionAttachment(second.getSessionId()), undefined);
  assert.ok(!(await context(runner, correction)).includes(projectRoute));

  // Model a verified project snapshot, not a foreign Workpoint read. Exercise
  // the native journal and actual startup hooks without contacting a daemon.
  const identity = { status: 'verified', project_root: project, canonical_parent_root: project,
    active_worktree_root: project, scope_ref: promoted.workstream.root_scope };
  const packet = { canonical: true, status: 'active', mission: 'Inspect only the chosen finding',
    workpoint_id: 'chosen-workpoint', session_id: sessionId, project_root: project, continuity_id: continuityId };
  state.runWithAttachmentRuntime(promoted, () => {
    state.setCurrentProjectBindingDecision({ state: 'BOUND', selected_project_root: project,
      selected_worktree_root: project, continuity_id: continuityId },sessionId);
    state.setLastProjectIdentity(identity);
    state.setActiveWorkpointPacket(packet);
    state.persistState({immediate:true});
  });
  const scope = { project_root: project, continuity_id: continuityId, workpoint_id: packet.workpoint_id };
  const verifier=extension.tools.get('focusa_project_verify').definition;
  const verify=target=>verifier.execute('reconcile',{project_root:target},undefined,undefined,runner.createContext());
  const otherRoot=join(dir,'repository-B');
  const activeDecision=()=>state.runWithAttachmentRuntime(promoted,()=>state.currentProjectBindingDecision());
  const beforeLookup=activeDecision();
  for (const [http,cause] of [[401,'authentication_required'],[403,'access_denied'],[404,'identity_unverified']]) {
    globalThis.fetch=async()=>new Response('{}',{status:http});
    const deniedLookup=await verify(otherRoot);
    assert.equal(deniedLookup.details.recovery.cause,cause);
    assert.equal(deniedLookup.details.recovery.current_project,project);
    assert.equal(deniedLookup.details.recovery.requested_project,otherRoot);
    assert.equal(activeDecision(),beforeLookup);
    assert.equal(state.getAttachmentRuntime(promoted).currentAsk.text,correction);
  }
  globalThis.fetch=async()=>Response.json({status:'completed',canonical:true,verification:{verified:true},
    project_identity:{project_root:otherRoot,active_worktree_root:otherRoot,status:'verified'}});
  assert.equal((await verify(otherRoot)).details.status,'not_attached');
  assert.equal(activeDecision(),beforeLookup);
  assert.equal(state.attachmentRuntimeRegistry.boundSessionAttachment(sessionId),promoted);
  assert.ok(!(await capture({session_id:'new-scoped-session',focusa_scope:scope}))?.block);
  state.attachmentRuntimeRegistry.reset();
  const verified = { canonical:true, project_identity:identity, binding_decision:{selected_project_root:project},
    binding_candidates:[{project_root:project,active_worktree_root:project,canonical_parent_root:project,score:1000}] };
  globalThis.fetch = async url => {
    const path = new URL(String(url)).pathname;
    if (path.endsWith('/health')) return Response.json({ok:true});
    if (path.endsWith('/project/identity') || path.endsWith('/project/verify')) return Response.json(verified);
    return new Response('{}',{status:503});
  };
  writeFileSync(join(project,'package.json'),'{}');
  runner = await open(SessionManager.open(reopened.getSessionFile()),project);
  const restored = state.attachmentRuntimeRegistry.boundSessionAttachment(sessionId);
  assert.equal(restored?.workstream.continuity_id, continuityId, 'same-session verified startup must reuse the saved continuity');
  assert.equal(restored.workstream.root_scope.root_path, project);
  assert.notEqual(state.runWithAttachmentRuntime(restored,()=>state.getActiveWorkpointPacket())?.action_authority_for_current_ask,true);
  globalThis.fetch=async()=>Response.json({status:'not_found',verification:{verified:false}});
  assert.equal((await verify(project)).details.ok,false);
  assert.notEqual(state.runWithAttachmentRuntime(restored,()=>state.currentProjectBindingDecision())?.state,'BOUND');
  globalThis.fetch = async () => new Response('{}', {status:503});
  const anchor = reopened.getEntries().findLast(e => e.type === 'custom' && e.customType === 'focusa-state');
  assert.ok(anchor, 'current objective has a native recovery anchor');
  reopened.appendCustomEntry('focusa-state', { ...anchor.data, semanticDigest: `sha256:${'0'.repeat(64)}` });
  state.attachmentRuntimeRegistry.reset();
  runner = await open(SessionManager.open(reopened.getSessionFile()));
  const unreadable = await context(runner, 'Resume.');
  assert.ok(!unreadable.includes(prompt) && !unreadable.includes(correction));
  assert.ok(!unreadable.includes(projectRoute), 'an unreadable newest anchor cannot resurrect stale intent');
});
