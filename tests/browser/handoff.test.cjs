const {test}=require('node:test');
const assert=require('node:assert/strict');
const {createHash}=require('node:crypto');
const {Peer,checkPair,peerCommand,verifyTree,selection,verifyExecutor}=require('./handoff.cjs');

test('invalid trailing frame does not skip peer shutdown',async()=>{
  let resolveClosed,finished=false;
  const peer={send(){},child:{stdin:{end(){}}},messages:(async function*(){yield {};throw Error('bad frame');})(),
    closed:new Promise(resolve=>{resolveClosed=resolve;})};
  const check=assert.rejects(Peer.prototype.stop.call(peer),/bad frame/).then(()=>{finished=true;});
  await new Promise(resolve=>setImmediate(resolve));
  assert.equal(finished,false);resolveClosed(0);await check;
});

test('inherited peer is never authorization',t=>{
  const old=process.env.CLADE_M4_PEER;
  t.after(()=>{if(old===undefined)delete process.env.CLADE_M4_PEER;else process.env.CLADE_M4_PEER=old;});
  process.env.CLADE_M4_PEER='lab-b';
  assert.throws(()=>selection([]));
  assert.throws(()=>selection(['--peer']));
  assert.equal(selection(['--local']),undefined);
  assert.equal(selection(['--peer','lab-c']),'lab-c');
});

test('no implicit SSH, unsafe or empty peer arguments fail closed',()=>{
  assert.equal(peerCommand(undefined)[0],process.execPath);
  for(const name of ['', '-target', 'user@host', 'name arg', 'host;cmd', 'host\n']) {
    assert.throws(()=>peerCommand(name));
  }
  const [command,args]=peerCommand('test-lab-b');
  assert.equal(command,'ssh');
  assert.deepEqual(args.slice(-2),['test-lab-b','clade-m4-peer']);
  assert.ok(args.includes('StrictHostKeyChecking=yes') && args.includes('ClearAllForwardings=yes'));
});

test('local rehearsal cannot be classified as a remote pair',()=>{
  const a={version:1,kind:'ready',base:'a'.repeat(40),head:'b'.repeat(40),host:'c'.repeat(64),copy:'d'.repeat(64)};
  const b={...a,copy:'e'.repeat(64)};
  checkPair(a,b,false);
  assert.throws(()=>checkPair(a,b,true));
  assert.throws(()=>checkPair(a,a,false));
  assert.throws(()=>checkPair(a,{...b,head:a.base},false));
  checkPair(a,{...b,host:'f'.repeat(64)},true);
});

test('Docker selection pins local pipe and complete ID; SSH alias docker stays SSH',()=>{
  const id='d'.repeat(64);
  const peer=selection(['--docker-peer',id]);
  assert.equal(peerCommand('docker')[0],'ssh');
  assert.throws(()=>selection(['--docker-peer','short']));
  assert.throws(()=>peerCommand(peer,'tcp://127.0.0.1:2375'));
  const [bin,args]=peerCommand(peer,'unix:///var/run/docker.sock');
  assert.equal(bin,'docker');
  assert.deepEqual(args.slice(-4),[id,'node','/app/tests/browser/peer.cjs','--docker-guest']);
  assert.ok(!peerCommand(undefined)[1].includes('--docker-host'));
  assert.ok(peerCommand(undefined,undefined,true)[1].includes('--docker-host'));
});

test('distinct hostnames alone do not satisfy the Docker peer test',()=>{
  const a={version:1,kind:'ready',base:'a'.repeat(40),head:'b'.repeat(40),host:'a'.repeat(64),copy:'b'.repeat(64),engine:'c'.repeat(64),platform:'win32'};
  const b={...a,host:'d'.repeat(64),copy:'e'.repeat(64),platform:'linux'};
  assert.throws(()=>checkPair(a,b,true,true));
  assert.throws(()=>checkPair(a,{...b,engine:undefined},true,true));
  const linux={...b,engine:'f'.repeat(64)};
  assert.throws(()=>checkPair({...a,platform:undefined},linux,true,true));
  assert.throws(()=>checkPair({...a,platform:'linux'},linux,true,true));
  checkPair(a,linux,true,true);
});

test('a tag change between import and execution cannot pass the handoff',()=>{
  const expected='sha256:'+'a'.repeat(64);
  assert.throws(()=>verifyExecutor(undefined,expected));
  assert.throws(()=>verifyExecutor('sha256:'+'b'.repeat(64),expected));
  assert.throws(()=>verifyExecutor(undefined,undefined));
  verifyExecutor(expected,expected);
});

test('a claimed success without the original checkout and matching edited bytes is insufficient',()=>{
  const hash=text=>createHash('sha256').update(text).digest('hex');
  const tree={kind:'tree',id:'first',original:hash('{"n":1}'),edited:hash('{ "n": 1 }\n')};
  const grant={fence:{instance:'first'},head:'b'.repeat(40)};
  const receipt={command:{change:{changed:true,digest:tree.edited,head:grant.head}}};
  verifyTree(tree,grant,receipt);
  for(const change of [{id:'second'},{original:tree.edited},{edited:tree.original}]) {
    assert.throws(()=>verifyTree({...tree,...change},grant,receipt));
  }
});
