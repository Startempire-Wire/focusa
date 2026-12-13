import assert from 'node:assert/strict';
import { AsyncLocalStorage } from 'node:async_hooks';
import { loadRegisteredTool } from './helpers/registered-tool-harness.mjs';
import { loadPureSourceModule, loadSourceSection } from './helpers/source-section-harness.mjs';

// Execute production scope projection, current-context accessor, both registered
// callbacks and process adapter. Only the actual child process is a test boundary.
const scope = loadPureSourceModule('scoped-state.ts');
const { verifiedResumeCheckout, workpointMatchesCheckout } = loadPureSourceModule('workpoint-request-binding.ts');
const invocations = new AsyncLocalStorage();
const currentAttachmentKey = loadSourceSection(
  'state.ts', 'export function currentAttachmentKey()',
  '/**\n * Promote one verified Pi session',
  { attachmentRuntimeContext: invocations,
    attachmentRuntimeRegistry: { boundSessionAttachment: () => undefined } }, 'currentAttachmentKey'
);
const httpRequests = [];
let foreignProjection;
const focusaFetchDetailed = loadSourceSection(
  'tools.ts', '  async function focusaFetchDetailed(', '  function formatWorkLoopBudgetRemaining(',
  {
    currentAttachmentKey,
    verifiedResumeCheckout,
    currentProjectBindingDecision: () => ({ state: 'BOUND' }),
    timeoutBudgetForRoute: () => 1000,
    focusaApiV1Base: () => 'http://source-fixture.invalid/v1',
    getAttachmentRuntime: () => ({ cfg: {} }),
    // Deliberately hostile stale projections: these are read data, not binding.
    getActiveWorkpointPacket: () => foreignProjection,
    resolveCanonicalMarkerProjectRoot: () => '',
    normalizeProjectRoot: value => String(value || '').trim(),
    getLastProjectIdentity: () => foreignProjection,
    getLastProjectVerify: () => foreignProjection,
    getContinuityId: () => currentAttachmentKey()?.workstream.continuity_id,
    getSessionFrameKey: () => currentAttachmentKey()?.session_id,
    isProjectRootAuthoritySafe: () => true,
    buildProjectWorkstreamKey: scope.buildProjectWorkstreamKey,
    fetch: async (url, options) => {
      httpRequests.push({ url, options });
      return { ok: true, status: 200, json: async () => ({status: 'ok'}) };
    },
  }, 'focusaFetchDetailed'
);
const spawned = [];
let childFailure = false;
let deferChild = false;
const callbacks = [];
const { dispatchBackgroundJob, BackgroundJobToolError } = loadSourceSection(
  'background-job-tools.ts', 'export const BACKGROUND_JOB_DISPATCH_SCHEMA',
  // Include the shared API-error helpers now used by dispatch receipt parsing.
  'export async function readBackgroundJobs',
  { execFile(file, args, options, callback) {
    spawned.push({ file, args, options });
    const finish = () => childFailure
      ? callback(Object.assign(new Error('CLI rejected request'), { code: 1 }), '',
          'NORTH_STAR_ADMISSION_BLOCKED: source_recovery_test')
      : callback(null, JSON.stringify({
          schema: 'focusa.background_job_dispatch.v1', status: 'dispatched',
          job_id: `fixture-${spawned.length}`, name: args[args.indexOf('--name') + 1],
          log_path: '/tmp/source-only-dispatch-fixture.log',
        }), '');
    if (deferChild) callbacks.push(finish);
    else finish();
  } }, '{ dispatchBackgroundJob, BackgroundJobToolError }'
);
let ledger = { status: 'ok', jobs: [] };
let ledgerReads = 0;
const dependencies = {
  currentAttachmentKey,
  attachmentKeysEqual: loadPureSourceModule('background-progress.ts').attachmentKeysEqual,
  backgroundCommandArgv: loadSourceSection('background-job-tools.ts', 'export function backgroundCommandArgv(', 'export function parseBackgroundJobDispatchReceipt(', {}, 'backgroundCommandArgv'),
  readBackgroundJobs: async (_base, id) => {
    ledgerReads++;
    if (!ledger) throw Error('ledger unavailable');
    return id ? {status:'ok', job:ledger.jobs.find(job=>job.job_id===id)} : ledger;
  },
  getAttachmentRuntime: () => ({ sessionCwd: '/root' }),
  projectAttachmentEnvironment: scope.projectAttachmentEnvironment,
  dispatchBackgroundJob, BackgroundJobToolError,
  northStarRecoveryTools: () => ['focusa_workpoint_resume'],
  toolResult: (ok, status, message, data) => ({ ok, status, message, data, details: { data } }),
};
const sections = [['function backgroundJobErrorDetails(', 'function safeErrorText(']];
const single = loadRegisteredTool('focusa_bg_run', dependencies, sections);
const many = loadRegisteredTool('focusa_bg_run_many', dependencies, sections);
const status = loadRegisteredTool('focusa_bg_status', dependencies, sections);
const registered = ['a', 'b'].map((id) => scope.registerVerifiedScopeRef({
  scope_kind: 'project', scope_id: `project:test-${id}`, root_path: `/work/project-${id}`,
  canonical_name: `Source fixture ${id}`, fingerprint: `fixture-${id}`,
}));
const keyFor = (i, continuity = `continuity-${i}`) => ({
  workstream: scope.buildProjectWorkstreamKey(registered[i].root_path, continuity),
  instance_id: `fixture-instance-${i}`, session_id: `fixture-session-${i}`,
  attachment_id: `fixture-attachment-${i}`,
});
const keyA = keyFor(0), keyB = keyFor(1);
const runSingle = (key, name = 'source fixture', extra = {}) => invocations.run(
  key, () => single.execute('fixture-call', { name, command: 'printf source-only', cwd: '/tmp/workload', ...extra })
);
const runMany = (key) => invocations.run(key, () => many.execute('fixture-many', {
  jobs: [{ name: 'first', command: 'printf one' }, { name: 'second', command: 'printf two' }],
}));
const saved = process.env.FOCUSA_ATTACHMENT_KEY_V1;
try {
  delete process.env.FOCUSA_ATTACHMENT_KEY_V1;
  let result = await runSingle(keyA);
  assert.equal(result.ok, true);
  // Baseline RED must fail here: an actual registered callback + dispatcher
  // produced no per-child invocation identity, not a missing test dependency.
  assert.deepEqual(JSON.parse(spawned.at(-1).options.env?.FOCUSA_ATTACHMENT_KEY_V1 || 'null'), keyA,
    'registered dispatch must forward its invocation attachment without startup publication');
  assert.equal(spawned.at(-1).options.cwd, '/tmp/workload');
  assert.equal(spawned.at(-1).options.timeout, 10_000);
  assert.equal(spawned.at(-1).options.maxBuffer, 256 * 1024);
  assert.equal(process.env.FOCUSA_ATTACHMENT_KEY_V1, undefined);

  const base = { PATH: '/fixture/bin', UNRELATED: 'environment-canary', FOCUSA_ATTACHMENT_KEY_V1: 'stale' };
  const before = structuredClone(base);
  const projected = scope.projectAttachmentEnvironment(keyA, base);
  assert.deepEqual(base, before, 'projection must not mutate parent environment');
  assert.notEqual(projected, base);
  assert.equal(projected.UNRELATED, 'environment-canary');
  assert.deepEqual(JSON.parse(projected.FOCUSA_ATTACHMENT_KEY_V1), keyA);

  for (const ambient of ['malformed-json', JSON.stringify(keyB)]) {
    process.env.FOCUSA_ATTACHMENT_KEY_V1 = ambient;
    const start = spawned.length;
    await Promise.all([runSingle(keyA, 'concurrent a'), runSingle(keyB, 'concurrent b')]);
    const pair = spawned.slice(start);
    assert.deepEqual(pair.map((x) => JSON.parse(x.options.env.FOCUSA_ATTACHMENT_KEY_V1)), [keyA, keyB]);
    assert.ok(pair[0].options.env !== pair[1].options.env, 'concurrent child snapshots must be independent');
    assert.equal(process.env.FOCUSA_ATTACHMENT_KEY_V1, ambient);
  }
  foreignProjection = { project_root: keyB.workstream.root_scope.root_path,
    continuity_id: keyB.workstream.continuity_id, canonical: true, action_authority_for_current_ask: true };
  process.env.FOCUSA_ATTACHMENT_KEY_V1 = JSON.stringify(keyB);
  const parentBeforeParity = process.env.FOCUSA_ATTACHMENT_KEY_V1;
  await invocations.run(keyA, () => focusaFetchDetailed('/health', {method: 'GET'}));
  const httpScope = httpRequests.at(-1).options.headers;
  const startMany = spawned.length;
  result = await runMany(keyA);
  assert.equal(result.ok, true);
  assert.equal(spawned.length - startMany, 2);
  for (const row of spawned.slice(startMany)) {
    const child = JSON.parse(row.options.env.FOCUSA_ATTACHMENT_KEY_V1);
    assert.deepEqual(child, keyA);
    assert.equal(child.workstream.root_scope.root_path, httpScope['x-scope-project-root']);
    assert.equal(child.workstream.continuity_id, httpScope['x-scope-continuity-id']);
    assert.equal(child.session_id, httpScope['x-scope-session-id']);
    assert.equal(child.attachment_id, httpScope['x-scope-attachment-id']);
  }
  await runSingle(keyA, 'same canonical resolver');
  assert.deepEqual(JSON.parse(spawned.at(-1).options.env.FOCUSA_ATTACHMENT_KEY_V1), keyA);
  assert.equal(process.env.FOCUSA_ATTACHMENT_KEY_V1, parentBeforeParity);

  const invalid = [undefined, null, {},
    { ...keyA, workstream: { ...keyA.workstream, continuity_id: '' } },
    { ...keyA, workstream: { ...keyA.workstream, continuity_id: 'extension-bootstrap' } },
    { ...keyA, session_id: ' ' }, { ...keyA, instance_id: '' }, { ...keyA, attachment_id: '' },
    ...['scope_id', 'fingerprint', 'root_path', 'scope_kind'].map((field) => ({
      ...keyA, workstream: { ...keyA.workstream, root_scope: {
        ...keyA.workstream.root_scope, [field]: field === 'scope_kind' ? 'host' : 'foreign',
      } },
    })),
  ];
  process.env.FOCUSA_ATTACHMENT_KEY_V1 = JSON.stringify(keyB);
  for (const key of invalid) {
    const count = spawned.length;
    result = await runSingle(key, 'invalid context', { env: projected, attachment: keyB });
    assert.equal(result.ok, false, 'model fields and ambient identity must not rescue invalid context');
    assert.equal(result.data.failure_class, 'attachment_scope_missing');
    assert.equal(spawned.length, count);
    result = await runMany(key);
    assert.equal(result.ok, false);
    assert.equal(result.data.failures.length, 2);
    assert.ok(result.data.failures.every((f) => f.failure_class === 'attachment_scope_missing'));
    assert.equal(spawned.length, count, 'invalid multi-dispatch must spawn nothing');
  }
  scope.clearVerifiedScopeRefsForTest();
  const count = spawned.length;
  result = await runSingle(keyA);
  assert.equal(result.data.failure_class, 'attachment_scope_missing', 'stale registry binding cannot launch');
  assert.equal(spawned.length, count);
  registered.forEach(scope.registerVerifiedScopeRef);

  deferChild = true;
  const mutable = keyFor(0, 'snapshot-continuity');
  const pending = runSingle(mutable, 'snapshot');
  const sent = JSON.parse(spawned.at(-1).options.env.FOCUSA_ATTACHMENT_KEY_V1);
  mutable.session_id = 'later-session';
  assert.notEqual(sent.session_id, mutable.session_id);
  callbacks.shift()();
  await pending;
  deferChild = false;

  childFailure = true;
  const prior = { ...keyA, instance_id:'prior-process' };
  const record = (attachment, job_id) => ({ attachment, job_id, status:'completed', exit_code:0,
    command:'/bin/sh -lc printf source-only', name:'preserved rejection', cwd:'/tmp/workload', output_tail:'PRIVATE-TAIL' });
  ledger = { status:'ok', jobs:[record(prior,'historical'), record(keyB,'foreign')], reconciliation_events:['foreign-event'] };
  const beforeRefusal = spawned.length;
  result = await runSingle(keyA, 'preserved rejection');
  assert.equal(spawned.length, beforeRefusal+1, 'recovery must not retry a refused dispatch');
  assert.deepEqual(result.data.receipt_reconciliation.candidates.map(row=>row.job_id),['historical']);
  assert.equal(result.data.receipt_reconciliation.candidates[0].origin,'prior_instance');
  assert.equal(result.data.operation_admission,'refused');
  assert.equal(result.data.job_completed,false);
  assert.doesNotMatch(JSON.stringify(result),/PRIVATE-TAIL|foreign|printf source-only/);
  assert.equal(result.ok, false);
  assert.equal(result.data.failure_class, 'north_star_admission_blocked');
  assert.equal(result.status, 'dispatch_refused');
  assert.match(result.message, /NORTH_STAR_ADMISSION_BLOCKED/);
  assert.doesNotMatch(result.message, /source_recovery_test/);
  assert.ok(!JSON.stringify(result).includes('environment-canary'));
  assert.ok(!JSON.stringify(result).includes('fixture-instance-'));
  assert.ok(!JSON.stringify(result).includes('FOCUSA_ATTACHMENT_KEY_V1'));
  const lookup = job_id => invocations.run(keyA, () => status.execute('lookup',{job_id}));
  assert.equal((await lookup('foreign')).ok,false);
  const previous = await lookup('historical');
  assert.equal(previous.data.origin,'prior_instance'); assert.equal(previous.data.job_completed,true);
  assert.doesNotMatch(JSON.stringify(previous),/PRIVATE-TAIL|prior-process/);
  assert.doesNotMatch(JSON.stringify(await lookup()),/foreign|historical|PRIVATE-TAIL/);
  const beforeBatch = ledgerReads;
  const batch = await runMany(keyA);
  assert.equal(ledgerReads,beforeBatch+1,'one ledger read per failed batch');
  assert.ok(batch.data.failures.every(f=>f.operation_admission==='refused' && f.retry_safe===false));
  assert.doesNotMatch(JSON.stringify(batch),/source_recovery_test|PRIVATE-TAIL/);
  ledger = null;
  const uncertain = await runSingle(keyA);
  assert.equal(uncertain.data.receipt_reconciliation.state,'ledger_unavailable');
  assert.equal(uncertain.data.retry_safe,false);
  await assert.rejects(dispatchBackgroundJob({ name: 'missing', command: 'printf none', cwd: '/tmp', env: null }),
    (error) => error instanceof BackgroundJobToolError && error.failureClass === 'attachment_scope_missing');
  // #693: use the real transfer registration and dispatch consumer. A saved
  // record, healthy bootstrap and advisory card are insufficient on their own.
  const projectRoot = keyA.workstream.root_scope.root_path;
  const cid = keyA.workstream.continuity_id;
  const actor = { sessionFrameKey:keyA.session_id, sessionCwd:projectRoot, continuityId:cid,
    currentAsk:{text:'Continue the existing check'}, projectBindingDecisions:{} };
  const gate = {status:'completed',authority:'daemon_owned',canonical:true,project_root:projectRoot,
    projection:{schema:'focusa.north_star_projection.v1',status:'missing',continuity_id:cid,project_root:projectRoot},
    trajectory_integrity_guard:{status:'READY'},workpoint_linkage:{status:'linked',frontier_status:'ready',
      project_root:projectRoot,continuity_id:cid,workpoint_id:'pending-check'}};
  const transfer = loadRegisteredTool('focusa_session_transfer', {
    ...scope, currentAttachmentKey, verifiedResumeCheckout, workpointMatchesCheckout,
    getAttachmentRuntime:()=>actor, getSessionFrameKey:()=>actor.sessionFrameKey,
    resolveFocusaToolProjectRoot: async r=>r, buildFocusaSessionIdentity:async()=>({}), compactApiEcho:v=>v,
    canonicalDaemonNorthStarReadiness:loadSourceSection('north-star.ts','export function canonicalDaemonNorthStarReadiness(',
      'export type NorthStarSurfaceState',{normalizeProjectRoot:String},'canonicalDaemonNorthStarReadiness'),
    focusaFetchDetailed:async path=>{
      if(path.startsWith('/project/north-star-gate?')) return {ok:true,body:gate};
      if(path==='/workpoint/resume') return {ok:true,body:{canonical:true,status:'completed',resume_packet:{
        workpoint:{canonical:true,workpoint_id:'pending-check',project_root:projectRoot,continuity_id:cid}}}};
      assert.match(path,/^\/(project\/(session-transfer|card)|trajectory\/view)/);
      return {ok:true,body:{bootstrap_ready:true}};
    },
  },sections);
  const resume=()=>invocations.run(keyA,()=>transfer.execute('retry',{action:'continue',project_root:projectRoot,continuity_id:cid}));
  const initialCount=spawned.length;
  const detached=await resume();
  assert.equal(detached.details.continuation.record_recovered,true);
  assert.equal(detached.details.continuation.attached,false);
  assert.equal(detached.details.ok,false);
  actor.projectBindingDecisions[actor.sessionFrameKey]={state:'BOUND',selected_project_root:projectRoot,
    selected_worktree_root:projectRoot,continuity_id:cid};
  const incomplete=await resume();
  assert.equal(incomplete.details.continuation.attached,true);
  assert.equal(incomplete.details.frontier,'trajectory_projection_missing');
  assert.equal(incomplete.details.ok,false);
  assert.match(incomplete.content[0].text,/continue independent authorized work/);
  assert.doesNotMatch(incomplete.content[0].text,/permission|authorize again|bypass/);
  gate.projection.status='complete';
  const verified=await resume();
  assert.equal(verified.details.frontier,'verified'); assert.equal(verified.details.ok,true);
  assert.equal(verified.details.operation_admission,'not_checked');
  assert.equal(verified.details.job_completed,null);
  assert.equal(spawned.length,initialCount,'resuming cannot implicitly replay a pending job');
  ledger={status:'ok',jobs:[]}; childFailure=false;
  const admitted=await runSingle(keyA,'pending check');
  assert.equal(admitted.data.operation_admission,'admitted');assert.equal(admitted.data.job_completed,false);
  const id=admitted.data.receipt.job_id;
  ledger.jobs=[record(keyA,id)];
  assert.equal((await lookup(id)).data.job_completed,true);
  assert.equal(spawned.length,initialCount+1);
  console.log('Registered transfer, scoped dispatch, denial, and completion fixtures passed; no installed proof claimed.');
} finally {
  if (saved === undefined) delete process.env.FOCUSA_ATTACHMENT_KEY_V1;
  else process.env.FOCUSA_ATTACHMENT_KEY_V1 = saved;
}
