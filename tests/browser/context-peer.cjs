// Isolated M4 overlay. No coordinator credential crosses the stdio relay.
const {Peer,selection,checkPair}=require('./handoff.cjs');
const assert=require('node:assert/strict');
const {setTimeout:sleep}=require('node:timers/promises');
const {randomUUID}=require('node:crypto');

module.exports=async({a,b,url,get,capability,daemon})=>{
  const alias=selection(process.argv.slice(2));
  assert.equal(typeof alias,'object');
  assert.match(url,/^http:\/\/localhost:\d+$/);
  process.env.CLADE_TEST_AGENT=daemon;
  const peers=[];
  try {
    const east=new Peer('reader-a',undefined,true);peers.push(east);
    const west=new Peer('reader-b',alias,true);peers.push(west);
    checkPair(...await Promise.all(peers.map(p=>p.read())),true,true);
    east.url=west.url=url;east.token=a;west.token=b;
    const command=async (peer,op)=>{
      for(let i=0;i<8;i++) {
        const packet=await peer.read();
        assert.equal(packet.kind,'request');
        const req=packet.request;
        assert.equal(req.schema,'clade.device.v2');
        if(op!=='poll')assert.deepEqual(req.command.fence,peer.fence);
        if(req.command.op==='heartbeat' && op!=='poll') {
          peer.remaining=(await peer.forward(packet)).remaining_ms;
          continue;
        }
        assert.equal(req.command.op,op);
        if(op==='poll')assert.deepEqual(req.command.capability,capability);
        return packet;
      }
      throw Error('heartbeat budget');
    };
    const rejected=async (peer,request,reason)=>{
      const reply=await peer.exchange(request);
      assert.equal(reply.status,400);assert.deepEqual(reply.body,{error:reason});
    };
    const lease=async peer=>{
      peer.send('context');
      const poll=await command(peer,'poll');
      const grant=await peer.forward(poll);
      assert.equal(grant.kind,'leased');peer.fence=grant.fence;peer.remaining=grant.remaining_ms;
      const search=await command(peer,'context.search');
      await peer.forward(search);
      const read=await command(peer,'context.read');
      const part=await peer.forward(read);
      assert.equal(part.kind,'issued');
      const replay=await peer.exchange(read.request);
      assert.equal(replay.body.result.reference.sha256,part.reference.sha256);
      assert.deepEqual(replay.body.result.usage,part.usage);
      const turn=await command(peer,'context.turn');
      const recorded=await peer.forward(turn);
      assert.equal(recorded.manifest.device,peer.name);
      assert.equal(recorded.manifest.previous,grant.scope_digest);
      assert.deepEqual(recorded.manifest.reads,[read.request.id]);
      return {grant,poll,read,turn,recorded,finish:await command(peer,'context.finish')};
    };
    const first=await lease(west);
    west.send('reply',{seq:first.finish.seq,drop:true});
    const retry=await command(west,'context.finish');
    assert.deepEqual(retry.request,first.finish.request);
    west.send('reply',{seq:retry.seq,drop:true});
    const dropped=await west.read();assert.equal(dropped.code,2);assert.equal(dropped.result.error,'transport_error');
    await rejected(east,first.read.request,'stale_attempt');
    // Remaining time came from the service's DB clock. Allow the full
    // interval even if transport or peer shutdown consumed part of it.
    const remaining=west.remaining;
    assert.ok(remaining>0 && remaining<=31000);
    await sleep(remaining+250);
    await rejected(west,first.read.request,'lease_expired');
    const next=await lease(east);
    assert.equal(next.grant.fence.epoch,first.grant.fence.epoch+1);
    assert.notEqual(next.grant.fence.instance,first.grant.fence.instance);
    assert.equal(next.grant.expires,first.grant.expires);
    assert.equal(next.grant.usage.tokens,first.recorded.usage.tokens);
    const before=get();
    for(const packet of [first.poll,first.read,first.turn,first.finish])await rejected(west,packet.request,'stale_attempt');
    await rejected(east,{...next.read.request,id:randomUUID(),command:{...next.read.request.command,source:{kind:'section',document:{id:'Outside',revision:1},sid:'s1'}}},'source_denied');
    assert.deepEqual(get().context,before.context);
    const committed=await east.exchange(next.finish.request);
    assert.equal(committed.body.result.kind,'context_ready');
    east.send('reply',{seq:next.finish.seq,drop:true});
    const finishRetry=await command(east,'context.finish');
    assert.deepEqual(finishRetry.request,next.finish.request);
    const ok=await east.forward(finishRetry);
    assert.equal(ok.consumed,committed.body.result.consumed);
    assert.equal((await east.read()).code,0);
    assert.equal((await east.exchange(next.finish.request)).body.result.consumed,next.recorded.consumed);
    const final=get();
    assert.equal(final.status,'context_ready');
    for(const kind of ['issued','consumed','context_ready'])assert.equal(final.context.filter(e=>e.event.kind===kind).length,kind==='context_ready'?1:2);
    console.log('PASS: clade.device.v2 distinct engines Linux -> Windows; natural expiry, fenced replay, single finish',first.grant.fence.epoch,next.grant.fence.epoch,next.recorded.consumed);
  } finally {
    const stopped=await Promise.allSettled(peers.map(p=>p.stop()));
    assert.ok(stopped.every(s=>s.status==='fulfilled'));
    delete process.env.CLADE_TEST_AGENT;
  }
};
