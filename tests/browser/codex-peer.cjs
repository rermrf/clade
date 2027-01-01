// Disposable B0 peers. Stop after the first verified test, before another
// reservation. A fresh attempt must start from B with the original balance.
const {Peer,selection,checkPair}=require('./handoff.cjs');
const {randomUUID,createHash}=require('node:crypto'),assert=require('node:assert/strict');
const {setTimeout:sleep}=require('node:timers/promises'),path=require('node:path');
const sha=value=>createHash('sha256').update(value).digest('hex');
const ordered=o=>JSON.stringify(o,(_,v)=>v&&typeof v==='object'&&!Array.isArray(v)?
  Object.fromEntries(Object.keys(v).sort().map(k=>[k,v[k]])):v);

// Recount from delivered bytes and actions, never from the next grant's counters.
function account(grant,prior){
  const usage={turns:0,tokens:0,bytes:0,reads:0,actions:0,searches:0,tests:0,output_reserved:0,...prior};
  const pieces=parts=>{
    assert.ok(parts.length);
    usage.reads+=parts.length;
    for(const p of parts)usage.bytes+=Buffer.byteLength(p.text);
  };
  const check=event=>{
    for(const [k,v] of Object.entries(usage))assert.equal(event.usage[k]??0,v,k);
    assert.deepEqual(event.fence,grant.fence);
    assert.equal(event.development,grant.development);
  };
  pieces(grant.parts);
  check(grant);
  return {usage,check,pieces};
}

