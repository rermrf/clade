'use strict';
// Single-order local service. No upstream network or model credentials.
// Human findings are signed on a different workstation.
const fs=require('node:fs'),path=require('node:path'),crypto=require('node:crypto'),http=require('node:http');
const {execFile}=require('node:child_process');
const {requireThat,sha,hex,encode,read,privateFile,jsonFile,equal,nat}=require('./policy.cjs');
const {git}=require('./blind.cjs');
const paths=['src/lib.rs','src/normalize.rs'];
const bytes=(k,v)=>'clade/'+k+'/v'+(k==='evidence'?2:1)+'\n'+encode(v);
const digest=(k,v)=>sha(bytes(k,v));
const requestId=r=>digest('publication_request',r);
function portable(p){
  return typeof p==='string' && p.length>0 && p.length<=512 && !/[^\x20-\x7e]|[\\:*?"<>|~]/.test(p)
    && p.split('/').every(part=>part.length && part.length<=255 && !/^[ .]|[ .]$/.test(part)
      && !/^(con|prn|aux|nul|conin\$|conout\$|com\d|lpt\d)$/i.test(part.split('.')[0].trimEnd()));
}
function inspection(repo,r,delivery=false){
  const expected=delivery?r.paths:paths;
  const oid=delivery&&r.head.algorithm==='sha256'?hex:v=>/^[a-f0-9]{40}$/.test(v);
  requireThat(equal(r.paths,expected) && Array.isArray(expected) && expected.length>0 && expected.length<=32
    && expected.every(portable)
    && hex(r.reference) && hex(r.intent) && r.action==='review'
    && (r.head.algorithm==='sha1'||delivery&&r.head.algorithm==='sha256') && oid(r.head.value) && oid(r.base.value));
  const h=r.head.value;
  const get=(...args)=>git(repo,args);
  requireThat(get('rev-list','--parents','-n','1',h).toString().trim()===h+' '+r.base.value
    && get('rev-parse',h+'^{tree}').toString().trim()===r.tree.value
    && get('diff-tree','-r','--no-renames','--no-commit-id','--name-only','-z',r.base.value,h).equals(Buffer.from(expected.join('\0')+'\0')));
  const files=expected.map(p=>{
    const data=get('cat-file','blob',h+':'+p);
    return {path:p,sha256:sha(data),bytes:data.length,text:new TextDecoder('utf8',{fatal:true}).decode(data)};
  });
  return {request_digest:requestId(r),session:r.intent,principal:r.service.principal,head:r.head,
    before:delivery?get('diff-tree','-r','--patch','--text','--full-index','--no-color','--no-ext-diff','--no-textconv','--no-renames','--no-commit-id',r.base.value,h).toString():
      get('cat-file','blob',r.base.value+':src/lib.rs').toString(),files};
}
function review(repo,r,record,pub,delivery=false){
  const view=inspection(repo,r,delivery),{report,signature}=record;
  const key=crypto.createPublicKey({format:'jwk',key:{kty:'OKP',crv:'Ed25519',x:pub.toString('base64url')}});
  // The controller reconstructs this exact signed shape from observations.
  const keysAre=(obj,keys)=>obj && equal(Object.keys(obj).sort(),keys);
  requireThat(keysAre(report,['files','head','principal','request_digest','session'])
    && Array.isArray(report.files) && report.files.every(o=>keysAre(o,['decision','note','offset','path','sha256']))
    && /^[a-f0-9]{128}$/.test(signature) && crypto.verify(null,Buffer.from(bytes(delivery?'delivery_review':'experiment_review',report)),key,Buffer.from(signature,'hex'))
    && report.request_digest===view.request_digest && report.session===view.session && report.principal===view.principal
    && equal(report.head,r.head) && report.files.length===view.files.length,'unsigned_review');
  const logs={};
  const observations=view.files.map((v,i)=>{
    const o=report.files[i];
    requireThat(o.path===v.path && o.sha256===v.sha256 && nat(o.offset) && o.offset<v.bytes
      && ['clear','blocked'].includes(o.decision) && typeof o.note==='string' && o.note.trim() && Buffer.byteLength(o.note)<=4096);
    logs[v.path]=o.note;
    return {path:v.path,sha256:v.sha256,offset:o.offset,decision:o.decision,log_sha256:sha(o.note)};
  });
  return {observations,logs,session:r.intent,principal:view.principal,review_signature:signature};
}
// The operator freezes the independently observed H and D4 records before
// dispatch. No observation can be supplied by the candidate or the HTTP peer.
function protectedInspection(r,registry,frozen){
  const pkg=registry.body?.inspection_package;
  requireThat(registry.origin==='fixture' || registry.body);
  if(pkg===undefined){
    requireThat(r.inspection_package===undefined && frozen===undefined);
    return {};
  }
  const iteration=registry.body.iterations.findIndex(rules=>equal(rules.map(w=>w.path),r.paths))+1;
  requireThat(frozen?.report,'missing_inspection');
  const p=frozen.report;
  requireThat(hex(pkg) && pkg===r.inspection_package && iteration>0 && registry.origin==='live'
    && p.level==='observations-only' && p.package===pkg && p.iteration===iteration && p.reference===r.reference
    && equal(p.tree,r.tree) && equal(p.head,r.head) && p.diff===r.diff
    && hex(p.D5.artifact) && hex(p.D5.suite) && hex(p.D5.observation) && p.D5.passed===10
    && p.verdict==='pass' && p.rows.length===12 && p.rows.every(row=>hex(row.stdout) && hex(row.stderr) && hex(row.trace))
    && equal(p.rows.map(row=>row.exit),[0,0,0,0,1,1,2,2,1,1,1,1])
    && new Set(p.rows.map(row=>row.case)).size===p.rows.length
    && hex(frozen.sha256) && hex(frozen.redaction) && frozen.redaction!==frozen.sha256,'invalid_inspection');
  return {inspection:{schema:'clade.inspection.v1',stage:'candidate',package:pkg,iteration,reference:r.reference,
    head:r.head,tree:r.tree,diff:r.diff,artifact:p.D5.artifact,observations:frozen.sha256,
    redaction:frozen.redaction,verdict:'pass'}};
}
function evidence(r,response,registry,frozen){
  const {observation:o,processor_log_hex:log}=response;
  requireThat(o.invocation===r.intent && o.reason==='pass' && o.exit===0 && sha(Buffer.from(log,'hex'))===o.log_sha256);
  const candidates=r.spec.criteria.filter(c=>!c.stages||c.stages.includes('candidate'));
  const [criterion]=candidates;
  requireThat(candidates.length===1 && equal(r.processors.verify,o.processor));
  const result={criterion_id:criterion.id,check_ref:criterion.check,result_schema_ref:criterion.result_schema_ref,
    actual:{kind:'exit',value:o.exit},exit:o.exit,verdict:'pass',log_ref:o.log_ref,log_sha256:o.log_sha256,elapsed_ms:o.ended-o.started};
  const record={kind:'evidence',schema:2,workspace:registry.workspace,repo_id:registry.repo_id,origin:registry.origin,rev:1,id:r.intent,
    body:{...r.inputs,issuer:r.issuer,started_ms:r.started_ms,finished_ms:o.ended,
      valid_until_ms:Math.min(o.ended+300000,r.expires_ms),results:[result]}};
  const statement=digest('evidence',record);
  record.body.attestation_ref=r.intent;
  return {...protectedInspection(r,registry,frozen),logs:{},...(r.verification_grant.black_box?{black_box:r.verification_grant.black_box}:{}),statement,attestation:r.intent,evidence:record,observation:o,processor_log_hex:log};
}
function receipt(r,fields,key,sign){
  const request_digest=requestId(r);
  const body={...fields,head:r.head,request_digest,intent:r.intent};
  if(sign)body.signature=sign(body);
  const mac=crypto.createHmac('sha256',key).update(bytes('proof',body)).digest('hex');
  return {binding:r.binding,intent:r.intent,action:r.action,request_digest,applied_ms:Date.now(),result:{body,mac}};
}
function poolConfig(scope,env){
  const check=scope.editor.toolchain.processors.verify;
  if(check.recipe!=='rust_cli_pool')return {};
  requireThat(typeof check.image_digest==='string'&&env.CLADE_RUST_POOL_IMAGE===check.image_digest,'pool_not_registered');
  return {CLADE_RUST_POOL_IMAGE:check.image_digest};
}
// A missing PID alone is ambiguous. Only Node's explicit pre-spawn
// errors with no child are eligible for a single operator-directed restart.
function neverSpawned(child,err){
  return child.pid===undefined && typeof err?.syscall==='string' && (err.syscall==='spawn' || err.syscall.startsWith('spawn ')) &&
    ['ENOENT','EACCES','EPERM','EAGAIN','ENOMEM'].includes(err.code)
}
function startChecker(spawn,record){
  let child
  try{child=spawn()}
  catch(err){
    if(neverSpawned({},err))record(err.code)
    throw err
  }
  child.once('error',err=>{if(neverSpawned(child,err))record(err.code)})
  return child
}
function launchSlot(started,failed,resume,digest){
  if(!started)return 'started';
  if(failed && resume===digest && failed.request===digest && failed.outcome==='not_started')return 'restart';
  return null;
}
function run(config,env=process.env){
  const cfg=jsonFile(config);
  const scope=jsonFile(cfg.scope),p=scope.model_permit,s=scope.local_services;
  const registry=jsonFile(cfg.registry),profile=jsonFile(cfg.profile),acceptance=jsonFile(cfg.acceptance);
  const directory=cfg.spool;
  const pub=read(cfg.reviewer,32);
  const delivery=cfg.purpose==='delivery',x=delivery?p.delivery:p.experiment;
  let sign,frozen;
  if(registry.body.inspection_package!==undefined && cfg.inspection_file!==undefined){
    requireThat(delivery && hex(cfg.inspection_sha256) && hex(cfg.redaction_sha256));
    const roots=[directory,cfg.scratch,cfg.cache,cfg.ledger];
    const raw=privateFile(cfg.inspection_file,roots,65536);
    const audit=privateFile(cfg.redaction_file,roots,8192);
    requireThat(sha(raw)===cfg.inspection_sha256 && sha(audit)===cfg.redaction_sha256);
    const d=JSON.parse(audit);
    requireThat(d.schema==='clade.inspection.redaction.v1' && d.verdict==='pass'
      && d.observations===cfg.inspection_sha256 && hex(d.logs) && hex(d.pages),'invalid_inspection');
    frozen={report:JSON.parse(raw),sha256:sha(raw),redaction:sha(audit)};
  }
  const pool=delivery?poolConfig(scope,env):{};
  if(delivery){
    requireThat(!p.experiment && x.purpose==='delivery' && scope.processors_digest===x.suite);
    requireThat(acceptance.body.criteria.filter(c=>c.stages.includes('candidate')).length===1,'unsupported_candidate_suite');
    const key=privateFile(cfg.verifier_key_file,[directory,cfg.scratch,cfg.cache,cfg.ledger],4096);
    const secret=crypto.createPrivateKey({key,format:'der',type:'pkcs8'});
    const exported=crypto.createPublicKey(secret).export({format:'jwk'});
    requireThat(secret.asymmetricKeyType==='ed25519' && Buffer.from(exported.x,'base64url').toString('hex')===x.authority.verifier);
    sign=body=>crypto.sign(null,Buffer.from(bytes('delivery_verification',body)),secret).toString('hex');
  }
  requireThat(registry.origin==='live' && x.source==='real' && p.origin==='live' && scope.mode==='local'
    && registry.repo_id===p.repo_id && registry.workspace===p.workspace && hex(cfg.development)
    && pub.length===32 && pub.toString('hex')===x.reviewer && hex(cfg.runner_sha256) && sha(read(cfg.runner,500000000))===cfg.runner_sha256
    && [directory,cfg.runner,cfg.ledger,cfg.scratch,cfg.cache,cfg.active].every(v=>path.isAbsolute(v)));
  const keys={};
  for(const [k,h] of Object.entries({REVIEW:s.review_key,READ:s.read_key,VERIFY:s.verify_key,REVIEW_PROOF:s.review_proof,VERIFY_PROOF:s.verify_proof})){
    const v=env['CLADE_PUBLICATION_'+k];
    requireThat(v?.length>=32 && sha(v)===h);
    keys[k]=v;
  }
  const active=()=>requireThat(read(cfg.active,64).toString()===cfg.development,'inactive');
  const file=(id,suffix)=>path.join(directory,id+'.'+suffix+'.json');
  const write=(f,v)=>fs.writeFileSync(f,JSON.stringify(v),{flag:'wx',mode:0o600,flush:true});
  function finish(r,fields){
    active();
    requireThat(r.expires_ms>Date.now());
    write(file(r.intent,'receipt'),receipt(r,fields,keys[r.action.toUpperCase()+'_PROOF'],r.action==='verify'?sign:null));
  }
  function launch(r,mac,repo,slot){
    const grant=r.verification_grant;
    requireThat(grant.grant===cfg.development && r.intent===grant.invocation && (delivery?grant.black_box===undefined:grant.black_box===x.suite)
      && grant.deadline_ms>Date.now() && grant.principal===registry.body.issuer);
    if(frozen){
      requireThat(equal(protectedInspection(r,registry,frozen).inspection,r.inspection));
      requireThat(slot && sha(read(cfg.runner,500000000))===cfg.runner_sha256);
      active();
      requireThat(grant.deadline_ms>Date.now() && r.expires_ms>Date.now());
      write(file(r.intent,slot),{request:requestId(r)});
    }
    const job={registry,profile,acceptance,plan:scope.editor,repo,scratch:cfg.scratch,ledger:cfg.ledger,active:cfg.active,
      ...(delivery?{}:{black_box:read(cfg.suite).toString('utf8')}),grant,dispatch_mac:mac};
    const env={...pool,CLADE_DOCKER_ENDPOINT:process.env.CLADE_DOCKER_ENDPOINT,CLADE_PUBLICATION_VERIFY:keys.VERIFY};
    for(const k of ['PATH','WINDIR','SYSTEMROOT','TEMP','TMP','PATHEXT'])if(process.env[k])env[k]=process.env[k];
    const child=startChecker(()=>execFile(cfg.runner,[delivery?'delivery-verify':'experiment-verify'],{windowsHide:true,env,maxBuffer:524288,timeout:delivery?95000:45000},(err,data)=>{
      try{requireThat(!err);finish(r,evidence(r,JSON.parse(data),registry,frozen));}
      catch{console.error('cold verification unresolved',r.intent);}
    }),code=>{
      if(!frozen)return;
      try{write(file(r.intent,slot+'-failure'),{request:requestId(r),outcome:'not_started',code});}
      catch{ /* No durable proof, no relaunch. */ }
    });
    child.stdin?.on('error',()=>{});child.stdin?.end(JSON.stringify(job));
  }
  return http.createServer(async(req,res)=>{
    const reply=(code,value)=>res.writeHead(code,{'Content-Type':'application/json'}).end(JSON.stringify(value));
    try{
      const ready=req.url.match(/^\/v1\/local\/live\/ready\/([0-9a-f]{64})$/)?.[1];
      if(ready && req.method==='GET'){
        active();
        requireThat(frozen && req.headers.authorization==='Bearer '+keys.READ);
        const ref={...frozen.report,reference:ready,paths:scope.editor.writes.map(w=>w.path),inspection_package:registry.body.inspection_package};
        return reply(200,{binding:digest('local_services',s),...protectedInspection(ref,registry,frozen)});
      }
      const action=req.url.match(/^\/v1\/local\/live\/(review|verify)$/)?.[1];
      if(action && req.method==='POST'){
        requireThat(req.headers.authorization==='Bearer '+keys[action.toUpperCase()]);
        active();
        let size=0;const bufs=[];
        for await(const buf of req){size+=buf.length;requireThat(size<262144);bufs.push(buf);}
        const {request:r,dispatch_mac}=JSON.parse(Buffer.concat(bufs));
        requireThat(r.action===action && hex(r.intent) && hex(r.reference) && r.order===p.order
          && r.scope===sha('clade/scope/v2\n'+encode(scope)) && r.binding===digest('local_services',s)
          && equal(r.service,scope.after_seal[action]) && equal(r.base,x.base)
          && r.expires_ms>Date.now() && r.started_ms<=Date.now() && equal(r.spec,acceptance.body));
        const repo=path.join(cfg.cache,r.reference);
        const view=action==='review'?inspection(repo,r,delivery):null;
        active();
        if(action==='verify' && registry.body.inspection_package){
          requireThat(frozen && hex(dispatch_mac) && equal(protectedInspection(r,registry,frozen).inspection,r.inspection));
          // Only the protected spool can resume a queued, never launched job.
          // The original dispatch tag is bound to the single grant.
          write(file(r.intent,'queued'),{request:r,dispatch_mac});
          return reply(201,{intent:r.intent,binding:r.binding});
        }
        write(file(r.intent,'request'),r);
        if(action==='verify')launch(r,dispatch_mac,repo);
        else write(file(r.intent,'inspection'),view);
        return reply(201,{intent:r.intent,binding:r.binding});
      }
      const id=req.url.match(/^\/v1\/local\/live\/receipts\/([0-9a-f]{64})$/)?.[1];
      requireThat(id && req.method==='GET' && req.headers.authorization==='Bearer '+keys.READ);
      const dest=file(id,'receipt');
      if(!fs.existsSync(dest))return reply(404,{});
      return reply(200,JSON.parse(read(dest,2097152)));
    }catch{return reply(400,{});}
  }).on('listening',()=>console.log('local checker ready')).listen(s.checker_port,'127.0.0.1')
    .on('listening',function(){
      // Only this private spool ingests signed reports. GET is strictly read-only.
      const timer=setInterval(()=>{
        for(const name of fs.readdirSync(directory)){
          const queued=name.match(/^([0-9a-f]{64})\.queued\.json$/)?.[1];
          if(queued && frozen && !fs.existsSync(file(queued,'restart')) && !fs.existsSync(file(queued,'receipt'))){
            try{
              const started=fs.existsSync(file(queued,'started'));
              if(started && (!hex(cfg.resume_unstarted) || !fs.existsSync(file(queued,'started-failure'))))continue;
              active();
              const {request:r,dispatch_mac}=JSON.parse(read(file(queued,'queued'),262144));
              const digest=requestId(r);
              if(started)requireThat(jsonFile(file(queued,'started')).request===digest);
              const slot=launchSlot(started,started && jsonFile(file(queued,'started-failure')),cfg.resume_unstarted,digest);
              if(!slot)continue;
              requireThat(r.intent===queued && r.action==='verify' && hex(r.reference) && r.order===p.order &&
                r.expires_ms>Date.now() && r.binding===digest('local_services',s) && r.scope===sha('clade/scope/v2\n'+encode(scope)));
              launch(r,dispatch_mac,path.join(cfg.cache,r.reference),slot);
            }catch{ /* Never retry a started or expired grant. */ }
          }
          const id=name.match(/^([0-9a-f]{64})\.report\.json$/)?.[1];
          if(!id||fs.existsSync(file(id,'receipt')))continue;
          try{
            const r=jsonFile(file(id,'request'));
            requireThat(r.intent===id && hex(r.reference) && r.service.principal!==registry.body.issuer);
            finish(r,review(path.join(cfg.cache,r.reference),r,jsonFile(file(id,'report')),pub,delivery));
          }catch{ /* no receipt for incomplete, rejected or expired reports */ }
        }
      },1000);
      this.once('close',()=>clearInterval(timer));
    });
}
if(require.main===module){
  try{
    const [cmd,file]=process.argv.slice(2);
    if(cmd==='delivery-challenge')process.stdout.write(bytes('delivery_review',jsonFile(file)));
    else if(cmd==='challenge')process.stdout.write(bytes('experiment_review',jsonFile(file)));
    else{requireThat(cmd==='serve');run(file);}
  }catch{console.error('invalid checker configuration');process.exitCode=2;}
}
module.exports={poolConfig,inspection,review,receipt,evidence,bytes,run,protectedInspection,neverSpawned,launchSlot,startChecker};
