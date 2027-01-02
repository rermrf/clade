'use strict';
// Only for an authenticated read-only export of the sealed order.
// Never accepts a model-supplied claim of repair or verification.
const {sha,hex,encode,canonical,requireThat}=require('./policy.cjs');
const {verifyProof}=require('./ledger.cjs');
const digest=(d,v)=>sha('clade/'+d+'/v2\n'+encode(v));
function advanceReview(pages,req,passed){
  const {review}=req;
  if(review.page===undefined){
    // A read interrupts pagination even if the draft did not change.
    pages.length=0;
    return;
  }
  requireThat(passed && review.page===pages.length && review.identity.draft===req.draft
    && review.identity.page_hashes[pages.length]===review.page_sha256,'stale_diff');
  pages.push(review.page_sha256);
}
function audit(book,policy,key,{events,change}){
  const all=book.facts().filter(r=>r.policy===policy);
  const final=events.find(e=>e.kind==='consumed'&&e.consumed===change.body.consumed_context_ref);
  requireThat(final && all.length && !book.frozen() && all.every(r=>['settled','discarded','not_sent'].includes(r.state)),'incomplete_ledger');
  const rows=all.filter(r=>r.intent.context.fence.epoch===final.fence.epoch && r.state!=='not_sent');
  requireThat(rows.length && rows.every(r=>r.state==='settled') && all.filter(r=>r.state!=='not_sent').length<=8,'incomplete_chain');
  for(const r of all)if(r.state!=='not_sent'){
    const x=r.intent.context.context.policy;
    requireThat(sha(key)===x.proxy_key);
    verifyProof({key,policy,x},{...r,intent:canonical(r.intent)},r.detail);
  }
  const seen=new Set(),tests=[],read=new Set(),pages=[];
  let previous,thread,epoch,passed=false,confirmation,source;
  const once=(kind,pred)=>{
    const all=events.filter(e=>e.kind===kind && pred(e));
    requireThat(all.length===1,'history_mismatch');return all[0];
  };
  for(const row of rows){
    const {intent,detail}=row,b=intent.context,x=b.context.policy,f=detail.fact;
    const find=k=>once(k,e=>e.call_id===row.id);
    const req=find('agent_requested'),sent=find('codex_sent'),obs=find('codex_observed'),used=find('consumed'),m=used.manifest;
    requireThat(sha(key)===x.proxy_key && row.development===b.order && req.development===b.order
      && req.permit===policy && req.wire_sha256===b.wire && sent.body_sha256===intent.body_sha256
      && canonical(obs.fact)===canonical(f) && obs.tag===detail.tag && m.receipt===detail.tag
      && f.status==='completed' && canonical(m.provider)===canonical(f)
      && digest('codex_sent',sent)===m.dispatch && digest('agent_request',req)===m.request
      && digest('consumed',m)===used.consumed && b.context.previous===(previous||b.context.scope)
      && m.previous===b.context.previous && m.turn===f.physical_turn && m.thread_ref===b.context.thread
      && m.thread_ref===(thread||m.thread_ref) && b.fence.epoch===(epoch||b.fence.epoch)
      && !confirmation && hex(m.terminal) && !seen.has(f.physical_thread),'history_mismatch');

    seen.add(f.physical_thread);thread=m.thread_ref;epoch=b.fence.epoch;source=x.source;
    previous=used.consumed;
    if(tests.length){
      const t=tests.at(-1);
      requireThat(req.draft===t.draft && req.diagnostic.invocation===t.invocation && req.diagnostic.reason===t.reason,'stale_test');
    }
    for(const i of req.inputs)if(i.source.kind)read.add(i.source.kind==='section'?'section':i.source.path);
    advanceReview(pages,req,passed);
    if(m.state.phase==='test'){
      pages.length=0;
      requireThat(req.draft!==m.state.draft && req.issued.length,'missing_edit');
      const result=once('test_observed',e=>e.observation.draft_or_commit===m.state.draft).observation;
      requireThat(['compile_failed','test_failed','pass'].includes(result.reason),'infrastructure');
      tests.push({call:row.id,draft:m.state.draft,invocation:result.invocation,reason:result.reason});
      passed=result.reason==='pass';
    }
    if(m.state.phase==='frozen'){
      requireThat(pages.length && pages.length===req.review.identity.pages && m.state.files.length===2,'unconfirmed');
      confirmation=used.consumed;
    }
  }
  requireThat(confirmation && change.body.consumed_context_ref===confirmation
    && ['src/types.rs','src/lib.rs','section'].every(s=>read.has(s)),'incomplete_chain');
  return {source,requests:all.filter(r=>r.state!=='not_sent').length,final_epoch_requests:rows.length,tests,first_pass:tests[0].reason==='pass',
    passed_after_compile_failure:tests.some(v=>v.reason==='compile_failed')&&passed,
    passed_after_test_failure:tests.some(v=>v.reason==='test_failed')&&passed,pages:pages.length,
    usage_micros:all.reduce((n,r)=>n+r.cost,0),confirmation,autonomy_accepted:false};
}
module.exports={audit,advanceReview};
