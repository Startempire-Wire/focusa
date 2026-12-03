import assert from 'node:assert/strict';
import { test } from 'node:test';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import ts from 'typescript';
const require = createRequire(import.meta.url);
function load(name, mocks={}) {
  const exports={};
  const source=readFileSync(new URL(`../src/${name}.ts`,import.meta.url),'utf8');
  const code=ts.transpileModule(source,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2022}}).outputText;
  new Function('exports','require',code)(exports,k=>mocks[k]??require(k)); return exports;
}
test('same receiver reconciles a lost reply; fresh command instance cannot recover the prior key',async()=>{
  const bootstrap={workstream:{root_scope:{scope_kind:'host'},continuity_id:'extension-bootstrap'},session_id:'native',instance_id:'instance',attachment_id:'attachment'};
  const trace=[]; let adopted=0, available=false;
  const state={currentAttachmentKey:()=>bootstrap,makeAttachmentKey:({projectRoot,continuityId})=>({...bootstrap,workstream:{root_scope:{root_path:projectRoot,scope_kind:'project'},continuity_id:continuityId}}),promoteCurrentSessionAttachment:()=>adopted++,focusaFetch:async route=>{trace.push(route);return available?{attachment_receipt:'aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee',grant_status:'active',writer_granted:false,execution_admission:false}:null}};
  const {registerCommissionCommand}=load('commission-command',{'./commission-possession.js':load('commission-possession'),'./state.js':state});
  const fresh=()=>{let handler;registerCommissionCommand({registerCommand:(_,c)=>{handler=c.handler}});return args=>handler(args,{sessionManager:{getSessionId:()=>bootstrap.session_id},ui:{notify(){}}})};
  const run=fresh();await run('begin '+JSON.stringify({project_root:process.cwd(),continuity_id:'continuity',workstream_id:'workstream',workpoint_id:'fixture',actor_id:'fixture',grant_id:'grant',working_subpath_id:'primary'}));
  await assert.rejects(run('accept focusa:interactive-commission:v1:'+'a'.repeat(64)),/No verified active/);
  available=true;await assert.rejects(fresh()('readback'),/cannot be recovered/);assert.equal(adopted,0);
  await run('readback');assert.equal(adopted,1);assert.deepEqual(trace.map(p=>p.split('/').at(-1)),['accept','receipt','receipt']);
  const restarted=fresh();
  await restarted('begin '+JSON.stringify({project_root:process.cwd(),continuity_id:'continuity',workstream_id:'workstream',workpoint_id:'fixture',actor_id:'fixture',grant_id:'new-grant',working_subpath_id:'primary',recovery:{prior_grant_id:'grant',original_receipt:'bbbbbbbb-bbbb-cccc-dddd-eeeeeeeeeeee'}}));
  await assert.rejects(restarted('accept focusa:interactive-commission:v1:'+'b'.repeat(64)),/Original attachment receipt mismatch/);
  assert.equal(adopted,1);
});
