import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { stripTypeScriptTypes } from 'node:module';

function section(file, from, to) {
  const source = readFileSync(new URL(`../src/${file}.ts`, import.meta.url),'utf8');
  const i = source.indexOf(from), j = source.indexOf(to,i);
  assert.ok(i>=0 && j>i);
  return stripTypeScriptTypes(source.slice(i,j)).replace(/^export /gm,'');
}
const shrink = new Function('trimPersistText', section('state','function boundedObject(', 'function compactTrajectoryClarity(') +
  ';return p=>boundedObject(p,64*1024,compactWorkpointPacket(p))')(String);
test('scope mismatch is not a foreign writer or permission verdict',()=>{
  const explain = new Function('safeErrorText',section('tools','  function formatWorkLoopScope(', '  function trajectoryTimeoutFallbackResult(')+';return explainWorkLoopResult')(String);
  const message = body => explain({ok:false,status:409,body:{failure_class:'scope_mismatch',...body}},'');
  assert.match(message({canonical_continuity_id:'one',requested_continuity_id:'two'}),/continuity_id active=\{one\} requested=\{two\}/);
  assert.doesNotMatch(message({}),/unknown|stop or rebind/);
  assert.match(message({code:'FOREIGN_EXECUTION_LOOP'}),/Preserve its writer and budget/);
});
test('a missing frame does not prescribe another Workpoint checkpoint',()=>{
  const recover = new Function(section('tools','function pushDeltaFailureRecovery(', 'function formatNonCriticalWriteFailure(')+';return pushDeltaFailureRecovery')();
  for (const reason of ['frame_unavailable','no_active_frame']) {
    const result=recover(reason);
    assert.equal(result.retry_posture,'do_not_retry_unchanged');
    assert.ok(!result.next_tools.includes('focusa_workpoint_checkpoint'));
    assert.match(result.recovery_hint,/Continue independent authorized work/);
  }
});
test('evidence timeout is not proof of missing work or a reason to create a new checkpoint',()=>{
  const recovery = new Function(section('tools','function scopeRecoveryContext(', 'function allowsWorkpointBootstrapFromClarity(')+';return scopeRecoveryContext')();
  for (const failure_class of ['hot_path_timeout','cold_path_timeout']) {
    const result=recovery({failure_class,status:'degraded',canonical:false},'/fixture','original','evidence_capture');
    assert.equal(result.details.retry_posture,'reconcile_before_retry');
    assert.equal(result.details.continuity_id,'original');
    assert.doesNotMatch(result.text,/no canonical Focusa packet/);
    assert.ok(!result.details.safe_next_tools.includes('focusa_workpoint_checkpoint'));
  }
  assert.equal(recovery({},'/fixture','original','evidence_capture'),null);
});
const root = '/fixture/owned';
const work = {workpoint_id:'w',session_id:'native',project_root:root,continuity_id:'original',canonical:true,status:'active',padding:'x'.repeat(70000)};
function recover(input) {
  const runtime = {continuityId:'fresh'};
  const adopt = new Function('getAttachmentRuntime','setActiveWorkpointPacket','setActiveWorkpointSummary','setLastTrajectoryClarity','normalizeProjectRoot','isProjectRootAuthoritySafe','stampWorkpointPacketForCurrentPiSession','revokeWorkpointRequestAuthority',
    section('state','export function adoptPersistedContinuityForSession(', '// ── Build compact instructions')+';return adoptPersistedContinuityForSession')(
    ()=>runtime, p=>runtime.packet=p, ()=>{}, ()=>{}, x=>x, x=>x===root, x=>x, p=>({...p,action_authority_for_current_ask:false}));
  adopt({sessionId:'native',continuityId:'original',activeWorkpointPacket:shrink(input)},'native',root);
  return runtime;
}
test('oversized recovery keeps original session and continuity without restoring permission',()=>{
  for (const p of [work,{...work,session_id:undefined,session_identity:{pi_session_id:'native'}}]) {
    const result=recover(p);
    assert.equal(result.continuityId,'original');
    assert.equal(result.packet.session_id,'native');
    assert.equal(result.packet.action_authority_for_current_ask,false);
    assert.equal(result.packet.padding,undefined);
  }
});
test('compaction cannot promote rejected, foreign or adapter-restamped records',()=>{
  for (const patch of [{session_id:'other'},{session_id:null,pi_session_frame_key:'native'}, {status:'partial'},
    {status:'rejected_scope_mismatch'},{canonical:false},{project_root:'/other'},{continuity_id:'other'}]) {
    const result=recover({...work,...patch});
    assert.equal(result.continuityId,'fresh'); assert.equal(result.packet,null);
  }
});
test('newest exact session anchor wins; a damaged anchor cannot revive stale work or a different writer',()=>{
  const current={sessionId:'native',projectRoot:root,continuityId:'original',projectBindingDecisions:{
    native:{selected_project_root:root,continuity_id:'original'},foreign:{selected_project_root:'/other',continuity_id:'other'}}};
  const entry=data=>({type:'custom',customType:'focusa-state',data});
  const select=new Function('loadPersistedRecoveryState','normalizeProjectRoot',
    section('session','function nativeRecoveryForSession(', 'function seedAdHocRequestFromNativeRecovery(')+';return nativeRecoveryForSession')(
      data=>data.corrupt?null:data,String);
  const history=[entry(current),entry({...current,sessionId:'foreign'})];
  assert.equal(select(history,'native').decision,current.projectBindingDecisions.native);
  assert.equal(select(history,'new'),null);
  assert.equal(select([entry({...current,continuityId:'changed'})],'native').decision,null);
  assert.equal(select([...history,entry({...current,corrupt:true})],'native'),null);
  for(const change of [{degraded:true},{status:'revoked'},{session_identity:{pi_session_id:'other'}}]) {
    assert.equal(recover({...work,...change}).continuityId,'fresh');
  }
});
const matches=new Function('text',section('workpoint-request-binding','export function workpointMatchesCheckout(', '// Private request ownership')+';return workpointMatchesCheckout')(v=>String(v??'').trim());
const qualify=new Function('sameWorkstream','workpointMatchesCheckout',section('tools','function qualifyContinuation(', 'function backgroundJobFailureResult(')+';return qualifyContinuation')((a,b)=>a===b,matches);
const checkout={id:'primary',primary:true,projectRoot:root};
test('a recovered record and linked frontier cannot conceal a missing live projection', async()=>{
  const verify=new Function('normalizeProjectRoot',section('north-star','export function canonicalDaemonNorthStarReadiness(', 'export type NorthStarSurfaceState')+';return canonicalDaemonNorthStarReadiness')(String);
  const body={canonical:true, authority:'daemon_owned', status:'completed', project_root:root,
    trajectory_integrity_guard:{status:'READY'}, workpoint_linkage:{status:'linked', frontier_status:'ready',
      project_root:root, continuity_id:'original', workpoint_id:'w'},
    projection:{schema:'focusa.north_star_projection.v1',status:'missing',project_root:root,continuity_id:'original'}};
  const read = new Function('canonicalDaemonNorthStarReadiness',
    section('tools','async function continuationFrontier(', 'function qualifyContinuation(')+';return continuationFrontier')(verify);
  const run=()=>read(root,'original','w',async path=>{
    assert.match(path,/north-star-gate\?.*continuity_id=original/); return {ok:true,body};
  });
  assert.equal(await run(),'trajectory_projection_missing');
  body.projection.status='incomplete'; // The short projection deliberately omits non-active waypoints.
  assert.equal(await run(),'verified');
  body.workpoint_linkage.workpoint_id='other'; assert.equal(await run(),'frontier_scope_mismatch');
  body.workpoint_linkage.frontier_status='missing'; assert.equal(await run(),'frontier_reconciliation_required');
  body.projection.continuity_id='foreign'; assert.equal(await run(),'scope_mismatch');
  body.advisory=true; assert.equal(await run(),'canonical_authority_unverified');
});
const target={root_scope:{root_path:root},continuity_id:'original'};
const caller={session_id:'native',workstream:target};
const response={ok:true,body:{canonical:true,resume_packet:{workpoint:work}}};
test('saved record is distinct from live session, worktree and workstream',()=>{
  const check=(c=caller,r=response,sub='primary',verified=checkout)=>qualify(r,c,target,'native',sub,verified);
  assert.equal(check().attached,true);
  for (const verified of [null,{...checkout,projectRoot:'/foreign'}]) {
    const result=check(caller,{...response,body:{...response.body,bootstrap_ready:true}},'primary',verified);
    assert.equal(result.record_recovered,true); assert.equal(result.attached,false);
  }
  assert.equal(check(caller,{ok:true,body:{...response.body,degraded:true}}).record_recovered,false);
  assert.equal(check(caller,{ok:true,body:{...response.body,resume_packet_v2:{canonical:false}}}).record_recovered,false);
  const fork={...checkout,id:'linked',primary:false};
  const linked={ok:true,body:{canonical:true,resume_packet:{workpoint:{...work,working_subpath_id:'linked'}}}};
  assert.equal(check(caller,linked).attached,false);
  assert.equal(check(caller,linked,'linked',fork).attached,true);
  linked.body.resume_packet.working_subpath_id='other';
  assert.equal(check(caller,linked,'linked',fork).attached,false);
  for (const result of [check(null),check({...caller,session_id:'other'}),check({...caller,workstream:{}}),check(caller,response,'fork')]) {
    assert.equal(result.record_recovered,true); assert.equal(result.attached,false);
  }
  for (const packet of [{},{...work,canonical:false},{...work,status:'partial'},{...work,continuity_id:'other'},{...work,project_root:'/other'}]) {
    assert.equal(check(caller,{ok:true,body:{canonical:true,resume_packet:packet}}).record_recovered,false);
  }
});
test('dispatch refusal stays local and does not echo the command or ask for permission',()=>{
  const failure=new Function('backgroundJobErrorDetails','northStarRecoveryTools','toolResult',section('tools','function backgroundJobFailureResult(', 'function safeErrorText(')+';return backgroundJobFailureResult')(e=>e,()=>[],(ok,status,text,data)=>({ok,status,text,data}));
  for (const e of [{message:'private command NORTH_STAR_ADMISSION_BLOCKED'},{failure_class:'north_star_admission_blocked',message:'private command'},
    {failure_class:'attachment_scope_missing',message:'private command',bootstrap_ready:true}]) {
    const result=failure('Background job dispatch',e);
    assert.equal(result.status,'dispatch_refused'); assert.equal(result.ok,false);
    assert.match(result.text,/continue independent authorized work/); assert.doesNotMatch(result.text,/private command/);
  }
  const unknown=failure('Background job dispatch',{message:'private command timed out',exit_code:409});
  assert.equal(unknown.status,'blocked'); assert.equal(unknown.data.operation_admission,'unknown');
  assert.equal(unknown.data.job_completed,null); assert.equal(unknown.data.retry_safe,false);
  assert.doesNotMatch(unknown.text,/private command|not started/);
  assert.equal(unknown.data.next_tools[0],'focusa_bg_status');
});
