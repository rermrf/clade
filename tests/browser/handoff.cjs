// The only permitted peer traffic is a bounded stream of synthetic M4 device
// requests. The service port and the actual device credentials stay here.
const assert = require('node:assert/strict');
const {spawn} = require('node:child_process');
const {createHash} = require('node:crypto');
const {once} = require('node:events');
const {setTimeout: sleep} = require('node:timers/promises');
const path = require('node:path');
const capability = require('../../fixtures/m4/formatter.json');

function checkPair(a,b,remote,dualEngine=false) {
  for (const peer of [a,b]) {
    assert.equal(peer.kind,'ready');
    assert.equal(peer.version,1);
    for (const key of ['base','head']) assert.match(peer[key],/^[0-9a-f]{40}$/);
    for (const key of ['host','copy']) assert.match(peer[key],/^[0-9a-f]{64}$/);
  }
  assert.equal(a.base,b.base);
  assert.equal(a.head,b.head);
  assert.notEqual(a.copy,b.copy,'shared checkout');
  if (remote) assert.notEqual(a.host,b.host,'same host name: cannot claim cross-host evidence');
  if (dualEngine) {
    for (const peer of [a,b]) assert.match(peer.engine,/^[0-9a-f]{64}$/);
    assert.notEqual(a.engine,b.engine,'same Docker Engine');
    assert.equal(a.platform,'win32');
    assert.equal(b.platform,'linux');
  }
}

function selection(args) {
  if(args.length===1 && args[0]==='--local')return undefined;
  if(args.length===2 && args[0]==='--peer' && /^[A-Za-z0-9][A-Za-z0-9_.-]{0,62}$/.test(args[1]))return args[1];
  if(args.length===2 && args[0]==='--docker-peer' && /^[0-9a-f]{64}$/.test(args[1]))return {container:args[1]};
  throw Error('expected --local, --docker-peer ID or --peer ALIAS');
}

function verifyExecutor(actual,expected) {
  assert.match(expected,/^sha256:[0-9a-f]{64}$/);
  assert.equal(actual,expected,'running executor image differs from the imported image');
}

function peerCommand(alias,endpoint,checkEngine=false) {
  if (alias===undefined) return [process.execPath,[path.join(__dirname,'peer.cjs'),...(checkEngine?['--docker-host']:[])]];
  if (typeof alias==='object') {
    assert.match(alias.container,/^[0-9a-f]{64}$/);
    assert.match(endpoint,/^(npipe:\/\/\/\/\.\/pipe\/|unix:\/\/\/)/);
    return ['docker',['--host',endpoint,'exec','-i','--user','1000:2375','--env','HOME=/tmp',
      alias.container,'node','/app/tests/browser/peer.cjs','--docker-guest']];
  }
  if (!/^[A-Za-z0-9][A-Za-z0-9_.-]{0,62}$/.test(alias)) throw Error('invalid SSH alias');
  return ['ssh',['-T','-o','BatchMode=yes','-o','StrictHostKeyChecking=yes',
    '-o','ClearAllForwardings=yes','-o','ForwardAgent=no','-o','ForwardX11=no',
    '-o','ConnectTimeout=10','-o','ServerAliveInterval=10','-o','ServerAliveCountMax=2',
    alias,'clade-m4-peer']];
}

async function* messages(stream) {
  stream.setEncoding('utf8');
  let text='';
  for await(const chunk of stream) {
    text+=chunk;
    let stop;
    while((stop=text.indexOf('\n'))!==-1){
      if(stop>32768)throw Error('oversized peer message');
      yield JSON.parse(text.slice(0,stop));
      text=text.slice(stop+1);
    }
    if(text.length>32768)throw Error('oversized peer message');
  }
}

