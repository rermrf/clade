// G4 boundary only. Each CLI call has a fresh connection. No merge endpoint.
const {spawn}=require('node:child_process');
const {randomUUID,createHmac,createHash}=require('node:crypto');
const {once}=require('node:events');
const assert=require('node:assert/strict');
const encode=require('./proof-encoding.cjs');
const {layout}=require('./review.cjs');
module.exports=async({key,credentials,permit,merge,apply,get,project,publish,pending,checkpoint,three,open,merger,clickSign,control,provider,post,pendingVote})=>{
  const status=()=>project('query','publication.get',key).permit;
  const screen=async label=>{
    await open(merger,'merge');
    for(const width of [1280,360]){
      await merger.setViewportSize({width,height:800});
      assert.ok((await merger.locator('dl.summary').innerText()).includes(label),label);
      await layout(merger,'permit-'+width);
    }
  };
  const request=async(verb,msg,db=process.env.CLADE_PG_DATABASE)=>{
    const child=spawn(process.env.CLADE_EXEC,[verb,'-'],{env:{...process.env,...credentials,CLADE_PG_DATABASE:db},windowsHide:true,stdio:'pipe',timeout:30000});
    let out='',err='';
    child.stdout.on('data',s=>out+=s);child.stderr.on('data',s=>err+=s);
    const close=once(child,'close');child.stdin.end(JSON.stringify(msg));
    const [code]=await close;
    assert.ok(code===0||code===2);
    const v=JSON.parse(code===0?out:err);
    return code===0?v.result:(v.error.code||v.error);
  };
  const propose=(id,base_rev)=>request('apply',{schema:'clade.project.v1',workspace:'library',op:'merge.request',request_id:id,base_rev,payload:key});
  const auth=(c,lab)=>request('publish',{...key,op:'authorize',approval:c.digest,lab});
  const mark=(c,p)=>auth(c,{step:'mark',permit:p.digest,version:p.version});
  const attest=(m,body,mac,db)=>{
    body={request:m.request,...body};
    mac??=createHmac('sha256',credentials.CLADE_PUBLICATION_MERGE_PROOF).update('clade/merge_result/v1\n'+encode(body)).digest('hex');
    return request('publish',{...key,op:'check',previous:m.intent,lab:{step:'observe',body,mac}},db);
  };
  const check=m=>publish('check',undefined,undefined,m.intent);
  const one=(items,loser)=>{
    assert.equal(items.filter(i=>i===loser).length,1,JSON.stringify(items));
    const winner=items.find(i=>typeof i==='object');assert.ok(winner);return winner;
  };
  async function duringRead(c,p,change){
    await control('hold-snapshot');
    const waiting=provider.response(),result=mark(c,p);
    assert.equal((await waiting).holding,true);
    try{await change();}finally{await control('release-snapshot');}
    return result;
  }
  const first=status();
  assert.equal(first.generation,1);assert.equal(first.state,'unsent');
  await screen('未发送');
  apply('merge.request',key,merge.bundle.serial,'approval_used');
  publish('snapshot',undefined,'approval_used',merge.bundle.target.proposal);
  assert.equal(await duringRead(merge,first,()=>checkpoint('permit-boundary')),'approval_expired');
  assert.equal(await mark(merge,first),'approval_expired');
  await checkpoint('permit-expire');await control('clock-2');
  assert.equal(status().reason,'expired');
  publish('authorize',merge.digest,'approval_expired');
  const old=get('merge');
  const ids=[randomUUID(),randomUUID()];
  const results=await Promise.all([...ids.map(id=>propose(id,old.bundle.serial)),mark(old,first)]);
  assert.ok(['approval_expired','not_approved','approval_used'].includes(results.pop()));
  const winner=one(results,'stale_card'),id=ids[results.indexOf(winner)];
  assert.deepEqual(apply('merge.request',key,old.bundle.serial,undefined,id),winner);
  merge=get('merge');
  assert.equal(merge.bundle.merge_slot.predecessor,permit.permit);
  assert.equal(merge.bundle.merge_slot.generation,2);
  assert.equal(merge.bundle.target.proposal,old.bundle.target.proposal);
  apply('merge.request',key,merge.bundle.serial,'application_pending');
  assert.equal(merge.seq,0);assert.notEqual(merge.digest,old.digest);
  assert.equal((await post(merger,pendingVote)).error,'unauthorized');
  await three('merge');await open(merger,'merge');await clickSign(merger,'merge');
  publish('authorize',old.digest,'not_approved');
  const next=one(await Promise.all([auth(merge),auth(merge)]),'approval_used');
  assert.equal(next.generation,2);assert.equal(next.predecessor,permit.permit);
  assert.equal(get('merge',old.bundle.serial).permit.successor,next.permit);
  assert.equal(status().available,true);
  publish('authorize',merge.digest,'approval_used');
  console.log('PASS: G4 same Q, original window expired, new three reviews and WebAuthn',next.permit);
  const second=status();
  const marker=one(await Promise.all([mark(merge,second),mark(merge,second)]),'approval_used');
  assert.equal(marker.state,'possibly_sent');
  assert.equal(marker.outbound,false);
  assert.equal(await mark(merge,second),'approval_used');
  assert.equal(pending().length,1);assert.equal(pending()[0].intent,marker.intent);
  await screen('可能已发送');
  // Marker committed, process lost before any send. Even a new worker only checks.
  for(const outcome of ['timeout','404','unknown','not_applied']){
    assert.equal((await attest(marker,{outcome})).state,'possibly_sent');
    assert.equal(check(marker).check_only,true);
    assert.equal(check(marker).state,'possibly_sent');
  }
  const partial={outcome:'not_applied',terminal:true,sealed:true,in_flight:false};
  assert.equal((await attest(marker,partial)).state,'possibly_sent');
  const terminal={...partial,closed_ms:marker.sent_ms,applied:false,late_effects_excluded:true,
    request_digest:createHash('sha256').update('clade/merge_request/v1\n'+encode(marker.request)).digest('hex')};
  for(const patch of [{applied_ms:marker.sent_ms},{closed_ms:marker.sent_ms-1},{request_digest:'0'.repeat(64)},{late_effects_excluded:false}]){
    assert.equal((await attest(marker,{...terminal,...patch})).state,'possibly_sent');
  }
  assert.equal(await attest(marker,terminal,'0'.repeat(64)),'invalid_attestation');
  assert.equal(await attest(marker,{...terminal,request:{...marker.request,intent:permit.permit}}),'target_mismatch');
  apply('merge.request',key,merge.bundle.serial,'merge_blocked');
  publish('snapshot',undefined,'merge_blocked',merge.bundle.target.proposal);
  assert.equal((await attest(marker,terminal)).state,'not_applied');
  assert.equal((await attest(marker,terminal)).replay,true);
  assert.equal(pending().length,0);
  await screen('已确认未执行');
  apply('merge.request',key,merge.bundle.serial);const third=get('merge');
  assert.equal(third.bundle.merge_slot.predecessor,next.permit);
  await three('merge');await open(merger,'merge');await clickSign(merger,'merge');
  assert.equal(publish('authorize',third.digest).generation,3);
  const stale=status();
  // Invalidate the review while the marker is outside its transaction.
  const losing=await duringRead(third,stale,async()=>{
    await control('revoked');publish('evidence',undefined,'missing_review');
  });
  assert.equal(losing,'stale_proposal');
  assert.equal(status().revoked,true);assert.equal(status().state,'unsent');
  assert.deepEqual(pending(),[]);
  const q=publish('snapshot',undefined,undefined,third.bundle.target.proposal);
  assert.notEqual(q.proposal,third.bundle.target.proposal);
  publish('ci');await control('approve');publish('evidence');
  apply('merge.request',key,third.bundle.serial);const fourth=get('merge');
  assert.equal(fourth.bundle.merge_slot.generation,4);
  assert.equal(fourth.bundle.merge_slot.predecessor,stale.digest);
  await three('merge');await open(merger,'merge');await clickSign(merger,'merge');
  assert.equal(publish('authorize',fourth.digest).generation,4);
  await checkpoint('permit-backup');
  const latest=status();
  assert.equal(await mark(merge,second),'approval_used');
  const sent=await mark(fourth,latest);
  assert.equal(sent.state,'possibly_sent');await checkpoint('permit-restored '+sent.intent);
  assert.equal(check(sent).state,'possibly_sent');
  const restored=await request('publish',{...key,op:'check',previous:sent.intent},'work_restored');
  assert.equal(restored.sent_ms,null);assert.equal(restored.frozen,true);
  const observation=await attest(sent,{outcome:'404'},undefined,'work_restored');
  assert.equal(observation.state,'possibly_sent');assert.equal(observation.frozen,true);
  const success=m=>({outcome:'confirmed',applied_ms:m.sent_ms,actor:706,commit:{algorithm:'sha256',value:'1'.repeat(64)},parents:[m.request.base,m.request.key.head],tree:m.request.tree});
  const copyPending=await request('query',{op:'pending'},'work_restored');
  const entries=copyPending.items.filter(i=>i.intent!==marker.intent&&i.intent!==sent.intent);
  assert.equal(entries.length,1);
  const prior={intent:entries[0].intent,request:{...sent.request,generation:3,
    intent:entries[0].intent,q:third.bundle.target.proposal,permit:stale.digest}};
  assert.equal((await attest(sent,success(sent),undefined,'work_restored')).state,'confirmed');
  const secondReport=await attest(prior,success({...prior,sent_ms:sent.sent_ms}),undefined,'work_restored');
  assert.equal(secondReport.state,'possibly_sent');assert.equal(secondReport.frozen,true);
  apply('work.withdraw',{order:key.order,action:'merge',digest:fourth.digest,reason:'stop'},fourth.bundle.serial);
  assert.equal(check(sent).revoked,true);
  assert.equal(await mark(fourth,latest),'approval_used');
  assert.equal(check(sent).frozen,false);
  const altered=await attest(sent,{outcome:'404',request:{...sent.request,permit:permit.permit}});
  assert.equal(altered.state,'possibly_sent');assert.equal(altered.frozen,true);
  assert.equal(check(sent).frozen,true);
  const receipt=await attest(sent,success(sent));
  assert.equal(receipt.state,'confirmed');assert.equal(receipt.frozen,true);
  assert.equal((await attest(sent,success(sent))).replay,true);
  await screen('已确认成功');
  assert.equal((await attest(marker,{outcome:'conflict'})).frozen,true);
  assert.equal((await attest(marker,success(marker))).frozen,true);
  assert.equal(check(marker).state,'not_applied');assert.equal(check(sent).state,'confirmed');
  apply('merge.request',key,fourth.bundle.serial,'merge_blocked');
  assert.equal(pending().length,2);
  console.log('PASS: G4 check only, signed terminal denial, revoked late success and frozen conflict',marker.intent,sent.intent);
};