// Independently strip the local envelope and bind the signed final POST to
// the exact frame. The offline peer also hashes the bytes on its own socket.
function checkPost(raw,wire,step,sent){
  assert.equal(raw.input[2].content[0].text,wire);
  assert.deepEqual(raw.tools,[]);
  const body=ordered({model:raw.model,stream:true,input:raw.input.map(({id,...msg})=>msg),
    tools:[],tool_choice:'none',parallel_tool_calls:false,store:false,text:raw.text,max_output_tokens:4096});
  assert.equal(sent.reserved_output,4096);
  assert.equal(sent.raw_sha256,sha(step.raw));
  assert.equal(sent.wire_sha256,sha(wire));
  assert.equal(sent.body_sha256,sha(body));
  assert.equal(sent.input_bytes,Buffer.byteLength(body));
  const {fact,text}=sent.parts[0].receipt;
  assert.equal(fact.source,'synthetic');assert.equal(fact.fee_micros,0);
  assert.equal(fact.reply_sha256,sha(text));assert.equal(fact.output_bytes,Buffer.byteLength(text));
  for(const [key,value] of Object.entries({call_id:step.call_id,physical_thread:step.thread,
    physical_turn:step.turn,process:step.process,body_sha256:sha(body),input_bytes:Buffer.byteLength(body)})){
    assert.equal(sent[key],value,key);assert.equal(fact[key],value,key);
  }
  return fact;
}
function verifyChain(events,records){
  for(const kind of ['agent_requested','codex_sent','codex_observed','consumed']){
    assert.deepEqual(events.filter(e=>e.kind===kind).map(e=>e.call_id),[...records.keys()]);
  }
  for(const [id,r] of records){
    const chain=events.filter(e=>e.call_id===id&&e.kind!=='agent_lookup');
    assert.deepEqual(chain.map(e=>e.kind),['agent_requested','codex_sent','codex_observed','consumed']);
    for(const e of chain)assert.deepEqual(e.fence,r.fence);
    const [req,sent,observed,consumed]=chain,m=consumed.manifest;
    assert.equal(req.wire_sha256,r.wire);assert.equal(req.thread,r.thread);
    assert.equal(sent.wire_sha256,r.wire);assert.equal(sent.body_sha256,r.fact.body_sha256);
    assert.deepEqual(observed.fact,r.fact);assert.deepEqual(m.provider,r.fact);
    assert.equal(observed.dispatch,m.dispatch);assert.equal(m.call_id,id);
    assert.equal(m.thread_ref,r.thread);assert.equal(m.turn,r.fact.physical_turn);
    assert.equal(m.wire_sha256,r.wire);assert.equal(consumed.consumed,r.consumed);
  }
  for(const k of ['physical_thread','physical_turn','process']){
    assert.equal(new Set([...records.values()].map(r=>r.fact[k])).size,6);
  }
}
async function drop(peer,p){
  peer.send('reply',{seq:p.seq,drop:true,confirmDrop:true});
  assert.deepEqual(await peer.read(),{kind:'dropped',seq:p.seq});
}
async function inspect(peer,grant,o,testContainer){
  peer.send('candidate-tree');
  const tree=await peer.read();
  assert.equal(tree.instance,grant.fence.instance);
  assert.equal(tree.base,grant.editor.base.value);
  assert.deepEqual(tree.proof,{log_ref:o.log_ref,log_sha256:o.log_sha256});
  assert.equal(tree.testContainer,testContainer);
  return tree.tree;
}
module.exports=async({withoutPermit,url,a,b,poll,agent,get,checkpoint})=>{
  const alias=selection(process.argv.slice(2)),dual=typeof alias==='object';
  assert.ok(dual||alias===undefined);
  process.env.CLADE_TEST_AGENT=path.join(path.dirname(process.env.CLADE_EXEC),process.platform==='win32'?'clade-agentd.exe':'clade-agentd');
  const peers=[],seen=new Set(),records=new Map();
  function prepare(peer,barrier){
    peer.send('edit',{model_image:poll.model_image,test_image:poll.test_image,native:'sha1',processors:poll.processors,agent,barrier});
  }
  async function ask(peer){
    const p=await peer.read();assert.deepEqual(p.request.command,poll);
    return p;
  }
  async function capture(peer,grant,lost,prior){
    let last,observation,review,reply,lookup=false,thread,wire,active,container,testContainer,invocation;
    let previous=grant.scope_digest,round=0;
    const {usage,pieces,check}=account(grant,prior);
    function finish(id){
      assert.equal(active,id);assert.ok(container&&!seen.has(container));
      seen.add(container);active=container=undefined;
    }
    function consumed(event,step){
      const m=event.manifest,r=records.get(step.call_id);
      assert.equal(event.kind,'consumed');assert.equal(m.previous,previous);
      assert.equal(m.round,round);assert.equal(m.thread_ref,thread);
      assert.deepEqual(m.provider,r.fact);assert.equal(m.turn,r.fact.physical_turn);
      assert.equal(sha(step.wire),r.wire);
      assert.equal(m.provider.reply_sha256,sha(step.receipt.text));
      const action=JSON.parse(step.receipt.text).decision;
      if(action.action==='apply')usage.actions++;
      if(action.action==='confirm'){
        assert.equal(action.review,review.review);assert.equal(m.state.phase,'frozen');
        assert.deepEqual(m.state.identity,review.identity);
      }
      check(event);check(m);
      previous=r.consumed=event.consumed;
      finish(step.call_id);
    }
    for(let i=0;i<65;i++){
      const p=await peer.read();assert.equal(p.kind,'request',p.result?.error);
      const c=p.request.command;
      assert.deepEqual(c.fence,grant.fence);
      assert.equal(p.request.schema,'clade.device.v3');
      if(p.live){
        assert.ok(active);assert.equal(c.op,'heartbeat');
        assert.equal(p.live.instance,grant.fence.instance);
        const test=active===invocation;
        assert.equal(p.live.image,'sha256:'+(test?poll.test_image:poll.model_image));
        assert.equal(p.live.checkout,test);
        if(container)assert.equal(p.live.id,container);
        container=p.live.id;
      }
      if(lost&&observation){
        assert.equal(c.op,'heartbeat');
        await drop(peer,p);
        const retry=await peer.read();assert.deepEqual(retry.request,p.request);await drop(peer,retry);
        assert.equal((await peer.read()).result.error,'transport_error');
        assert.equal(last.usage.turns,2);assert.equal(last.usage.tests,1);
        assert.ok(lookup&&!active&&testContainer);assert.equal(round,2);
        return {last,late:p.request,reply,thread,observation,usage,tree:await inspect(peer,grant,observation,testContainer)};
      }
      if(c.step?.kind==='dispatch'){
        assert.equal(active,c.step.call_id);
        assert.equal(c.step.process,container);assert.ok(!seen.has(container));
        const fail=async patch=>(await peer.exchange({...p.request,id:randomUUID(),command:{...c,step:{...c.step,...patch}}})).body.error;
        // A valid capture must lose its send permission while approval is absent.
        if(lost&&!reply)await withoutPermit(async()=>{
          assert.equal(await fail({}),'model_capability_denied');
          assert.ok(!get().context.some(x=>x.event.kind==='codex_sent'));
        });
        const raw=JSON.parse(c.step.raw);
        for(const mutation of [{tools:[{}]},{model:'wrong'},{input:[...raw.input,raw.input[0]]},{max_output_tokens:9000}]){
          assert.equal(await fail({raw:JSON.stringify({...raw,...mutation})}),'unsafe_request');
        }
        last=await peer.forward(p);
        assert.equal(last.kind,'codex_sent');
        const fact=checkPost(raw,wire,c.step,last);
        records.get(active).fact=fact;
        const extra=fact.input_bytes-Buffer.byteLength(wire);
        assert.ok(extra>0);usage.actions++;usage.bytes+=extra;usage.tokens+=extra;
        check(last);
        const replay=(await peer.exchange(p.request)).body.result;
        check(replay);assert.equal(replay.parts,undefined);assert.equal(replay.body_sha256,last.body_sha256);
        assert.equal(await fail({}),'call_conflict');
        continue;
      }
      if(c.step?.kind==='complete'&&!reply){
        reply=p.request;
        const fake={...c.step,terminal:'0'.repeat(64)};
        assert.equal((await peer.exchange({...reply,id:randomUUID(),command:{...c,step:fake}})).body.error,'invalid_receipt');
        for(const mutation of [{text:'{}'},{tag:'0'.repeat(64)}]){
          const wrong={...c.step,receipt:{...c.step.receipt,...mutation}};
          const rejected=await peer.exchange({...reply,id:randomUUID(),command:{...c,step:wrong}});
          assert.equal(rejected.body.error,'invalid_receipt');
        }
        consumed((await peer.exchange(reply)).body.result,c.step);
        await drop(peer,p);
        const retry=await peer.read();assert.deepEqual(retry.request,reply);await drop(peer,retry);
        continue;
      }
      if(c.op==='candidate.seal'){
        assert.ok(!lost&&lookup&&review&&observation);
        const saved=(await peer.exchange(p.request)).body.result;
        await drop(peer,p);
        const retry=await peer.read();assert.deepEqual(retry.request,p.request);
        const ok=await peer.forward(retry);
        assert.equal(ok.reference,saved.reference);assert.equal(ok.usage.turns,6);assert.equal(ok.usage.tests,2);
        for(const key of ['schema','kind','reference','candidate_tree','diff_digest','development','fence','usage','expires','deadline']){
          assert.ok(Object.hasOwn(ok,key));assert.deepEqual(ok[key],saved[key]);
        }
        assert.ok(!active&&testContainer);assert.equal(round,4);check(ok);
        assert.equal(ok.kind,'sealed');assert.equal(ok.expires,grant.expires);
        assert.deepEqual(review.identity.tree,ok.candidate_tree);
        assert.equal(review.identity.diff,ok.diff_digest);
        const done=await peer.read();
        assert.equal(done.code,0);assert.equal(done.result.reference,ok.reference);
        assert.equal(done.result.instance,grant.fence.instance);
        assert.equal(done.result.diff,ok.diff_digest);assert.deepEqual(done.result.tree,ok.candidate_tree);
        return {last:ok,thread,observation,tree:await inspect(peer,grant,observation,testContainer)};
      }
      if(c.op==='test.observed'){
        const wrong=await peer.exchange({...p.request,id:randomUUID(),command:{...c,witness:'0'.repeat(64)}});
        assert.equal(wrong.body.error,'invalid_receipt');
      }
      last=await peer.forward(p);
      if(c.op==='context.read'){pieces(last.parts);usage.actions++;}
      if(c.op==='candidate.edited')usage.actions++;
      if(c.op==='test.request'){usage.tests++;usage.actions++;invocation=last.invocation;}
      if(c.op==='test.running'){assert.ok(!active);assert.equal(c.invocation,invocation);active=invocation;}
      if(c.step?.kind==='open')thread=last.thread;
      if(c.step?.kind==='complete')consumed(last,c.step);
      if(c.step?.kind==='request'){
        assert.ok(!active&&!records.has(c.step.call_id));active=c.step.call_id;
        assert.equal(last.call_id,active);assert.equal(last.thread,thread);assert.equal(last.previous,previous);
        wire=last.parts[0].text;
        const frame=JSON.parse(wire),bytes=Buffer.byteLength(wire);
        assert.equal(last.wire_sha256,sha(wire));assert.equal(last.wire_bytes,bytes);
        assert.equal(frame.call_id,active);assert.equal(frame.thread,thread);assert.equal(frame.round,++round);
        records.set(active,{thread,fence:grant.fence,wire:sha(wire)});
        usage.turns++;usage.tokens+=bytes;usage.bytes+=bytes;usage.actions++;
        assert.deepEqual(frame.remaining,{turns:8-usage.turns,tests:3-usage.tests,output_bytes:4096});
        assert.deepEqual(last.reserved,{input:24576,output:4096,fee_micros:0});
        assert.equal(grant.budget.processor.output,16384);
        usage.output_reserved+=grant.budget.processor.output;
        for(const part of frame.selected){pieces([part]);usage.actions++;}
        if(last.review?.identity){
          review=last.review;usage.reads++;
          assert.deepEqual(frame.review,review);assert.equal(review.page,0);assert.equal(review.identity.pages,1);
          assert.equal(review.identity.draft,observation.draft_or_commit);
          assert.ok(frame.patch.length>0);assert.equal(sha(frame.patch),review.page_sha256);
          assert.equal(review.page_sha256,review.identity.patch);
        }
        const replay=(await peer.exchange(p.request)).body.result;
        check(replay);assert.equal(replay.parts,undefined);
        assert.equal(replay.wire_sha256,last.wire_sha256);
      }
      if(c.step?.kind==='lookup'){
        assert.equal(last.pending,false);assert.equal(last.consumed,previous);
        assert.deepEqual(last.provider,records.get(last.call_id).fact);lookup=true;
      }
      if(c.op==='test.observed'){
        observation=c.observation;assert.equal(observation.reason,'pass');
        assert.equal(observation.invocation,invocation);
        assert.equal(observation.log_ref,sha(invocation));testContainer=container;finish(invocation);
      }
      check(last);
    }
    throw Error('frame limit');
  }
  let primary;
  try{
    peers.push(new Peer('reader-a',undefined,true),new Peer('reader-b',alias,true));
    const ready=await Promise.all(peers.map(p=>p.read()));checkPair(...ready,dual,dual);
    if(!dual)assert.equal(ready[0].engine,ready[1].engine);
    peers.forEach((p,i)=>{p.url=url;p.token=[a,b][i];});
    peers.forEach(p=>prepare(p,true));
    for(const ack of await Promise.all(peers.map(p=>p.read())))assert.deepEqual(ack,{kind:'prepared'});
    peers.forEach(p=>p.send('start-codex'));
    // Forward each live request immediately, even when the other runner is slow
    // to start. Keep servicing the winner's heartbeats while the loser exits.
    let winner;
    await Promise.all(peers.map(async(peer,i)=>{
      const grant=await peer.forward(await ask(peer));
      if(grant.idle===true){
        assert.equal((await peer.read()).result.idle,true);
        return;
      }
      assert.equal(grant.kind,'leased');assert.equal(winner,undefined);
      winner={i,first:grant};
      winner.lost=await capture(peer,grant,true);
    }));
    assert.ok(winner);
    const {i,first,lost}=winner,old=peers[i],next=peers[1-i];
    assert.ok(lost.last.remaining_ms>0&&lost.last.remaining_ms<=30000);
    await sleep(lost.last.remaining_ms+250);
    assert.equal(get().status,'expired');
    assert.equal((await old.exchange({...lost.late,id:randomUUID()})).body.error,'lease_expired');
    prepare(next,false);
    const second=await next.forward(await ask(next));
    assert.equal(second.kind,'leased');assert.notEqual(second.fence.instance,first.fence.instance);
    assert.deepEqual(second.budget,first.budget);assert.equal(second.development,first.development);
    assert.equal(second.fence.epoch,first.fence.epoch+1);
    assert.equal(second.expires,first.expires);assert.equal(second.usage.turns,2);assert.equal(second.usage.tests,1);
    for(const req of [lost.late,lost.reply]){
      for(const id of [req.id,randomUUID()])assert.equal((await old.exchange({...req,id})).body.error,'stale_attempt');
    }
    const current=await capture(next,second,false,lost.usage);
    assert.notEqual(current.thread,lost.thread);
    assert.notEqual(current.observation.invocation,lost.observation.invocation);
    assert.notEqual(current.observation.draft_or_commit,lost.observation.draft_or_commit);
    assert.equal(current.tree,lost.tree);assert.equal(current.last.candidate_tree.value,current.tree);
    const end=get(),events=end.context.map(x=>x.event);
    assert.equal(end.status,'sealed');assert.equal(end.change_set.digest,current.last.reference);
    const body=end.change_set.record.body;
    assert.deepEqual(body.fence,second.fence);assert.deepEqual(body.candidate_tree,current.last.candidate_tree);
    assert.equal(body.diff_digest,current.last.diff_digest);
    assert.equal(records.size,6);verifyChain(events,records);
    assert.equal(seen.size,8);
    assert.equal(events.filter(e=>e.kind==='sealed').length,1);
    await checkpoint('agent-backup');
    await Promise.all(peers.map(async(p,j)=>{
      const instance=(j===i?first:second).fence.instance;
      p.send('verified',{instance});assert.deepEqual(await p.read(),{kind:'verified',instance});
    }));
    console.log('PASS: G5.5 verified roles, metering and Diff',ready[i].platform,ready[1-i].platform,
      JSON.stringify([lost.usage,second.usage,current.last.usage]),current.last.diff_digest);
    console.log('PASS: G5.5 handoff',dual?'docker-peer':'local-rehearsal',current.last.reference,current.tree,JSON.stringify(current.last.usage));
  }catch(e){
    primary=e;
    console.error('handoff failed',e.stack?.match(/codex-peer\.cjs:\d+/)?.[0],get().context.map(x=>x.event.kind).join(','));
    throw e;
  }finally{
    delete process.env.CLADE_TEST_AGENT;
    const done=await Promise.allSettled(peers.map(p=>p.stop()));
    if(done.some(r=>r.status==='rejected')){
      if(primary)console.error('G5.5 peer cleanup also failed');
      else throw Error('peer cleanup');
    }
  }
};