class Peer {
  constructor(name,alias,dualEngine) {
    this.name=name;
    this.dualEngine=dualEngine;
    const [command,args]=peerCommand(alias,process.env.CLADE_DOCKER_ENDPOINT,dualEngine);
    const env=Object.fromEntries(Object.entries(process.env).filter(([key])=>!/^CLADE_/i.test(key)));
    if(!alias) {
      env.CLADE_TEST_AGENT=process.env.CLADE_TEST_AGENT;
      env.CLADE_DOCKER_ENDPOINT=process.env.CLADE_DOCKER_ENDPOINT;
    }
    this.child=spawn(command,args,{env,windowsHide:true,stdio:['pipe','pipe','inherit']});
    this.child.stdin.on('error',()=>this.child.kill());
    this.closed=once(this.child,'close').then(([code])=>code,()=>-1);
    this.messages=messages(this.child.stdout);
  }
  send(kind,fields={}) { this.child.stdin.write(JSON.stringify({kind,...fields})+'\n'); }
  async read() {
    let timer;
    try {
      const {value,done}=await Promise.race([this.messages.next(),new Promise((_,reject)=>{
        timer=setTimeout(()=>reject(Error(`timeout waiting for ${this.name}`)),25000);
      })]);
      if(done)throw Error(`peer ${this.name} disconnected`);
      return value;
    }finally{clearTimeout(timer);}
  }
  async exchange(request) {
    const response=await fetch(this.url+'/device',{method:'POST',redirect:'error',
      headers:{'content-type':'application/json',authorization:`Bearer ${this.token}`},
      body:JSON.stringify(request),signal:AbortSignal.timeout(5000)});
    const body=await response.json();
    return {status:response.status,body};
  }
  async poll() {
    this.send('once');
    const packet=await this.read();
    assert.equal(packet.kind,'request');
    assert.deepEqual(packet.request.command,{op:'poll',capability});
    return packet;
  }
  async forward(packet) {
    const response=await this.exchange(packet.request);
    assert.equal(response.status,200);
    this.send('reply',{seq:packet.seq,...response});
    return response.body.result;
  }
  async run(grant,disconnect,beforeSubmit) {
    let prepared=false, submit, dropped=0, retried=false, verified=false;
    for(let i=0;i<24;i++) {
      const packet=await this.read();
      if(packet.kind==='exit') {
        assert.ok(prepared && submit);
        if(disconnect) {
          assert.equal(packet.code,2);
          assert.equal(packet.result.error,'transport_error');
          assert.equal(dropped,2,'both attempts must have used the same request ID');
        } else {
          assert.equal(packet.code,0);
          assert.equal(packet.result.status,'submitted');
          assert.equal(packet.result.instance,grant.fence.instance);
          assert.ok(retried,'expected a second HTTP attempt');
        }
        this.send('inspect');
        const tree=await this.read();
        verifyTree(tree,grant,submit);
        return submit;
      }
      assert.equal(packet.kind,'request');
      const {command}=packet.request;
      assert.equal(command.op,'update');
      assert.deepEqual(command.fence,grant.fence);
      if(command.change.kind==='prepared') prepared=true;
      if(this.dualEngine && command.change.kind==='heartbeat' && !verified) {
        assert.ok(prepared);
        verifyExecutor(packet.image,process.env.CLADE_M4_EXECUTOR_ID);
        verified=true;
      }
      if(command.change.kind==='submit') {
        if(this.dualEngine)assert.ok(verified,'no live executor evidence');
        if(submit) assert.deepEqual(packet.request,submit);
        if(!submit && beforeSubmit) {
          assert.ok(prepared);
          await beforeSubmit();
          // Hold the successful reply beyond the actual 6s client deadline.
          // A late reply to a known closed socket must not poison the retry.
          submit=packet.request;
          const response=await this.exchange(submit);
          assert.equal(response.body.result.status,'submitted');
          const retry=await this.read();
          assert.equal(retry.kind,'request');
          assert.notEqual(retry.seq,packet.seq);
          assert.deepEqual(retry.request,submit);
          this.send('reply',{seq:packet.seq,...response});
          const replay=await this.forward(retry);
          assert.deepEqual(replay,response.body.result);
          retried=true;
          continue;
        }
        submit=packet.request;
        if(disconnect) dropped++;
      }
      // Cut the transport before the first submit and keep it cut for the
      // automatic retry and failure notice. No mutation of database clocks.
      if(disconnect && submit) this.send('reply',{seq:packet.seq,drop:true});
      else await this.forward(packet);
    }
    throw Error('device protocol budget exhausted');
  }
  async stop() {
    this.send('stop');this.child.stdin.end();
    // If an assertion interrupts a request, drain the remaining exit frame
    // so that ChildProcess.close is not held behind an unread stdout pipe.
    const drain=(async()=>{for await(const _ of this.messages){ /* discard late messages */ }})();
    const timer=setTimeout(()=>{this.child.stdout.destroy();this.child.kill();},45000);
    try {
      const [closed,drained]=await Promise.allSettled([this.closed,drain]);
      if(closed.status==='rejected')throw closed.reason;
      assert.equal(closed.value,0,'peer '+this.name+' failed');
      if(drained.status==='rejected')throw drained.reason;
    }
    finally{clearTimeout(timer);}
  }
}

function verifyTree(tree,grant,receipt) {
  const hash=text=>createHash('sha256').update(text).digest('hex');
  assert.equal(tree.kind,'tree');
  assert.equal(tree.id,grant.fence.instance);
  assert.equal(tree.original,hash('{"n":1}'));
  assert.equal(tree.edited,hash('{ "n": 1 }\n'));
  assert.equal(receipt.command.change.digest,tree.edited);
  assert.equal(receipt.command.change.changed,true);
  assert.equal(receipt.command.change.head,grant.head);
}

