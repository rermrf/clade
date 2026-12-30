// Disposable service. Real Git, protected checks, immutable artifact bytes,
// environment-specific installs. Only the GitHub REST surface is emulated.
const http=require('node:http');
const fs=require('node:fs');
const {execFileSync,spawnSync}=require('node:child_process');
const {createHash}=require('node:crypto');
const assert=require('node:assert/strict');
const hash=v=>createHash('sha256').update(v).digest('hex');
const git=(...a)=>execFileSync('git',['-c','user.name=Lab','-c','user.email=lab@example.invalid',...a],
  {encoding:'utf8',env:{PATH:process.env.PATH},timeout:3000,stdio:['ignore','pipe','pipe']}).trim();
const logs=new Map();
function test(file,step,scope,log) {
  const result=spawnSync(process.execPath,['/lab/verify.cjs',file,step,scope],{env:{},timeout:1500,encoding:'utf8',maxBuffer:4096});
  const exit=result.status??-1;
  const message=result.stderr?.trim()===step+': check failed'?result.stderr.trim():exit?'process failed':'passed';
  if(!logs.has(log))logs.set(log,[]);
  logs.get(log).push({step,scope,exit,message});return exit;
}
const path='src/tasks/sample.json';
const repo={id:17,full_name:'lab/tasks'};
process.chdir(fs.mkdtempSync('/tmp/lab-'));
git('init','--initial-branch=main');fs.mkdirSync('src/tasks',{recursive:true});
fs.writeFileSync(path,'{}');git('add',path);git('commit','-qm','empty config');
const prs=new Map(),artifacts=new Map(),receipts=new Map();
const live={preview:null,production:null};
let fault='',merges=0,installs=0;
function open(number,all){
  const base=git('rev-parse','main');
  git('checkout','-qb','branch-'+number);
  const bytes=JSON.stringify({columns:['title','status'],all,filter:'open',version:number});
  fs.writeFileSync(path,bytes);git('commit','-qam','export config');
  const head=git('rev-parse','HEAD');git('checkout','-q','main');
  const p={number,base,head,file:hash(bytes),merged:false};prs.set(number,p);return p;
}
function checks(p){
  const bytes=git('show',p.head+':'+path);
  fs.writeFileSync('candidate',bytes);
  const valid=test('candidate','build',p.scope,'check-'+p.head)===0;
  const check={id:62,name:'clade/verify-v1',status:'completed',conclusion:valid?'success':'failure',
    app:{id:fault==='app'?100:52},head_sha:fault==='stale-ci'?p.base:p.head,
    external_id:`clade-v1:${p.card}:${p.base}:${hash(bytes)}`};
  const check_runs=fault==='no-ci'?[]:fault==='ambiguous'?[check,check]:[check];
  return {total_count:check_runs.length,check_runs};
}
function build(commit){
  const bytes=git('show',commit+':'+path);
  const file_sha256=hash(bytes);
  const artifact=hash(bytes+'\n');
  if(!artifacts.has(artifact)) {
    fs.writeFileSync(artifact,bytes+'\n',{flag:'wx'});
    artifacts.set(artifact,commit);
  }
  const scope=[...prs.values()].find(p=>p.commit===commit).scope;
  const exit=test(artifact,'build',scope,'build-'+commit);
  return {commit:fault==='build'?git('rev-parse',commit+'^2'):commit,artifact,file_sha256,
    suite:'csv-v1',scope,exit,log:'build-'+commit,changes:[fault==='delete'?'delete':'update']};
}
function install(op){

  const {environment:env,artifact,intent,commit}=op;
  assert.ok(['preview','production'].includes(env));
  assert.ok(!receipts.has(intent));
  if(fault==='refuse' || Date.now()>=op.expires_ms || live[env]!==op.previous) {
    receipts.set(intent,{not_applied:op,reason:'precondition_failed'});
    throw Error('declined');
  }
  installs++;
  assert.equal(artifacts.get(artifact),commit);assert.equal(hash(fs.readFileSync(artifact)),artifact);
  fs.copyFileSync(artifact,env);
  if(fault==='smoke') fs.rmSync(env+'.ready',{force:true});else fs.writeFileSync(env+'.ready','ok');
  live[env]=intent;
  const applied_ms=Date.now();
  const scope=[...prs.values()].find(p=>p.commit===commit).scope;
  const verify=step=>test(env,step,scope,'test-'+intent);
  const r={operation:op,applied_ms,installed_sha256:hash(fs.readFileSync(env)),suite:'csv-v1',log:'test-'+intent,
    smoke_exit:verify('smoke'),a1_exit:verify('a1'),a2_exit:verify('a2')};
  receipts.set(intent,r);return r;
}
function handle(url,method,v){
  if(url==='/control') {
    fault=v.fault||'';
    if(v.log)return logs.get(v.log);
    if(v.create) return open(v.create,v.all===true);
    if(v.card) Object.assign(prs.get(v.pr),{card:v.card,scope:v.scope});
    return {merges,installs,live,main:git('rev-parse','main'),
      preview:live.preview&&hash(fs.readFileSync('preview')),production:live.production&&hash(fs.readFileSync('production'))};
  }
  if(url==='/repos/lab/tasks/branches/main') return {name:'main',protected:true,commit:{sha:fault==='base'?'0'.repeat(40):git('rev-parse','main')}};
  if(url.endsWith('/protection/required_status_checks'))return {strict:fault!=='strict',checks:[{context:'clade/verify-v1',app_id:52}]};
  const pull=url.match(/^\/repos\/lab\/tasks\/pulls\/(\d+)(.*)$/);
  if(pull){
    const p=prs.get(Number(pull[1]));
    if(pull[2]==='/files?per_page=100')return [{filename:path,status:'modified'}];
    if(pull[2]==='/reviews?per_page=100')return [
      {id:58,user:{id:fault==='blocking'?72:51},state:'CHANGES_REQUESTED',commit_id:p.base},
      {id:61,user:{id:51},state:'APPROVED',
      commit_id:fault==='review'?p.base:p.head,body:'Clade-Base: '+p.base}];
    if(pull[2]==='/merge' && method==='PUT') {
      merges++;
      assert.equal(git('rev-parse','main'),p.base);assert.equal(v.sha,p.head);assert.equal(v.merge_method,'merge');
      assert.equal(p.merged,false);
      git('merge','--no-ff','-m',v.commit_message,p.head);
      p.commit=git('rev-parse','HEAD');p.merged=true;
      return {merged:true,sha:p.commit};
    }
    assert.equal(pull[2],'');
    return {state:p.merged?'closed':'open',number:p.number,user:{id:5},merged:p.merged,merged_by:{id:53},
      merge_commit_sha:p.commit,mergeable:true,mergeable_state:'clean',draft:false,changed_files:1,
      head:{sha:fault==='head'?p.base:p.head},base:{ref:'main',repo,sha:p.base}};
  }
  const sha=url.split('/')[5];
  if(url.startsWith('/repos/lab/tasks/commits/')){
    if(url.includes('check-runs'))return checks([...prs.values()].find(p=>p.head===sha));
    return {sha,parents:git('show','-s','--format=%P',sha).split(' ').map(sha=>({sha})),
      commit:{message:fault==='conflict'?'other':git('show','-s','--format=%B',sha)}};
  }
  if(url.startsWith('/v1/17/builds/'))return build(url.split('/').at(-1));
  if(url.startsWith('/v1/17/operations/')){
    if(method==='PUT')return install(v);
    if(fault==='unavailable')throw Error('no conclusive answer');
    const receipt=receipts.get(url.split('/').at(-1));
    return fault==='wrong-artifact'?{...receipt,installed_sha256:'0'.repeat(64)}:receipt;
  }
  throw Error('unknown request');
}
http.createServer(async(req,res)=>{
  if(req.url==='/health')return res.end('ok');
  const key=req.url==='/control'?'CONTROL':req.url.startsWith('/repos/')?'GITHUB':'GATEWAY';
  const token=process.env['CLADE_LAB_'+key];
  if(!token||req.headers.authorization!==`Bearer ${token}`)return res.writeHead(403).end();
  try {
    let body='';for await(const part of req){body+=part;if(body.length>16384) throw Error('size');}
    const value=handle(req.url,req.method,JSON.parse(body||'{}'));
    const timeout=fault==='timeout'&&req.method==='PUT';
    const reply=()=>res.writeHead(200,{'Content-Type':'application/json'}).end(JSON.stringify(value));
    if(timeout)setTimeout(reply,4000);else reply();
  }catch{res.writeHead(409).end();}
}).listen(8080,'0.0.0.0');
