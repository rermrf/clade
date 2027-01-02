// Stateful, loopback-only gateway. The process owns an isolated bare remote;
// only the trusted harness can select a failure through its private IPC pipe.
const {execFileSync,spawnSync}=require('node:child_process');
const {createHash,createHmac}=require('node:crypto');
const {join}=require('node:path');
const fs=require('node:fs'),http=require('node:http'),assert=require('node:assert/strict');
const {repo,paths}=require('./candidate-repo.cjs');
const root=process.env.CLADE_PUBLICATION_ROOT;
const verifying=process.argv[2]==='--checker';
const remote=join(root,'remote.git');if(!verifying)fs.mkdirSync(remote);
const safe=Object.fromEntries(Object.entries(process.env).filter(([k])=>/^(PATH|WINDIR|SYSTEMROOT|TEMP|TMP|PATHEXT)$/i.test(k)));
const git=(cwd,args,input)=>execFileSync('git',['--no-replace-objects','-c','core.hooksPath=/dev/null','-c','protocol.allow=never',...args],{cwd,input,env:{...safe,GIT_CONFIG_GLOBAL:join(root,'empty'),GIT_CONFIG_NOSYSTEM:'1'},windowsHide:true,timeout:5000,stdio:['pipe','pipe','pipe']});
const bare=(...args)=>git(remote,args).toString().trim();
const native=process.env.CLADE_FIXTURE_FORMAT,format=native||'sha256';
if(!verifying)bare('init','--bare','--object-format='+format,'--initial-branch=main');
const baseline=repo(root,verifying?'verifier-base':'trusted-base');
const sha=data=>createHash('sha256').update(data).digest('hex');
const encode=require('./proof-encoding.cjs');
const bytes=(kind,value)=>'clade/'+kind+'/v'+(native&&['diff','git_material','evidence'].includes(kind)?2:1)+'\n'+encode(value);
const digest=(k,v)=>sha(bytes(k,v));
const secret=role=>process.env['CLADE_PUBLICATION_'+role];
const reviews=new Map(),verified=new Map();
const results=new Map(),calls={};let fault='',branch,pr,check,review;
let offset=0,release,attempts=0;
const nowMs=()=>Date.now()+offset;
const common={repository_id:701,installation:702};
const gitOid=value=>({algorithm:format,value});
const zero='0'.repeat(format==='sha1'?40:64);
const put=(kind,content)=>git(remote,['hash-object','-w','-t',kind,'--stdin'],content).toString().trim();
if(!verifying){
for(const path of ['go.sum','private.md',paths[0],...(native?['.gitignore']:[])]){
  const blob=put('blob',fs.readFileSync(join(baseline.cwd,path)));
  bare('update-index','--add','--cacheinfo','100644',blob,path);
}
assert.equal(bare('write-tree'),baseline.initial);
assert.equal(put('commit',git(baseline.cwd,['cat-file','commit',baseline.base])),baseline.base);
bare('update-ref','refs/heads/main',baseline.base,zero);
}
let base=gitOid(baseline.base),generation=1;
function vector(cwd,r){
  const read=(...args)=>git(cwd,args).toString().trim();
  const h=r.head.value;
  assert.equal(read('rev-parse',h+'^{tree}'),r.tree.value);
  assert.equal(read('rev-list','--parents','-1',h),h+' '+baseline.base);
  assert.deepEqual(read('diff-tree','-r','--no-commit-id','--name-only',baseline.base,h).split('\n'),paths);
  const entries=paths.map((path,i)=>{
    const data=git(cwd,['cat-file','blob',h+':'+path]);
    const blob=read('rev-parse',h+':'+path);
    assert.equal(read('ls-tree',h,'--',path),'100644 blob '+blob+'\t'+path);
    return {path,op:i&&generation===1?'add':'modify',mode:'100644',blob:gitOid(blob),sha256:sha(data),data};
  });
  function meta(ref,path){
    const data=git(cwd,['cat-file','blob',ref+':'+path]);
    return {blob_oid:gitOid(read('rev-parse',ref+':'+path)),bytes:data.length,sha256:sha(data),mode:'100644'};
  }
  const full=entries.map(e=>({path:e.path,op:e.op,mode:e.mode,after:meta(h,e.path),...(e.op==='modify'?{before:meta(baseline.base,e.path)}:{})}));
  const d=digest('diff',{repo_id:'local-books',base,base_tree:gitOid(baseline.initial),candidate_tree:r.tree,entries:full});
  assert.equal(d,r.diff);
  return entries;
}
function signed(role,body){return {body,mac:createHmac('sha256',secret(role)).update(bytes('proof',body)).digest('hex')};}
function runCheck(r,role){
  const cwd=r.action==='ci'?remote:join(root,r.reference);
  const entries=vector(cwd,r);
  // The checked app runs only as an unprivileged, networkless guest. Neither
  // its own tests nor its stdout decide the protected assertions.
  const source=entries.map(e=>e.data.toString());
  const endpoint=process.env.CLADE_DOCKER_ENDPOINT;
  assert.match(endpoint,/^(npipe:\/\/\/\/\.\/pipe\/|unix:\/\/\/)/);
  const program=role==='REVIEW'?`
    const [code,test]=JSON.parse(require('fs').readFileSync(0,'utf8'));
    if(!code.includes('===')||!test.includes('assert.equal')||[code,test].some(s=>/child_process|eval\\(/.test(s)))process.exit(1);
  `:`
    const assert=require('node:assert/strict'),fs=require('node:fs');
    const [code,,args]=JSON.parse(fs.readFileSync(0,'utf8'));
    assert.ok(!Object.keys(process.env).some(k=>k.startsWith('CLADE_')));
    assert.ok(!fs.existsSync('/var/run/docker.sock'));
    fs.writeFileSync('/tmp/search.cjs',code);
    const search=require('/tmp/search.cjs');
    process.stdout.write(JSON.stringify(search(...args)));
  `;
  const cases=role==='REVIEW'?[[]]:[['Other','Other',true],['Other','Oth',false]];
  const observations=[];
  for(const [title,term,expected] of cases){
    const input=JSON.stringify([...source,[title,term]]);
    const child=spawnSync('docker',['--host',endpoint,'run','--rm','-i','--pull=never','--network=none','--cap-drop=ALL','--read-only','--security-opt=no-new-privileges','--pids-limit=64','--memory=256m','--cpus=1','--user=1000:1000','--tmpfs=/tmp:uid=1000,gid=1000,size=4m','--entrypoint=/usr/bin/timeout','sha256:'+process.env.CLADE_TEST_IMAGE,'5','node','-e',program],{input,windowsHide:true,timeout:8500,env:safe,maxBuffer:16384});
  assert.equal(child.status,0);
  // The verifier (outside the guest) requires every observation, not just exit 0.
    if(role!=='REVIEW'){
      const observed=JSON.parse(child.stdout.toString());
      assert.equal(observed,expected);observations.push(observed);
    }
  }
  const body={head:r.head,request_digest:digest('publication_request',r),intent:r.intent};
  if(role==='REVIEW'){
    const logs=Object.fromEntries(entries.map(e=>[e.path,'review:'+e.sha256+':'+sha(program)]));
    const observations=entries.map(e=>({path:e.path,sha256:e.sha256,offset:0,decision:fault==='blocked'?'blocked':'clear',log_sha256:sha(logs[e.path])}));
    const review=signed('REVIEW_PROOF',{...body,logs,observations,principal:fault==='author'?'author':r.service.principal,session:r.intent});
    reviews.set(r.reference,digest('review',{blocking:observations.some(o=>o.decision==='blocked'),reviewer:review.body.principal,session:r.intent,observations,proof:digest('review_proof',review)}));
    return review;
  }
  const now=nowMs(),log='independent:'+JSON.stringify(observations)+':'+r.head.value;
  const rule=r.spec.criteria.find(c=>c.check.id==='exact-title');assert.equal(rule.check.id,'exact-title');
  const result={criterion_id:rule.id,check_ref:rule.check,result_schema_ref:rule.result_schema_ref,actual:{kind:'exit',value:0},exit:0,verdict:'pass',log_ref:'execution',log_sha256:sha(log),elapsed_ms:now-r.started_ms};
  if(native){
    const expected=[['base','commit',r.base],['head','commit',r.head],['tree','tree',r.tree]].map(([role,object_kind,oid])=>({
      role,object_kind,oid,raw_sha256:sha(git(cwd,['cat-file',object_kind,oid.value]))
    }));
    assert.deepEqual(r.inputs.git_materials,expected);
    const materials=[r.reference,r.diff,reviews.get(r.reference),...expected.map(m=>digest('git_material',m))];
    assert.deepEqual(r.inputs.materials,[...new Set(materials)].sort());
    assert.deepEqual(r.inputs.previous_evidence,r.action==='ci'?[verified.get(r.reference)]:[]);
    assert.ok(r.inputs.materials.every(s=>/^[a-f0-9]{64}$/.test(s)));
  }
  const evidence={kind:'evidence',schema:native?2:1,workspace:'library',repo_id:'local-books',origin:'fixture',rev:1,id:r.intent,body:{...r.inputs,issuer:r.issuer,started_ms:r.started_ms,finished_ms:now,valid_until_ms:Math.min(now+(fault==='short-proof'?500:process.env.CLADE_LONG_PROOF==='yes'?3200000:300000),r.expires_ms),results:[result]}};
  const statement=digest('evidence',evidence);
  evidence.body.attestation_ref=r.intent;
  const check_id=706+(r.proposal?.serial||1);
  const proof=signed('VERIFY_PROOF',{...body,evidence,statement,attestation:r.intent,logs:{execution:log},app:704,check_id});
  if(r.action==='verify')verified.set(r.reference,digest('publication_receipt',{record:evidence,proof:digest('evidence_proof',proof),valid_until_ms:evidence.body.valid_until_ms,signature:proof.mac}));
  if(r.action==='ci')fs.writeFileSync(join(root,'check.json'),JSON.stringify({id:check_id,app:704,name:'clade/verify-v2',q:digest('proposal',r.proposal),head:r.head,conclusion:'success',proof:digest('evidence_proof',proof)}));
  return proof;
}
function write(op,body,role){
  const r=body.request;assert.equal(op,r.action);assert.deepEqual(r.base,base);
  assert.equal(bare('rev-parse','refs/heads/main'),base.value);
  assert.ok(nowMs()<r.expires_ms);assert.equal(results.has(r.intent),false);
  let result;
  if(op==='publish_ref'){
    assert.match(r.branch,/^clade\/[a-f0-9]{64}$/);
    assert.deepEqual(body.entries.map(e=>e.path),paths);
    for(const e of body.entries)bare('update-index','--add','--cacheinfo','100644',put('blob',e.text),e.path);
    assert.equal(bare('write-tree'),r.tree.value);
    assert.equal(put('commit',body.commit),r.head.value);
    bare('update-ref','refs/heads/'+r.branch,r.head.value,zero);
    branch=result={head:r.head,branch:r.branch,base,intent:r.intent};
  }else if(op==='create_pr'){
    assert.ok(!pr);assert.equal(bare('rev-parse','refs/heads/'+r.branch),r.head.value);
    const files=vector(remote,r).map(({data,...file})=>file);
    result={head:r.head,branch:r.branch,base,intent:r.intent,number:41+generation};
    pr={...result,target:'main',head_repo:701,base_repo:701,user:703,body:r.pr,open:true,draft:false,mergeable:true,files,changed_files:files.length,complete:true};
  }else result=runCheck(r,role);
  const reply={...common,result,applied_ms:nowMs(),intent:r.intent,action:op,request_digest:digest('publication_request',r)};
  results.set(r.intent,reply);return reply;
}
function currentCheck(){
  if(fs.existsSync(join(root,'check.json')))check=JSON.parse(fs.readFileSync(join(root,'check.json'),'utf8'));
}
function snapshot(){
  currentCheck();
  const state=structuredClone({...common,base,protected:true,strict:true,base_guard:true,protection:sha('policy'),ref:branch||false,pulls:pr?[pr]:[],total:pr?1:0,complete:true,check,review,outstanding:0,reviews_complete:true,checks_complete:true,check_count:1});
  state.base=gitOid(bare('rev-parse','refs/heads/main'));
  if(branch)state.ref.head=gitOid(bare('rev-parse','refs/heads/'+branch.branch));
  switch(fault){
    case 'base':state.base=gitOid('f'.repeat(format==='sha1'?40:64));break;
    case 'collision':state.ref={head:gitOid(zero)};break;
    case 'closed':state.pulls[0].open=false;break;
    case 'missing':state.pulls[0].files.pop();break;
    case 'truncated':state.complete=false;break;
    case 'app':state.check.app=1;break;
    case 'stale':state.check.head=base;break;
    case 'revoked':state.review.decision='dismissed';break;
    case 'changed':state.check.id++;break;
    case 'protection':state.protected=false;break;
  }
  return state;
}
const delivery=require('./shipment-service.cjs')({root,remote,bare,git,safe,put,sha,digest,encode,secret,nowMs,snapshot,close:commit=>{pr.open=false;pr.merged=commit;}});
const server=http.createServer(async(req,res)=>{
  // Count before routing and authentication so even a rejected write counts.
  if(process.env.CLADE_LONG_PROOF==='yes' && req.method!=='GET')attempts++;
  try{
    const path=req.url.slice('/v1/installations/702/repositories/701/'.length);
    assert.ok(req.url.startsWith('/v1/installations/702/repositories/701/'));
    if(path.startsWith('delivery/')&& !verifying) return await delivery.serve(req,res,path,fault,calls);
    const role=req.method==='GET'?'READ':({review:'REVIEW',verify:'VERIFY',ci:'CI',publish_ref:'REF',create_pr:'PR'})[path];
    if(req.method!=='GET')assert.equal(verifying,['verify','review','ci'].includes(path));
    if(!role||req.headers.authorization!=='Bearer '+secret(role))return res.writeHead(403).end();
    const send=(code,body)=>res.writeHead(code,{'content-type':'application/json','connection':'close'}).end(JSON.stringify(body));
    if(req.method==='GET'){
      if(path.startsWith('artifacts/')&&!verifying){
        const k=path.slice('artifacts/'.length);assert.match(k,/^[0-9a-f]{64}$/);
        return res.writeHead(200,{'content-type':'application/octet-stream'}).end(fs.readFileSync(join(root,k+'.bin')));
      }
      if(path.startsWith('preview/')&&!verifying)return send(200,{...common,result:delivery.preview(path,fault)});
      if(path.startsWith('snapshot/')){assert.ok(path.endsWith('?state=all'));const state=snapshot();
        if(fault==='hold-snapshot'&&!verifying){
          fault='';await new Promise(resolve=>{release=resolve;process.send({holding:true});});
        }
        return send(200,state);}
      const receipt=results.get(path.slice('receipts/'.length));if(!receipt)return res.writeHead(404).end();
      if(receipt.action==='review' && ['self-review','no-log','bad-mac'].includes(fault)){
        const body=structuredClone(receipt.result.body);
        if(fault==='self-review')body.principal='author';
        if(fault==='no-log')delete body.logs;
        const result=signed('REVIEW_PROOF',body);
        if(fault==='bad-mac')result.mac=zero;
        return send(200,{...receipt,result});
      }
      if(fault==='future')return send(200,{...receipt,applied_ms:nowMs()+60000});
      return send(200,receipt);
    }
    assert.equal(req.method,'POST');calls[path]=(calls[path]||0)+1;
    let data='';req.setEncoding('utf8');for await (const chunk of req){data+=chunk;assert.ok(data.length<2**21);}
    const reply=write(path,JSON.parse(data),role);
    if(fault==='timeout')return setTimeout(()=>res.destroy(),4000);
    if(['lost','short-proof'].includes(fault))return res.destroy();
    send(201,reply);
  }catch(e){console.error('gateway assertion',e.stack?.match(/(?:shipment|publication)-service\.cjs:\d+/g),e.code||e.name);res.writeHead(422).end();}
});
process.on('message',msg=>{
  if(msg.verifyShipment||msg.shipmentProof)return delivery.receive(msg);
  if(process.env.CLADE_LONG_PROOF==='yes'){
    if(msg==='clock-1')offset=901000;
    if(msg==='clock-2')offset=1802000;
    if(msg==='release-snapshot'&&release){release();release=undefined;}
  }
  if(msg==='shipment-expire')offset=90000000;
  if(msg==='shipment-next'){
    offset=0;generation++;
    baseline.base=bare('rev-parse','main');base=gitOid(baseline.base);
    baseline.initial=bare('rev-parse','main^{tree}');branch=pr=review=check=undefined;
    if(!verifying)fs.rmSync(join(root,'check.json'),{force:true});
  }
  fault=msg;
  if(!verifying){
    currentCheck();
    if(msg==='move-main')bare('update-ref','refs/heads/main',branch.head.value,base.value);
    if(msg==='restore-main')bare('update-ref','refs/heads/main',base.value,branch.head.value);
    if(msg==='move-ref')bare('update-ref','refs/heads/'+branch.branch,base.value,branch.head.value);
    if(msg==='restore-ref')bare('update-ref','refs/heads/'+branch.branch,branch.head.value,base.value);
  }
  if(!verifying && msg==='approve'){assert.ok(check);review={decision:'approved',q:check.q,head:check.head,id:check.id+1,user:705,after_check:check.id};}
  process.send({calls,main:verifying?null:bare('rev-parse','main'),base:baseline.base,
    ...(process.env.CLADE_LONG_PROOF==='yes'?{attempts}:{})});
});
process.on('disconnect',()=>process.exit());
server.listen(0,'127.0.0.1',()=>process.send({port:server.address().port}));
