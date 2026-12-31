const {test}=require('node:test');
const assert=require('node:assert/strict');
const {createHash}=require('node:crypto');
const {Peer,checkPair,peerCommand,verifyTree,selection,verifyExecutor}=require('./handoff.cjs');

const candidate=require('./candidate-peer.cjs');

test('native peer format, work version and engine selection are explicit',()=>{
  const docker=['--docker-peer','a'.repeat(64)];
  for(const format of ['sha1','sha256']){
    const mode=candidate.mode(docker,format);
    assert.equal(mode.schema,'clade.device.v3');assert.equal(mode.dual,true);
    assert.equal(candidate.mode(['--local'],format).dual,false);
    assert.throws(()=>candidate.mode(['--peer','example'],format));
    const oid=letter=>({algorithm:format,value:letter.repeat(format==='sha1'?40:64)});
    const grant={fence:{instance:'example'},editor:{base:oid('a'),base_tree:oid('b')}};
    const frame={kind:'candidate-tree',instance:'example',format,base:oid('a').value,initial:oid('b').value,tree:oid('c').value};
    assert.equal(candidate.verifyTree(frame,grant,format),frame.tree);
    for(const wrong of [{format:undefined},{instance:'other'},{base:frame.initial},{initial:frame.base},
      {tree:'0'.repeat(frame.tree.length)},{tree:'e'.repeat(format==='sha1'?64:40)}]){
      assert.throws(()=>candidate.verifyTree({...frame,...wrong},grant,format));
    }
  }
  assert.equal(candidate.mode(docker).schema,'clade.device.v2');
  assert.throws(()=>candidate.mode(['--local']));
  assert.throws(()=>candidate.mode(docker,'md5'));
  assert.throws(()=>candidate.mode([], 'sha1'));
});

test('only a live dropped response for the original seal can precede the retry',async()=>{
  const packet={seq:42};
  const peer=reply=>({send(kind,fields){
    assert.equal(kind,'reply');assert.deepEqual(fields,{seq:42,drop:true,confirmDrop:true});
  },async read(){return reply;}});
  await candidate.cut(peer({kind:'dropped',seq:42}),packet);
  await assert.rejects(candidate.cut(peer({kind:'dropped',seq:41}),packet));
  await assert.rejects(candidate.cut(peer({kind:'request',seq:43}),packet));
});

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
