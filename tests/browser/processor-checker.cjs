// Disposable checker transport. Only two loopback actions. The actual
// verifier runs through IndependentCheck in the parent, never in Node.
const http=require('node:http'),fs=require('node:fs'),path=require('node:path');
const {createHash,createHmac,randomBytes}=require('node:crypto');
const {execFileSync}=require('node:child_process');
const assert=require('node:assert/strict'),encode=require('./proof-encoding.cjs');
const root=process.cwd(),local=process.argv.includes('--local');
const target=r=>local?{binding:r.binding}:{repository_id:701,installation:702};
const keys=Object.fromEntries(['READ','REVIEW','VERIFY','REVIEW_PROOF','VERIFY_PROOF'].map(k=>[k,randomBytes(32).toString('hex')]));
const sha=data=>createHash('sha256').update(data).digest('hex');
const bytes=(k,v)=>'clade/'+k+'/v'+(k==='evidence'?2:1)+'\n'+encode(v);
const digest=(k,v)=>sha(bytes(k,v));
const requests=new Map();
const codex=process.argv.includes('--codex');
function receipt(r){
  const request_digest=digest('publication_request',r),intent=r.intent;
  const body={head:r.head,request_digest,intent,logs:{}};
  if(r.action==='review'){
    body.session=intent;body.principal=r.service.principal;
    assert.match(r.head.value,/^(?:[a-f0-9]{40}|[a-f0-9]{64})$/);
    assert.match(r.reference,/^[a-f0-9]{64}$/);
    assert.ok([2,3].includes(r.paths.length));
    body.observations=r.paths.map(p=>{
      if(!codex)assert.match(p,/^(src\/catalog\/(search|test)\.(rs|go)|src\/(main|banner)\.rs|tests\/cli\.rs)$/);
      const data=execFileSync('git',['--no-replace-objects','cat-file','blob',r.head.value+':'+p],
        {cwd:path.join(root,r.reference),timeout:5000,windowsHide:true});
      assert.ok(data.length>0 && !data.includes(0));
      const blocked=codex&&/\b(unsafe|include|env|process|Command|extern|macro_rules)\b/.test(data.toString());
      if(blocked)throw Error('review blocked');
      const log=body.logs[p]=(codex?'offline source policy v1 ':'synthetic review ')+sha(data);
      return {path:p,sha256:sha(data),offset:0,decision:'clear',log_sha256:sha(log)};
    });
  }else{
    if(!fs.existsSync('observed.json'))return;
    const {observation:o,processor_log_hex:log}=JSON.parse(fs.readFileSync('observed.json','utf8'));
    assert.equal(o.invocation,intent);assert.equal(o.reason,'pass');
    assert.equal(sha(Buffer.from(log,'hex')),o.log_sha256);
    const rule=r.spec.criteria[0];
    const result={criterion_id:rule.id,check_ref:rule.check,result_schema_ref:rule.result_schema_ref,actual:{kind:'exit',value:o.exit},exit:o.exit,
      verdict:'pass',log_ref:o.log_ref,log_sha256:o.log_sha256,elapsed_ms:o.ended-o.started};
    const evidence={kind:'evidence',schema:2,workspace:'library',repo_id:'local-books',origin:'fixture',rev:1,id:intent,
      body:{...r.inputs,issuer:r.issuer,started_ms:r.started_ms,finished_ms:o.ended,valid_until_ms:Math.min(o.ended+300000,r.expires_ms),results:[result]}};
    if(r.verification_grant.black_box){
      const checker=require('../../infra/a6/checker.cjs');
      const fields=checker.evidence(r,{observation:o,processor_log_hex:log},{workspace:'library',repo_id:'local-books',origin:'fixture'});
      const fault=fs.readFileSync('fault','utf8');
      if(fault==='missing')fields.processor_log_hex='';
      if(fault==='self')fields.observation.processor=r.processors.test;
      return checker.receipt(r,fields,keys.VERIFY_PROOF);
    }
    body.statement=digest('evidence',evidence);
    body.attestation=intent;evidence.body.attestation_ref=intent;
    body.evidence=evidence;body.observation=o;body.processor_log_hex=log;
    // Negative fixtures are re-signed so the verifier must inspect the facts.
    const fault=fs.readFileSync('fault','utf8');
    if(fault==='missing')body.processor_log_hex='';
    if(fault==='self')body.observation.processor=r.processors.test;
  }
  const mac=createHmac('sha256',keys[r.action.toUpperCase()+'_PROOF']).update(bytes('proof',body)).digest('hex');
  return {...target(r),intent,action:r.action,request_digest,applied_ms:Date.now(),result:{body,mac}};
}
const server=http.createServer(async(req,res)=>{
  try{
    const prefix=local?'/v1/local/fixture':'/v1/installations/702/repositories/701';
    assert.ok(req.url.startsWith(prefix+'/'));
    req.url=req.url.slice(prefix.length);
    const reply=(code,v)=>res.writeHead(code,{'Content-Type':'application/json'}).end(JSON.stringify(v));
    if(req.method==='POST' && ['/review','/verify'].includes(req.url)){
      const action=req.url.slice(1);
      assert.ok(req.headers.authorization==='Bearer '+keys[action.toUpperCase()]);
      let data='';for await(const buf of req){data+=buf;assert.ok(data.length<262144);}
      const packet=JSON.parse(data),r=packet.request;
      assert.equal(action,r.action);assert.equal(requests.has(r.intent),false);
      requests.set(r.intent,r);
      if(action==='verify')fs.writeFileSync('dispatch.json',data,{flag:'wx'});
      reply(201,{...target(r),intent:r.intent});
    }else{
      assert.ok(req.method==='GET' && req.headers.authorization==='Bearer '+keys.READ);
      assert.match(req.url,/^\/receipts\/[a-f0-9]{64}$/);
      const v=receipt(requests.get(req.url.split('/')[2]));
      reply(v?200:404,v||{});
    }
  }catch(e){
    console.error('checker failed',e.stack?.match(/(?:processor-checker|offline-codex)\.cjs:\d+/)?.[0]);res.writeHead(400).end();
  }
});
server.listen(0,'127.0.0.1',()=>console.log(JSON.stringify({port:server.address().port,keys,meter:randomBytes(32).toString("hex")})));
process.stdin.resume();
process.stdin.once('end',()=>server.close());
setTimeout(()=>process.exit(2),540000).unref();
