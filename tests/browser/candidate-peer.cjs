// V10 acceptance. Only synthetic device frames go through the M4 relay.
const {Peer,checkPair,selection}=require('./handoff.cjs');
const {setTimeout:sleep}=require('node:timers/promises');
const {randomUUID}=require('node:crypto');
const assert=require('node:assert/strict');
module.exports=async({url,a,b,get,poll,daemon})=>{
  const alias=selection(process.argv.slice(2));assert.equal(typeof alias,'object');
  assert.match(url,/^http:\/\/localhost:\d+$/);
  process.env.CLADE_TEST_AGENT=daemon;
  const peers=[];let failure;
  const ask=async peer=>{
    peer.send('edit',{model_image:poll.model_image,test_image:poll.test_image});
    const p=await peer.read();assert.equal(p.kind,'request');
    assert.equal(p.request.schema,'clade.device.v2');assert.deepEqual(p.request.command,poll);
    return p;
  };
  async function capture(peer,grant){
    const sent={};let remaining=grant.remaining_ms;
    for(let n=0;n<32;n++){
      const p=await peer.read();
      if(p.kind==='exit')throw Error('candidate runner stopped: '+p.result?.error);
      const {op,fence,execution}=p.request.command;
      assert.deepEqual(fence,grant.fence);assert.equal(p.request.schema,'clade.device.v2');
      if(op==='candidate.seal'){
        assert.ok(sent['candidate.edited'] && sent['candidate.part']);
        return {sent,remaining,seal:p};
      }
      if(op==='candidate.begin'){
        assert.equal(execution.exit,0);assert.equal(execution.files.length,2);
      }
      assert.notEqual(op,'candidate.failed');
      sent[op]=p.request;
      remaining=(await peer.forward(p)).remaining_ms;
    }
    throw Error('candidate peer frame budget');
  }
  async function tree(peer,grant){
    peer.send('candidate-tree');const v=await peer.read();
    assert.equal(v.kind,'candidate-tree');assert.equal(v.instance,grant.fence.instance);
    assert.equal(v.base,grant.editor.base.value);assert.match(v.tree,/^[a-f0-9]{64}$/);
    return v.tree;
  }
  try {
    peers.push(new Peer('reader-a',undefined,true));peers.push(new Peer('reader-b',alias,true));
    const ready=await Promise.all(peers.map(p=>p.read()));checkPair(...ready,true,true);
    peers.forEach((p,i)=>{p.url=url;p.token=[a,b][i];});
    const requests=await Promise.all(peers.map(ask));
    const grants=await Promise.all(peers.map((p,i)=>p.forward(requests[i])));
    const i=grants.findIndex(v=>v.kind==='leased');assert.notEqual(i,-1);
    const old=peers[i],next=peers[1-i],first=grants[i];
    assert.equal(grants[1-i].idle,true);assert.equal((await next.read()).result.idle,true);
    const lost=await capture(old,first);
    old.send('reply',{seq:lost.seal.seq,drop:true});
    const retry=await old.read();assert.deepEqual(retry.request,lost.seal.request);
    old.send('reply',{seq:retry.seq,drop:true});
    const exit=await old.read();assert.equal(exit.code,2);assert.equal(exit.result.error,'transport_error');
    const expected=await tree(old,first);assert.equal(get().status,'collecting');
    assert.ok(lost.remaining>0 && lost.remaining<=30000);await sleep(lost.remaining+200);
    assert.equal(get().status,'expired');
    const second=await next.forward(await ask(next));
    assert.equal(second.fence.epoch,first.fence.epoch+1);assert.notEqual(second.fence.instance,first.fence.instance);
    assert.equal(second.expires,first.expires);assert.equal(second.usage.turns,1);
    const current=await capture(next,second), before=get();
    const stalePoll=await old.exchange(requests[i].request);
    assert.equal(stalePoll.status,400);assert.deepEqual(stalePoll.body,{error:'stale_attempt'});
    const fresh=await old.exchange({...requests[i].request,id:randomUUID()});
    assert.equal(fresh.status,200);assert.deepEqual(fresh.body,{result:{idle:true}});
    for(const req of [lost.sent['candidate.edited'],lost.sent['candidate.part'],lost.seal.request]){
      for(const id of [req.id,randomUUID()]){
        const r=await old.exchange({...req,id});assert.equal(r.status,400);assert.deepEqual(r.body,{error:'stale_attempt'});
      }
    }
    assert.deepEqual(get().context,before.context);
    const saved=await next.exchange(current.seal.request);
    assert.equal(saved.body.result?.kind,'sealed');
    next.send('reply',{seq:current.seal.seq,drop:true});
    const repeat=await next.read();assert.deepEqual(repeat.request,current.seal.request);
    const ok=await next.forward(repeat);assert.equal(ok.reference,saved.body.result.reference);
    const done=await next.read();assert.equal(done.code,0);assert.equal(done.result.reference,ok.reference);
    assert.equal(await tree(next,second),expected);assert.equal(ok.candidate_tree.value,expected);
    const final=get();assert.equal(final.status,'sealed');assert.equal(final.change_set.record.body.device,next.name);
    assert.equal(final.change_set.digest,ok.reference);
    assert.deepEqual(final.change_set.record.body.fence,second.fence);
    assert.equal(final.context.filter(x=>x.event.kind==='sealed').length,1);
    for(const [peer,grant] of [[old,first],[next,second]]){
      peer.send('verified',{instance:grant.fence.instance});
      assert.deepEqual(await peer.read(),{kind:'verified',instance:grant.fence.instance});
    }
    console.log('PASS: candidate dual claim, natural handoff, rejected stale edit/part/seal, one receipt',ready[i].platform,first.fence.epoch,'->',ready[1-i].platform,second.fence.epoch,ok.reference);
    return {tree:expected,reference:ok.reference};
  } catch(e) {
    failure=e;
    console.error('candidate peer failure',e.code||e.name,e.stack?.match(/candidate-peer\.cjs:\d+/)?.[0]);
    throw Error('candidate peer verification failed');
  } finally {
    const stopped=await Promise.allSettled(peers.map(p=>p.stop()));
    delete process.env.CLADE_TEST_AGENT;
    if(stopped.some(s=>s.status!=='fulfilled')){
      if(!failure)throw Error('candidate peer cleanup failed');
      console.error('candidate peer cleanup also failed');
    }
  }
};
