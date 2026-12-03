import type { ExtensionAPI } from '@earendil-works/pi-coding-agent';
import { isDeepStrictEqual } from 'node:util';
import { beginCommissionPossession } from './commission-possession.js';
import { currentAttachmentKey, focusaFetch, makeAttachmentKey, promoteCurrentSessionAttachment } from './state.js';

type Ceremony = { signer: ReturnType<typeof beginCommissionPossession>; target: { attachment: ReturnType<typeof makeAttachmentKey>; working_subpath_id: string; workstream_id: string; workpoint_id: string; actor_id: string; grant_id: string; evidence_write_target?: string; recovery?: { original_receipt: string; prior_grant_id: string } }; submitted: boolean; challenge?: string };

export function registerCommissionCommand(pi: ExtensionAPI) {
  const pending = new Map<string, Ceremony>(); // process-local only; no private key recovery on restart
  pi.registerCommand('focusa-commission', {
    description: 'Attachment only: begin <target JSON>, approve <receiver request JSON> with an existing exact delegation, accept <challenge>, or readback (no writer grant)',
    handler: async (args, ctx) => {
      const session = ctx.sessionManager.getSessionId();
      const original = currentAttachmentKey();
      const unchanged = () => original && original.session_id === session && original.workstream.root_scope.scope_kind === 'host' && original.workstream.continuity_id === 'extension-bootstrap' && ctx.sessionManager.getSessionId() === session && isDeepStrictEqual(currentAttachmentKey(),original);
      const [op, ...rest] = args.trim().split(/\s+/);
      if (op === 'approve') {
        // Delegate uses its own transport and never adopts the recipient's key.
        // Reject the administrative fallback: this command cannot mint a grant.
        if (!original || original.session_id !== session) throw new Error('Current delegate session required');
        const {target,session_public_key}=JSON.parse(rest.join(' '));
        const reply=await focusaFetch('/attachments/commission/approve',{method:'POST',headers:{'x-focusa-permissions':'attachments:write'},body:JSON.stringify({target,session_public_key,confirm:true,delegated_only:true})});
        if (ctx.sessionManager.getSessionId()!==session || !isDeepStrictEqual(currentAttachmentKey(),original) || reply?.execution_admission!==false || !/^focusa:interactive-commission:v1:[a-f0-9]{64}$/.test(reply?.challenge ?? '')) throw new Error('No verified delegated challenge; do not retry without reconciliation');
        ctx.ui.notify(reply.challenge,'info');
        return;
      }
      if (!unchanged() || !original) throw new Error('Fresh unassigned native session required; existing assignment preserved');
      if (op === 'begin') {
        if (pending.has(session)) throw new Error('Commissioning is already pending');
        const t = JSON.parse(rest.join(' '));
        for (const field of ['project_root','continuity_id','workstream_id','workpoint_id','actor_id','grant_id']) if (typeof t?.[field] !== 'string' || !t[field].trim()) throw new Error('Incomplete explicit target');
        if (t.working_subpath_id !== 'primary') throw new Error('Only primary is supported');
        if (t.recovery !== undefined && (!t.recovery || typeof t.recovery.original_receipt !== 'string' || !/^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(t.recovery.original_receipt) || typeof t.recovery.prior_grant_id !== 'string' || !t.recovery.prior_grant_id.trim() || t.recovery.prior_grant_id === t.grant_id)) throw new Error('Exact original receipt and distinct prior grant required');
        const attachment = makeAttachmentKey({projectRoot:t.project_root,continuityId:t.continuity_id,sessionId:session,instanceId:original.instance_id,attachmentId:original.attachment_id});
        if (t.evidence_write_target !== undefined && t.evidence_write_target !== t.workpoint_id) throw new Error('Evidence write target differs from assignment');
        const target = { attachment, ...(t.evidence_write_target === undefined ? {} : { evidence_write_target:t.evidence_write_target }), working_subpath_id:'primary', workstream_id:t.workstream_id, workpoint_id:t.workpoint_id, actor_id:t.actor_id, grant_id:t.grant_id, ...(t.recovery === undefined ? {} : { recovery: { original_receipt:t.recovery.original_receipt, prior_grant_id:t.recovery.prior_grant_id } }) };
        const signer = beginCommissionPossession(ctx.sessionManager);
        pending.set(session,{target,signer,submitted:false});
        ctx.ui.notify(JSON.stringify({target,session_public_key:signer.publicKey}), 'info');
        return;
      }
      const p = pending.get(session);
      if (!p) throw new Error('No current native possession key; prior key cannot be recovered');
      if (op !== 'accept' && op !== 'readback') throw new Error('Expected accept or readback');
      const send = (route:string, purpose:'accept'|'readback') => focusaFetch(`/attachments/commission/${route}`,{method:'POST',headers:{'x-focusa-permissions':'attachments:write'},body:JSON.stringify({target:p.target,signature_hex:p.signer.proof(p.challenge!,purpose)})});
      if (op === 'accept') {
        if (p.submitted) throw new Error('Acceptance already attempted; use readback');
        p.challenge = rest.join(' ');
        p.signer.proof(p.challenge,'accept'); // reject malformed challenge before marking submitted
        p.submitted = true;
        await send('accept','accept'); // lost reply has the same recovery path
      }
      if (!p.submitted || !p.challenge || !unchanged()) throw new Error('No matching acceptance attempt');
      const receipt = await send('receipt','readback');
      if (!unchanged() || pending.get(session) !== p || !receipt || receipt.grant_status !== 'active' || receipt.writer_granted !== false || receipt.execution_admission !== false || !/^[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}$/.test(receipt.attachment_receipt)) throw new Error('No verified active attachment receipt; assignment unchanged');
      if (p.target.recovery && receipt.attachment_receipt !== p.target.recovery.original_receipt) throw new Error('Original attachment receipt mismatch; assignment unchanged');
      const w=p.target.attachment.workstream;
      const input={projectRoot:w.root_scope.root_path,continuityId:w.continuity_id,sessionId:session};
      if (!isDeepStrictEqual(makeAttachmentKey({...input,instanceId:original.instance_id,attachmentId:original.attachment_id}),p.target.attachment)) throw new Error('Target identity changed');
      promoteCurrentSessionAttachment(input);
      pending.delete(session);
      ctx.ui.notify('Attachment verified and adopted; no writer or execution admission.', 'info');
    },
  });
}
