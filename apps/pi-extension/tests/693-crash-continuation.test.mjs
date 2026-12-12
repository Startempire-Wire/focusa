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
const qualify=new Function('sameWorkstream',section('tools','function qualifyContinuation(', 'function backgroundJobFailureResult(')+';return qualifyContinuation')((a,b)=>a===b);
const target={root_scope:{root_path:root},continuity_id:'original'};
const caller={session_id:'native',workstream:target};
const response={ok:true,body:{canonical:true,resume_packet:{workpoint:work}}};
test('saved record is distinct from live session, worktree and workstream',()=>{
  const check=(c=caller,r=response,sub='primary')=>qualify(r,c,target,'native',sub,'primary');
  assert.equal(check().attached,true);
  for (const result of [check(null),check({...caller,session_id:'other'}),check({...caller,workstream:{}}),check(caller,response,'fork')]) {
    assert.equal(result.record_recovered,true); assert.equal(result.attached,false);
  }
  for (const packet of [{},{...work,canonical:false},{...work,status:'partial'},{...work,continuity_id:'other'},{...work,project_root:'/other'}]) {
    assert.equal(check(caller,{ok:true,body:{canonical:true,resume_packet:packet}}).record_recovered,false);
  }
});
test('dispatch refusal stays local and does not echo the command or ask for permission',()=>{
  const failure=new Function('backgroundJobErrorDetails','northStarRecoveryTools','toolResult',section('tools','function backgroundJobFailureResult(', 'function safeErrorText(')+';return backgroundJobFailureResult')(e=>e,()=>[],(ok,status,text)=>({ok,status,text}));
  for (const e of [{message:'private command NORTH_STAR_ADMISSION_BLOCKED'},{failure_class:'north_star_admission_blocked',message:'private command'}]) {
    const result=failure('Background job dispatch',e);
    assert.equal(result.status,'dispatch_refused'); assert.equal(result.ok,false);
    assert.match(result.text,/continue independent authorized work/); assert.doesNotMatch(result.text,/private command/);
  }
  assert.equal(failure('Background job dispatch',{message:'unknown'}).status,'blocked');
});
