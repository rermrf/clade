// Scripted Responses peer. Never loaded by the controller, runner or a live task.
const assert=require('node:assert/strict');
const {createHash,createHmac}=require('node:crypto');
const sha=s=>createHash('sha256').update(s).digest('hex');
const sorted=o=>JSON.stringify(o,(_,v)=>v&&typeof v==='object'&&!Array.isArray(v)?Object.fromEntries(Object.keys(v).sort().map(k=>[k,v[k]])):v);
const calls=new Set();
function decide(f){
  const range=path=>({index:f.available.findIndex(v=>v.source.path===path),offset:0,limit:4096});
  const change=(path,text,start=0,end=start)=>({reference:f.issued.find(v=>v.path===path).reference,start,end,text});
  const edit=(from,to)=>{
    const source=f.selected[0].text,start=source.indexOf(from);
    assert.ok(start>=0);
    return {action:'apply',changes:[change('src/normalize.rs',to,start,start+from.length)]};
  };
  assert.equal(f.protocol,'clade.agent.v2');
  assert.ok(f.files.every(file=>!('text' in file)));
  assert.ok(!JSON.stringify(f).includes('PRIVATE-COMPILE'));
  if(f.available.some(x=>x.source.path==='src/catalog/search.rs')){
    switch(f.round){
      case 1:return {action:'read',ranges:[range('src/catalog/search.rs')]};
      case 2:return {action:'apply',changes:[
        change('src/catalog/search.rs','42',f.inputs.at(-1).text.indexOf('0'),f.inputs.at(-1).text.indexOf('0')+1),
        change('src/catalog/test.rs','#[test] fn smoke(){assert_eq!(crate::search::find(),42); }\n')]};
      case 3:assert.equal(f.diagnostic.reason,'pass');return {action:'diff',page:0};
      case 4:
        assert.equal(f.review.page,0);assert.equal(f.review.identity.pages,1);
        assert.ok(f.patch.includes('src/catalog/search.rs')&&f.patch.includes('src/catalog/test.rs'));
        assert.equal(sha(f.patch),f.review.page_sha256);
        assert.equal(sha(f.patch),f.review.identity.patch);
        return {action:'confirm',review:f.review.review};
      default:throw Error('unexpected turn');
    }
  }
  switch(f.round){
    case 1:
      assert.ok(!JSON.stringify(f).includes('pub type Shelf'));
      return {action:'read',ranges:[{index:0,offset:0,limit:4096},range('src/lib.rs'),range('src/types.rs')]};
    case 2:
      assert.ok(f.inputs.some(p=>p.text.includes('type Shelf')));
      assert.ok(f.inputs.some(p=>p.text.includes('current implementation')));
      return {action:'apply',changes:[
        change('src/lib.rs','mod normalize;\npub fn batch(values: &[&str]) -> Vec<types::Shelf> { values.iter().map(|v| normalize::one(v)).collect() }\n'),
        change('src/normalize.rs','pub fn one(value: &str) -> crate::types::Shelf { 0 }\n')]};
    case 3:case 5:
      assert.equal(f.diagnostic.reason,f.round===3?'compile_failed':'test_failed');
      assert.equal(f.diagnostic.untrusted,true);
      if(f.round===3){
        assert.equal(f.diagnostic.location.code,'E0308');
        assert.equal(f.diagnostic.location.path,'src/normalize.rs');
      }else assert.equal(f.diagnostic.summary,'Protected checks failed after compilation');
      assert.ok(!JSON.stringify(f).includes('pub fn one('));
      return {action:'read',ranges:[range('src/normalize.rs')]};
    case 4:return edit('0','value.to_owned()');
    case 6:return edit('value.to_owned()','value.trim().to_ascii_uppercase()');
    case 7:assert.equal(f.diagnostic.reason,'pass');return {action:'diff',page:0};
    case 8:assert.ok(f.patch.includes('pub fn batch'));return {action:'confirm',review:f.review.review};
    default:throw Error('unexpected turn');
  }
}
if(require.main!==module){module.exports={decide};return;}
const key=require('node:crypto').randomBytes(32).toString('hex');
async function answer(socket){
  const lines=require('node:readline').createInterface({input:socket,crlfDelay:Infinity})[Symbol.asyncIterator]();
  const {ticket,permit,tag:authorization,nonce,digest}=JSON.parse((await lines.next()).value);
  const [call_id,physical_thread,physical_turn,processId]=ticket;
  const tag=(body,length)=>createHmac('sha256',key).update('clade/agent-receipt/v1\n').update(JSON.stringify([permit,digest,sha(sorted(body)),length])).digest('hex');
  assert.equal(tag(ticket,0),authorization);
  if(process.argv[2]==='codex-refused'){
    socket.end('0'.repeat(64));
    assert.equal((await lines.next()).done,true);return;
  }
  socket.write(tag({challenge:nonce},0));
  const data=(await lines.next()).value,n=Buffer.byteLength(data);
  assert.ok(n<=24576);assert.equal(sha(data),digest);
  // Record each delivery before deduplication, including unexpected retries.
  const fs=require('node:fs');
  fs.writeFileSync('received-'+require('node:crypto').randomUUID()+'.flag',digest,{flag:'wx'});
  assert.ok(!calls.has(call_id));calls.add(call_id);
  if(process.argv[2]==='codex-limited'){
    const response=JSON.stringify({error:'rate_limited',status:429});
    socket.end(response,()=>fs.writeFileSync('limited-'+digest+'.json',response,{flag:'wx'}));return;
  }
  const body=JSON.parse(data);
  assert.deepEqual(body.tools,[]);assert.equal(body.max_output_tokens,4096);assert.equal(body.input.length,3);
  assert.equal(body.model,'clade-local');assert.equal(body.store,false);
  assert.ok(!body.client_metadata&&!body.prompt_cache_key);
  const f=JSON.parse(body.input[2].content[0].text);
  assert.equal(f.call_id,call_id);
  const decision=process.argv[2]==='codex-tool'?{action:'tool_result',output:'untrusted'}:
    process.argv[2]==='codex-stop'?{action:'stop'}:decide(f);
  const text=JSON.stringify({decision}),output_bytes=Buffer.byteLength(text);
  assert.ok(output_bytes<=4096);
  const fact={call_id,request:'req_'+call_id,response:'resp_'+call_id,item:'msg_'+call_id,
    body_sha256:digest,reply_sha256:sha(text),input_bytes:n,output_bytes,physical_thread,physical_turn,process:processId,
    source:'synthetic',status:'completed',fee_micros:0,meter:'offline-bytes/v2'};
  const proof={fact,tag:tag(fact,output_bytes)};
  // A read-only export can settle a lost response after fence closure.
  require('node:fs').writeFileSync('observed-'+digest+'.json',JSON.stringify(proof),{flag:'wx'});
  if(process.argv[2]==='codex-lost'){socket.destroy();return;}
  const response=JSON.stringify({text,...proof});
  if(process.argv[2]==='codex-slow'){
    const {setTimeout:delay}=require('node:timers/promises');
    const start=performance.now();
    let second=false;
    socket.once('close',()=>{
      const elapsed=performance.now()-start;
      fs.writeFileSync('fragment-'+digest+'.json',JSON.stringify({call_id,second,elapsed}),{flag:'wx'});
    });
    socket.write(response.slice(0,10));
    await delay(1250);
    socket.write(response.slice(10,20),err=>{second=!err;});
    await delay(1250);
    if(!socket.destroyed)socket.end(response.slice(20));
  }else socket.end(response);
}
const server=require('node:net').createServer(socket=>{
  socket.setTimeout(3000,()=>socket.destroy());
  socket.on('error',()=>socket.destroy());
  socket.on('data',()=>{if(socket.bytesRead>28000)socket.destroy();});
  answer(socket).catch(e=>{
    process.exitCode=1;
    console.error('offline peer refused',e.stack?.match(/offline-codex\.cjs:\d+/)?.[0]);socket.destroy();
  });
});
server.listen(0,'127.0.0.1',()=>console.log(JSON.stringify({port:server.address().port,proxy:key})));
process.stdin.resume();process.stdin.once('end',()=>server.close());
setTimeout(()=>process.exit(2),300000).unref();