async function handoff(url,alias) {
  assert.match(url,/^http:\/\/localhost:\d+$/);
  assert.equal(process.env.CLADE_WORKSPACE,'handoff');
  const {seed}=require('./network.cjs');
  const {run,write}=require('./review.cjs');
  const status=()=>run(['query','-'],{op:'execution',run:'handoff'});
  const peers=[];
  try {
    const dualEngine=typeof alias==='object';
    peers.push(new Peer('east',undefined,dualEngine));
    peers.push(new Peer('west',alias,dualEngine));
    const [a,b]=await Promise.all(peers.map(p=>p.read()));
    checkPair(a,b,!!alias,dualEngine);
    const mode=dualEngine?'docker-peer':alias?'ssh-peer':'local-rehearsal';
    if(dualEngine)console.log(`PASS: distinct Docker Engines (${a.platform} / ${b.platform}), independent peer namespaces`);
    console.log(`M4 ${mode}: two clones, matching OIDs, starting browser approval`);
    await seed(url,a.base,a.head,['handoff']);
    for(const peer of peers){
      peer.url=url;
      peer.token=run(['device-add',peer.name,'-'],capability).token;
    }
    write({request_id:'schedule-handoff',command:{op:'schedule',run:'handoff',capability,budget_seconds:140,attempts:2}});
    // Hold both actual device requests at a barrier before forwarding either.
    const polls=await Promise.all(peers.map(p=>p.poll()));
    const grants=await Promise.all(peers.map((p,i)=>p.forward(polls[i])));
    const i=grants.findIndex(g=>g.fence?.epoch===1);
    assert.notEqual(i,-1);
    assert.deepEqual(grants[1-i],{idle:true});
    const old=peers[i], next=peers[1-i];
    const [late,idle]=await Promise.all([old.run(grants[i],true),next.read()]);
    assert.deepEqual(idle,{kind:'exit',code:0,result:{idle:true}});
    const first=status();
    assert.equal(first.history.length,1);
    assert.equal(first.history[0].device,old.name);
    assert.equal(first.lease_live,true);
    const ms=first.history[0].deadline-first.now;
    assert.ok(ms>0 && ms<=30000);
    console.log(`M4 ${mode}: ${old.name} disconnected, waiting ${ms} ms for actual lease expiry`);
    await sleep(ms+100);
    assert.equal(status().lease_live,false);
    const replacement=await next.forward(await next.poll());
    assert.equal(replacement.fence.epoch,2);
    assert.notEqual(replacement.fence.instance,grants[i].fence.instance);
    const accepted=await next.run(replacement,false,async()=>{
      // The replacement has finished work, but its receipt is still in this
      // relay. Exercise the dangerous interleaving before the terminal state.
      const before=status();
      assert.equal(before.history[1].details.tree,replacement.fence.instance);
      assert.equal(before.lease_live,true);
      const rejected=await old.exchange(late);
      assert.equal(rejected.body.error,'stale_attempt');
      assert.equal((await old.exchange(polls[i].request)).body.error,'stale_attempt');
      const after=status();
      assert.equal(after.status,'active');
      assert.equal(after.lease_live,true);
      assert.deepEqual(after.history,before.history);
      const inspect=run(['query','-'],{op:'inspect',run:'handoff'});
      assert.equal(inspect.report.state.status,'leased');
      assert.equal(inspect.report.state.owner,next.name);
      assert.equal(inspect.report.state.epoch,2);
    });
    const final=status();
    assert.equal(final.status,'submitted');
    assert.deepEqual(final.history.map(e=>[e.device,e.ended]),[[old.name,'expired'],[next.name,'submitted']]);
    assert.equal(final.history[1].details.receipt.candidate_sha256,accepted.command.change.digest);
    console.log(JSON.stringify({mode,head:a.head,first:old.name,second:next.name,epochs:[1,2],late:'stale_attempt'}));
  } finally {
    const closed=await Promise.allSettled(peers.map(p=>p.stop()));
    if(closed.some(r=>r.status==='rejected'))process.exitCode=1;
  }
}

module.exports={Peer,checkPair,verifyTree,verifyExecutor,peerCommand,selection};
if(require.main===module){
  handoff(process.argv[2],selection(process.argv.slice(3))).catch(error=>{
    console.error(`M4 handoff failed: ${error.code || error.name} at ${error.stack?.match(/handoff\.cjs:\d+:\d+/)?.[0]}`);
    process.exitCode=1;
  });
}
