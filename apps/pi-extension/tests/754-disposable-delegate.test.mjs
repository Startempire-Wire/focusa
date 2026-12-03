import './helpers/native-source-loader.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdtemp,mkdir,rm} from 'node:fs/promises';
import {tmpdir,userInfo} from 'node:os';
import {join,resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {spawn} from 'node:child_process';
import {once} from 'node:events';
import {createServer} from 'node:net';
import {randomUUID,generateKeyPairSync,sign} from 'node:crypto';
import {setTimeout as delay} from 'node:timers/promises';

// Run in a disposable OVH checkout with the candidate TS loader and SDK.
// No supplied URL, service credentials, installed daemon or model provider.
test('registered native delegate redeems one exact grant on a disposable daemon', {skip:process.env.FOCUSA_DISPOSABLE_COMMISSION !== '1',timeout:45000}, async t=>{
  const sdk=resolve(process.env.FOCUSA_NATIVE_PI_SDK_ROOT,'dist/core');
  const binary=resolve(process.env.FOCUSA_E2E_DAEMON);
  const home=await mkdtemp(join(tmpdir(),'focusa-grantee-'));t.after(()=>rm(home,{recursive:true,force:true}));
  const root=join(home,'project');await mkdir(root);
  const socket=createServer();socket.listen(0,'127.0.0.1');await once(socket,'listening');const port=socket.address().port;await new Promise(r=>socket.close(r));
  const addr=`127.0.0.1:${port}`,base=`http://${addr}/v1`,admin=randomUUID();
  const child=spawn(binary,[],{cwd:root,stdio:'ignore',env:{HOME:home,PATH:process.env.PATH,USER:userInfo().username,FOCUSA_DATA_DIR:join(home,'data'),FOCUSA_CONFIG_DIR:join(home,'config'),FOCUSA_BIND:addr,FOCUSA_AUTH_TOKEN:admin,FOCUSA_TEST_MODE:'1'}});
  t.after(async()=>{if(child.exitCode===null && child.signalCode===null){const done=once(child,'exit');child.kill('SIGKILL');await done;}});
  const post=async(p,token,data,expected)=>{const r=await fetch(base+p,{method:'POST',redirect:'error',signal:AbortSignal.timeout(3000),headers:{authorization:`Bearer ${token}`,'content-type':'application/json',...(p.startsWith('/attachments/')?{'x-focusa-permissions':'attachments:write'}:{})},body:JSON.stringify(data)});if(expected!==undefined){assert.equal(r.status,expected,p);return;}assert.ok(r.ok,`${p} ${r.status}`);return r.status===204?null:r.json()};
  for(let i=0;;i++){assert.equal(child.exitCode,null);try{if((await fetch(base+'/health',{signal:AbortSignal.timeout(500)})).ok)break;}catch{}assert.ok(i<100,'disposable daemon unavailable');await delay(100);}
  const pair=async name=>{const {code}=await post('/device/pair/start',admin,{device_name:name,platform:'linux',scopes:['read','write']});return post('/device/pair/complete',admin,{code,host:name})};
  const delegate=await pair('delegate'),recipient=await pair('receiver');
  const load=path=>import(pathToFileURL(join(sdk,path)).href);
  const {SessionManager}=await load('session-manager.js');const session=SessionManager.inMemory(root);
  const {loadExtensionFromFactory,createExtensionRuntime}=await load('extensions/loader.js');const {createEventBus}=await load('event-bus.js');
  const {registerCommissionCommand}=await import('../src/commission-command.ts');const state=await import('../src/state.ts');
  const extension=await loadExtensionFromFactory(registerCommissionCommand,root,createEventBus(),createExtensionRuntime(),'disposable-delegate');
  const handler=extension.commands.get('focusa-commission').handler;
  const key=state.makeSessionBootstrapAttachmentKey(session.getSessionId());const rt=state.getAttachmentRuntime(key);rt.cfg={focusaApiBaseUrl:base,focusaToken:delegate.token};
  const target={attachment:{workstream:{root_scope:{scope_kind:'project',scope_id:'fixture',root_path:root,canonical_name:'fixture',fingerprint:'fixture'},continuity_id:'fixture'},session_id:SessionManager.inMemory(root).getSessionId(),instance_id:'receiver',attachment_id:randomUUID()},workstream_id:'fixture',working_subpath_id:'primary',workpoint_id:randomUUID(),actor_id:`principal:device:${recipient.device_id}`,grant_id:randomUUID()};
  const receiverKey=generateKeyPairSync('ed25519');const pub=receiverKey.publicKey.export({format:'jwk'});const req={target,session_public_key:[...Buffer.from(pub.x,'base64url')]};
  let challenge;const approve=()=>state.runWithAttachmentRuntime(key,()=>handler(`approve ${JSON.stringify(req)}`,{sessionManager:session,ui:{notify:value=>{challenge=value}}}));
  const denied=async()=>{await post('/attachments/commission/approve',delegate.token,{...req,confirm:true,delegated_only:true},403);await assert.rejects(approve(),/No verified delegated challenge/)};
  await denied();await post('/attachments/commission/delegate',admin,{target,delegate_device_id:delegate.device_id,confirm:true,expires_at:Math.floor(Date.now()/1000)+90});
  // An overbroad target must fail without consuming the exact grant.
  const exactPoint=target.workpoint_id;target.workpoint_id=randomUUID();await denied();target.workpoint_id=exactPoint;
  await approve();assert.match(challenge,/^focusa:interactive-commission:v1:[a-f0-9]{64}$/);
  await denied();
  // Even authentic possession does not make an unregistered assignment admissible.
  const signature_hex=sign(null,Buffer.from(challenge),receiverKey.privateKey).toString('hex');
  await post('/attachments/commission/accept',recipient.token,{target,signature_hex},403);
  assert.equal(state.attachmentRuntimeRegistry.boundSessionAttachment(session.getSessionId())?.workstream.root_scope.scope_kind==='project',false);
});
