// V10 and G1 acceptance. Only synthetic device frames go through the M4 relay.
const {Peer,checkPair,selection}=require('./handoff.cjs');
const {setTimeout:sleep}=require('node:timers/promises');
const {randomUUID,createHash}=require('node:crypto');
const assert=require('node:assert/strict');
function mode(args,native){
  const alias=selection(args);
  if(native!==undefined)assert.ok(native==='sha1'||native==='sha256');
  // Legacy v2 has only the dual-engine entry. Never fall back to local.
  const dual=typeof alias==='object';
  assert.ok(dual || (native && alias===undefined));
  return {alias,dual,schema:native?'clade.device.v3':'clade.device.v2'};
}
function verifyTree(v,grant,native){
  const format=native||'sha256';
  const oid=format==='sha1'?/^[a-f0-9]{40}$/:/^[a-f0-9]{64}$/;
  assert.equal(v.kind,'candidate-tree');assert.equal(v.instance,grant.fence.instance);
  assert.equal(v.format,native);
  for(const [key,value] of [['base',v.base],['base_tree',v.initial]]){
    assert.match(value,oid);assert.deepEqual(grant.editor[key],{algorithm:format,value});
  }
  assert.match(v.tree,oid);assert.doesNotMatch(v.tree,/^0+$/);assert.notEqual(v.tree,v.initial);
  return v.tree;
}
async function cut(peer,packet){
  peer.send('reply',{seq:packet.seq,drop:true,confirmDrop:true});
  // If a timed-out request has already been retried, the next frame isn't an ACK.
  const result=await peer.read();
  assert.equal(result.kind,'dropped');assert.equal(result.seq,packet.seq);
}
module.exports=async({url,a,b,get,poll,daemon,native,processed=false})=>{
  const {alias,dual,schema}=mode(process.argv.slice(2),native);
  if(processed)assert.ok(dual && native==='sha1' && poll.op==='processor.poll');
  const format=native||'sha256';
  const other=native?'clade.device.v2':'clade.device.v3';
  assert.match(url,/^http:\/\/localhost:\d+$/);
  process.env.CLADE_TEST_AGENT=daemon;
  const peers=[];let failure;
  const ask=async peer=>{
    peer.send('edit',{model_image:poll.model_image,test_image:poll.test_image,native,processors:poll.processors});
    const p=await peer.read();assert.equal(p.kind,'request');
    assert.equal(p.request.schema,schema);assert.deepEqual(p.request.command,poll);
    return p;
  };
  async function capture(peer,grant,interrupt=false){
    assert.equal(grant.schema,schema);
    if(native){
      assert.equal(grant.editor.snapshot.schema,2);
      assert.equal(grant.editor.snapshot.format,native);
      assert.deepEqual(grant.editor.snapshot.base,grant.editor.base);
      assert.deepEqual(grant.editor.snapshot.base_tree,grant.editor.base_tree);
    }else assert.equal(grant.editor.snapshot,undefined);
    const sent={},containers=new Map();let remaining=grant.remaining_ms,usage;
    for(let n=0;n<32;n++){
      const p=await peer.read();
      if(p.kind==='exit')throw Error('candidate runner stopped: '+p.result?.error);
      const {op,fence,execution}=p.request.command;
      assert.deepEqual(fence,grant.fence);assert.equal(p.request.schema,schema);
      if(p.live){
        assert.equal(op,'heartbeat');assert.equal(p.live.instance,grant.fence.instance);
        assert.match(p.live.id,/^[a-f0-9]{64}$/);
        const role=sent['candidate.edited']?'test':'model';
        assert.equal(p.live.image,'sha256:'+poll[role+'_image']);
        if(containers.has(role))assert.equal(containers.get(role),p.live.id);
        containers.set(role,p.live.id);
      }
      if(processed && op==='test.observed'){
        const {observation}=p.request.command;
        assert.equal(observation.exit,0);assert.equal(observation.reason,'pass');
        assert.equal(observation.invocation,sent['test.running'].command.invocation);
        assert.equal(observation.processor.image_digest,poll.test_image);
        assert.equal(containers.size,2);
        if(interrupt)return {sent,remaining,usage,seal:p,containers:[...containers.values()]};
      }
      if(op==='candidate.seal'){
        assert.equal(containers.size,2);assert.notEqual(containers.get('model'),containers.get('test'));
        assert.ok(sent['candidate.edited'] && sent['candidate.part']);
        const wrong=await peer.exchange({...p.request,id:randomUUID(),schema:other});
        assert.equal(wrong.status,400);assert.deepEqual(wrong.body,{error:'capability_mismatch'});
        return {sent,remaining,seal:p,containers:[...containers.values()]};
      }
      if(op==='candidate.begin'){
        assert.equal(execution.exit,0);assert.equal(execution.files.length,2);
      }
      assert.notEqual(op,'candidate.failed');
      if(native && op==='context.turn'){
        assert.doesNotMatch(p.request.command.wire,/UNREAD-CONTENT|\.gitignore/);
        if(processed){
          assert.doesNotMatch(p.request.command.wire,/PRIVATE-COMPILE|MODEL-UNREQUESTED|suite\.rs/);
          assert.match(p.request.command.wire,/READ-ME/);
        }
      }
      sent[op]=p.request;
      const event=await peer.forward(p);
      remaining=event.remaining_ms;usage=event.usage;
    }
    throw Error('candidate peer frame budget');
  }
  async function tree(peer,grant,observation){
    peer.send('candidate-tree');const v=await peer.read();
    if(processed){
      const key=createHash('sha256').update(observation.invocation).digest('hex');
      assert.equal(observation.log_ref,key);
      assert.deepEqual(v.proof,{log_ref:key,log_sha256:observation.log_sha256});
    }
    return verifyTree(v,grant,native);
  }
  try {
    peers.push(new Peer('reader-a',undefined,true));peers.push(new Peer('reader-b',alias,true));
    const ready=await Promise.all(peers.map(p=>p.read()));checkPair(...ready,dual,dual);
    if(!dual){
      assert.match(ready[0].engine,/^[a-f0-9]{64}$/);
      assert.equal(ready[0].engine,ready[1].engine);
      assert.equal(ready[0].host,ready[1].host);
    }
    peers.forEach((p,i)=>{p.url=url;p.token=[a,b][i];});
    // Probe before any correct claim, not while the order is already busy.
    const wrong=await peers[0].exchange({schema:other,id:randomUUID(),command:poll});
    assert.equal(wrong.status,200);assert.deepEqual(wrong.body,{result:{idle:true}});
    const requests=await Promise.all(peers.map(ask));
    const grants=await Promise.all(peers.map((p,i)=>p.forward(requests[i])));
    const i=grants.findIndex(v=>v.kind==='leased');assert.notEqual(i,-1);
    const old=peers[i],next=peers[1-i],first=grants[i];
    assert.equal(grants[1-i].idle,true);assert.equal((await next.read()).result.idle,true);
    // For G2 cut both attempts before forwarding the first observation.
    // The server must close the running reservation exactly once on reclaim.
    const lost=await capture(old,first,processed);
    await cut(old,lost.seal);
    const retry=await old.read();assert.deepEqual(retry.request,lost.seal.request);
    await cut(old,retry);
    const exit=await old.read();assert.equal(exit.code,2);assert.equal(exit.result.error,'transport_error');
    const expected=await tree(old,first,lost.seal.request.command.observation);assert.equal(get().status,processed?'context_ready':'collecting');
    assert.ok(lost.remaining>0 && lost.remaining<=30000);await sleep(lost.remaining+200);
    assert.equal(get().status,'expired');
    const second=await next.forward(await ask(next));
    assert.equal(second.fence.epoch,first.fence.epoch+1);assert.notEqual(second.fence.instance,first.fence.instance);
    assert.equal(second.expires,first.expires);assert.equal(second.usage.turns,1);
    assert.equal(second.development,first.development);assert.deepEqual(second.editor,first.editor);
    if(processed){
      assert.equal(second.usage.tests,1);assert.equal(second.usage.output_reserved,16384);
      assert.equal(lost.usage.actions,4);assert.equal(lost.usage.tokens,Buffer.byteLength(lost.sent['context.turn'].command.wire));
      assert.equal(lost.usage.bytes,first.usage.bytes+7);
      assert.equal(second.usage.bytes,lost.usage.bytes+first.usage.bytes);
      for(const key of ['tokens','actions'])assert.equal(second.usage[key],lost.usage[key]);
      const interrupted=get().context.map(c=>c.event).filter(e=>e.kind==='test_interrupted');
      assert.equal(interrupted.length,1);assert.equal(interrupted[0].reason,'expired');
      assert.equal(interrupted[0].invocation,lost.seal.request.command.observation.invocation);
    }
    const current=await capture(next,second), before=get();
    assert.equal(new Set([...lost.containers,...current.containers]).size,4);
    const seal=current.seal.request;
    const mixed=await next.exchange({...seal,id:randomUUID(),command:{...seal.command,
      fence:{...second.fence,instance:first.fence.instance}}});
    assert.equal(mixed.status,400);assert.deepEqual(mixed.body,{error:'stale_attempt'});
    const stalePoll=await old.exchange(requests[i].request);
    assert.equal(stalePoll.status,400);assert.deepEqual(stalePoll.body,{error:'stale_attempt'});
    const fresh=await old.exchange({...requests[i].request,id:randomUUID()});
    assert.equal(fresh.status,200);assert.deepEqual(fresh.body,{result:{idle:true}});
    const late=processed?['context.read','test.request','test.running']:['candidate.part'];
    for(const req of [lost.sent['candidate.edited'],...late.map(op=>lost.sent[op]),lost.seal.request]){
      for(const id of [req.id,randomUUID()]){
        const r=await old.exchange({...req,id});assert.equal(r.status,400);assert.deepEqual(r.body,{error:'stale_attempt'});
      }
    }
    assert.deepEqual(get().context,before.context);
    const saved=await next.exchange(current.seal.request);
    assert.equal(saved.status,200);assert.equal(saved.body.result?.kind,'sealed');
    await cut(next,current.seal);
    const repeat=await next.read();assert.deepEqual(repeat.request,current.seal.request);
    const ok=await next.forward(repeat);
    for(const field of ['schema','kind','reference','candidate_tree','diff_digest','development','fence','usage','expires']){
      assert.ok(Object.hasOwn(ok,field));assert.deepEqual(ok[field],saved.body.result[field]);
    }
    assert.match(ok.reference,/^[a-f0-9]{64}$/);assert.match(ok.diff_digest,/^[a-f0-9]{64}$/);
    assert.equal(ok.schema,schema);assert.deepEqual(ok.candidate_tree,{algorithm:format,value:expected});
    const done=await next.read();assert.equal(done.code,0);assert.equal(done.result.reference,ok.reference);
    assert.equal(await tree(next,second,current.sent['test.observed']?.command.observation),expected);assert.equal(ok.candidate_tree.value,expected);
    const final=get();assert.equal(final.status,'sealed');assert.equal(final.change_set.record.body.device,next.name);
    assert.equal(final.change_set.digest,ok.reference);
    assert.equal(final.change_set.record.schema,native?2:1);
    assert.deepEqual(final.change_set.record.body.baseline,second.editor.snapshot);
    assert.deepEqual(done.result.tree,ok.candidate_tree);assert.equal(done.result.diff,ok.diff_digest);
    assert.equal(done.result.instance,second.fence.instance);assert.equal(done.result.status,'sealed');
    assert.deepEqual(final.change_set.record.body.fence,second.fence);
    assert.equal(final.context.filter(x=>x.event.kind==='sealed').length,1);
    if(processed){
      assert.equal(ok.usage.tests,2);assert.equal(ok.usage.output_reserved,32768);
      assert.equal(ok.usage.bytes,second.usage.bytes+7);assert.equal(ok.usage.actions,lost.usage.actions+4);
      assert.equal(ok.usage.tokens,lost.usage.tokens+Buffer.byteLength(current.sent['context.turn'].command.wire));
      assert.equal(ok.usage.turns,2);assert.equal(ok.usage.reads,2*(first.usage.reads+1));
      assert.deepEqual(final.context.map(c=>c.event.kind).filter(k=>k.startsWith('test_')),
        ['test_reserved','test_running','test_interrupted','test_reserved','test_running','test_observed']);
    }
    for(const [peer,grant] of [[old,first],[next,second]]){
      peer.send('verified',{instance:grant.fence.instance});
      assert.deepEqual(await peer.read(),{kind:'verified',instance:grant.fence.instance});
    }
    const evidence={mode:dual?'docker-peer':'local-rehearsal',schema,format,first:old.name,second:next.name,
      platforms:[ready[i].platform,ready[1-i].platform],epochs:[first.fence.epoch,second.fence.epoch],reference:ok.reference};
    console.log('PASS: live editor/test on both peers',format,lost.containers,current.containers);
    console.log('PASS: candidate handoff, cross-version rejection, stale fences, one seal',JSON.stringify(evidence));
    return {tree:expected,reference:ok.reference,receipt:done.result,base:first.editor.base.value};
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
module.exports.cut=cut;
module.exports.mode=mode;
module.exports.verifyTree=verifyTree;
