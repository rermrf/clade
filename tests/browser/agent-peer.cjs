// Same protocol for the local rehearsal and separately authorized B0 pair.
// Only the catalog sample and per-run disposable credentials cross the relay.
const {Peer,selection,checkPair}=require('./handoff.cjs');
const {randomUUID}=require('node:crypto');
const {setTimeout:sleep}=require('node:timers/promises');
const assert=require('node:assert/strict');
const path=require('node:path');
async function drop(peer,p){
  peer.send('reply',{seq:p.seq,drop:true,confirmDrop:true});
  assert.deepEqual(await peer.read(),{kind:'dropped',seq:p.seq});
}
async function inspect(peer,grant,{observation,testContainer}){
  peer.send('candidate-tree');
  const tree=await peer.read();
  assert.equal(tree.instance,grant.fence.instance);
  assert.equal(tree.base,grant.editor.base.value);
  assert.deepEqual(tree.proof,{log_ref:observation.log_ref,log_sha256:observation.log_sha256});
  assert.equal(tree.testContainer,testContainer);
  return tree.tree;
}
async function release(peer,{fence:{instance}}){
  peer.send('verified',{instance});
  assert.deepEqual(await peer.read(),{kind:'verified',instance});
}
function checkUsage(actual,expected){
  for(const [k,v] of Object.entries(expected))assert.equal(actual[k]??0,v,k);
}
module.exports=async({url,a,b,poll,agent,get,backup})=>{
 const alias=selection(process.argv.slice(2)),dual=typeof alias==='object';
 assert.ok(dual||alias===undefined);
 process.env.CLADE_TEST_AGENT=path.join(path.dirname(process.env.CLADE_EXEC),process.platform==='win32'?'clade-agentd.exe':'clade-agentd');
 const peers=[];
 const ask=async peer=>{
   peer.send('edit',{model_image:poll.model_image,test_image:poll.test_image,native:'sha1',processors:poll.processors,agent});
   const p=await peer.read();
   assert.deepEqual(p.request.command,poll);
   return p;
 };
 const allContainers=new Set();
 const capture=async(peer,grant,prior={})=>{
   let observation,reply,lookup=false,thread,previous,review;
   const calls=new Set();
   let phase='init',live,testContainer;
   const usage={turns:0,tokens:0,reads:0,bytes:0,tests:0,actions:0,searches:0,output_reserved:0,...prior};
   function pieces(parts){
     assert.ok(parts.length);
     for(const part of parts){usage.reads++;usage.bytes+=Buffer.byteLength(part.text);}
   }
   pieces(grant.parts);
   checkUsage(grant.usage,usage);
   function finish(key){
     assert.equal(key,phase);assert.ok(live);
     assert.ok(!allContainers.has(live));allContainers.add(live);
     phase=live=undefined;
   }
   for(let i=0;i<70;i++){
     const p=await peer.read();assert.equal(p.kind,'request');
     const {command:c,schema}=p.request;
     assert.equal(schema,'clade.device.v3');assert.deepEqual(c.fence,grant.fence);
     if(p.live){
       assert.ok(phase);assert.equal(c.op,'heartbeat');
       assert.equal(p.live.instance,grant.fence.instance);
       assert.equal(p.live.image,'sha256:'+(phase.startsWith('test:')?poll.test_image:poll.model_image));
       if(live)assert.equal(live,p.live.id);
       live=p.live.id;
     }
     if(c.op==='candidate.seal'){
       assert.ok(lookup&&review&&observation&&reply);
       assert.equal(observation.reason,'pass');
       assert.equal(calls.size,4);
       assert.ok(!phase&&testContainer);
       checkUsage(previous.usage,usage);
       return {seal:p,reply,thread,review,observation,previous,testContainer,usage};
     }
     if(c.op==='test.observed'){
       observation=c.observation;testContainer=live;
       finish('test:'+observation.invocation);
     }
     if(c.step?.kind==='open')finish('init');
     if(c.step?.kind==='reply'){
       finish(c.step.response.call_id);
       if(c.step.response.result.action==='apply')usage.actions++;
     }
     if(c.step?.kind==='reply'&&!reply){
       reply=p.request;
       const consumed=(await peer.exchange(reply)).body.result;
       assert.equal(consumed.kind,'consumed');checkUsage(consumed.usage,usage);
       await drop(peer,p);
       const retry=await peer.read();assert.deepEqual(retry.request,reply);
       await drop(peer,retry);
       continue;
     }
     const event=await peer.forward(p);
     if(c.op==='context.read'){pieces(event.parts);usage.actions++;}
     if(c.op==='candidate.edited')usage.actions++;
     if(c.op==='test.request'){usage.tests++;usage.actions++;}
     if(c.op==='test.running'){assert.ok(!phase);phase='test:'+c.invocation;}
     if(c.step?.kind==='lookup'){
       assert.equal(event.pending,false);
       assert.equal(event.turn,reply.command.step.response.turn);
       lookup=true;
     }
     if(c.step?.kind==='open')thread=event.thread;
     if(c.step?.kind==='request'){
       assert.equal(event.thread,thread);assert.ok(!calls.has(event.call_id));
       calls.add(event.call_id);
       assert.ok(!phase);phase=event.call_id;
       const bytes=Buffer.byteLength(event.parts[0].text);
       assert.equal(bytes,event.wire_bytes);
       usage.turns++;usage.tokens+=bytes;usage.bytes+=bytes;usage.actions++;usage.output_reserved+=16384;
       if(event.review?.identity)usage.reads++;
       if(event.review?.identity)review=event.review.review;
       if(calls.size===2){
         const command={op:'agent.step',fence:c.fence,step:{kind:'lookup',call_id:event.call_id}};
         const pending=(await peer.exchange({id:randomUUID(),schema,command})).body.result;
         assert.ok(pending.pending);assert.equal(pending.turn,null);assert.equal(pending.consumed,null);
       }
     }
     if(c.step?.response?.result.action==='confirm'){
       assert.equal(c.step.response.result.review,review);
       assert.equal(event.manifest.state.phase,'frozen');
       const posted=await peer.exchange({...p.request,id:randomUUID()});
       assert.equal(posted.body.error,'invalid_transition');
     }
     checkUsage(event.usage,usage);previous=event;
   }
   throw Error('agent frame limit');
 };
 let primary;
 try{
   peers.push(new Peer('reader-a',undefined,true),new Peer('reader-b',alias,true));
   const ready=await Promise.all(peers.map(p=>p.read()));
   checkPair(...ready,dual,dual);
   if(!dual)assert.equal(ready[0].engine,ready[1].engine);
   peers.forEach((p,i)=>{p.url=url;p.token=[a,b][i];});
   const polls=await Promise.all(peers.map(ask));
   const grants=await Promise.all(peers.map((p,i)=>p.forward(polls[i])));
   const i=grants.findIndex(r=>r.kind==='leased');assert.notEqual(i,-1);
   const old=peers[i],next=peers[1-i],first=grants[i];
   assert.equal(grants[1-i].idle,true);assert.equal((await next.read()).result.idle,true);
   const lost=await capture(old,first);
   await drop(old,lost.seal);
   const retry=await old.read();assert.deepEqual(retry.request,lost.seal.request);await drop(old,retry);
   assert.equal((await old.read()).result.error,'transport_error');
   const tree=await inspect(old,first,lost);
   const before=get();assert.equal(before.status,'collecting');
   assert.ok(lost.previous.remaining_ms>0&&lost.previous.remaining_ms<=30000);
   await sleep(lost.previous.remaining_ms+200);assert.equal(get().status,'expired');
   assert.equal((await old.exchange({...lost.seal.request,id:randomUUID()})).body.error,'lease_expired');
   assert.deepEqual(get().context,before.context);
   const second=await next.forward(await ask(next));
   assert.equal(second.fence.epoch,first.fence.epoch+1);assert.notEqual(second.fence.instance,first.fence.instance);
   assert.equal(second.expires,first.expires);assert.equal(second.usage.turns,4);assert.equal(second.usage.tests,1);
   const current=await capture(next,second,lost.usage);
   assert.equal(allContainers.size,12);
   assert.notEqual(lost.thread,current.thread);assert.notEqual(lost.review,current.review);
   assert.notEqual(lost.observation.invocation,current.observation.invocation);
   assert.notEqual(lost.observation.draft_or_commit,current.observation.draft_or_commit);
   for(const req of [lost.reply,lost.seal.request]){
     for(const id of [req.id,randomUUID()])assert.equal((await old.exchange({...req,id})).body.error,'stale_attempt');
   }
   const saved=(await next.exchange(current.seal.request)).body.result;
   assert.equal(saved.kind,'sealed');
   await drop(next,current.seal);
   const again=await next.read();assert.deepEqual(again.request,current.seal.request);
   const ok=await next.forward(again);
   assert.equal(ok.reference,saved.reference);assert.equal(ok.usage.turns,8);assert.equal(ok.usage.tests,2);
   for(const key of ['schema','kind','reference','candidate_tree','diff_digest','development','fence','usage','expires','deadline']){
     assert.ok(Object.hasOwn(ok,key));assert.deepEqual(ok[key],saved[key]);
   }
   checkUsage(ok.usage,current.usage);
   const done=await next.read(),final=get();
   assert.equal(done.code,0);assert.equal(done.result.reference,ok.reference);
   assert.equal(done.result.diff,ok.diff_digest);assert.deepEqual(done.result.tree,ok.candidate_tree);
   assert.equal(done.result.instance,second.fence.instance);
   assert.equal(final.status,'sealed');assert.equal(final.change_set.digest,ok.reference);
   const body=final.change_set.record.body;
   assert.equal(body.diff_digest,ok.diff_digest);assert.deepEqual(body.candidate_tree,ok.candidate_tree);
   assert.deepEqual(body.fence,second.fence);assert.deepEqual(ok.fence,second.fence);
   assert.equal(ok.development,second.development);assert.equal(ok.expires,second.expires);
   await backup(ok.reference);
   assert.equal(await inspect(next,second,current),tree);assert.equal(ok.candidate_tree.value,tree);
   assert.equal(get().context.filter(r=>r.event.kind==='sealed').length,1);
   await Promise.all([release(old,first),release(next,second)]);
   console.log('PASS: 12 distinct containers, receipts and metering',JSON.stringify([lost.usage,second.usage,ok.usage]),ok.diff_digest);
   console.log('PASS: G3 agent handoff',dual?'docker-peer':'local-rehearsal',ok.reference,tree);
   return ok;
 }catch(error){
   primary=error;
   throw error;
 }finally{
   delete process.env.CLADE_TEST_AGENT;
   const results=await Promise.allSettled(peers.map(p=>p.stop()));
   if(results.some(r=>r.status==='rejected')){
     if(primary)console.error('G3 peer cleanup also failed');
     else throw Error('peer cleanup');
   }
 }
};
