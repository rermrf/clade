// Trusted, fixed-source contrast projects only. Never pass a candidate,
// command or workspace to these compiler probes.
'use strict';
const fs=require('node:fs'),path=require('node:path'),os=require('node:os');
const assert=require('node:assert/strict'),crypto=require('node:crypto');
const {execFileSync}=require('node:child_process');
const hash=b=>crypto.createHash('sha256').update(b).digest('hex');
const safe=Object.fromEntries(Object.entries(process.env).filter(([k])=>/^(PATH|WINDIR|SYSTEMROOT|TEMP|TMP|PATHEXT)$/i.test(k)));
let root;
const sources=require('./editor/sources.cjs');
let product;
let installed;
let inputs;
const file=name=>path.join(root,name);
const run=(cmd,args,input,extra={})=>execFileSync(cmd,args,{cwd:root,env:{...safe,...extra},input,windowsHide:true,timeout:90000,maxBuffer:32*1024*1024});
const image='sha256:baccf1d445c2dd8833d26b0ae08d33f408594838fbb2d84c9383063bef3b5405';
function guest(code,bytes){
  const endpoint=process.env.CLADE_MATRIX_ENDPOINT;
  assert.match(endpoint,/^(npipe:\/\/\/\/\.\/pipe\/|unix:\/\/\/)/);
  const pre="const fs=require('node:fs'),assert=require('node:assert/strict');const installed='/tmp/installed';fs.writeFileSync(installed,fs.readFileSync(0),{mode:0o500});const bytes=fs.readFileSync(installed);assert.equal(require('node:crypto').createHash('sha256').update(bytes).digest('hex'),'"+hash(bytes)+"');";
  return JSON.parse(run('docker',['--host',endpoint,'run','--rm','-i','--pull=never','--network=none','--cap-drop=ALL','--read-only','--security-opt=no-new-privileges','--pids-limit=64','--memory=256m','--cpus=1','--user=1000:1000','--tmpfs=/tmp:exec,uid=1000,gid=1000,size=32m','--entrypoint=/usr/bin/timeout',image,'15','node','-e',pre+code],bytes));
}
const observations={};
function report(name,artifact,results,toolchain,inputs){
  product=artifact;
  observations[name]={artifact:hash(artifact),bytes:artifact.length,toolchain,inputs:hash(JSON.stringify(inputs)),results};
}
function csv(){
  const verifier=fs.readFileSync(path.join(__dirname,'../../m5/verify.cjs'),'utf8');
  for(const scope of [inputs.all?'all_filtered':'current_page']){
    const cfg=Buffer.from(JSON.stringify(inputs));if(installed)assert.deepEqual(installed,cfg);
    const results=guest("fs.writeFileSync(installed+'.ready','');fs.writeFileSync('/tmp/verify.cjs',"+JSON.stringify(verifier)+");const result={};for(const check of ['A1','A2','SMOKE']){const r=require('node:child_process').spawnSync('node',['/tmp/verify.cjs',installed,check.toLowerCase(),'"+scope+"'],{timeout:900});result[check]={kind:'exit',value:r.status};}console.log(JSON.stringify(result))",cfg);
    report('csv-'+scope,cfg,results,image,[hash(verifier),scope]);
  }
}
function go(){
  // Cross compilation of these two literals has no plug-ins, generators or
  // build scripts. Only a networkless Linux guest executes the output.
  const env={GOENV:'off',GOTOOLCHAIN:'local',GOPROXY:'off',GOSUMDB:'off',GOOS:'linux',GOARCH:'amd64',CGO_ENABLED:'0',GOPATH:file('deps'),GOCACHE:file('cache'),GOWORK:'off'};
  const version=run('go',['version'],undefined,env).toString().trim();
  assert.match(version,/go1\.26\.1 /);
  const files=inputs;
  if(!installed){
  for(const [name,data] of Object.entries(files))fs.writeFileSync(file(name),data,{flag:'wx'});
  run('go',['build','-mod=readonly','-buildvcs=false','-p','2','-trimpath','-ldflags=-s -w','-o','catalog','.'],undefined,env);
  }
  const bytes=installed||fs.readFileSync(file('catalog'));
  const results=guest("const server=require('node:child_process').spawn(installed,[],{env:{}});(async()=>{try{const get=url=>fetch('http://127.0.0.1:8200'+url);let response;for(let i=0;i<50&&!response;i++){try{response=await get('/books?title=Rivers')}catch{await new Promise(resolve=>setTimeout(resolve,10))}}assert.equal((await get('/books')).status,400);assert.equal((await get('/unknown')).status,404);const data=await response.json();assert.equal(data.title,'Rivers');console.log(JSON.stringify({fields:{kind:'members',value:Object.keys(data).sort()},status:{kind:'count',value:response.status}}))}finally{server.kill()}})()",bytes);
  report('go',bytes,results,version,files);
}
function site(){
  const compiler=process.env.CLADE_MATRIX_TS;
  assert.equal(hash(fs.readFileSync(compiler)),'569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39');
  const ts=require(compiler);assert.equal(ts.version,'6.0.3');
  const files=inputs;
  for(const [name,data] of Object.entries(files))fs.writeFileSync(file(name),data,{flag:'wx'});
  const program=ts.createProgram(Object.keys(files).map(file),{types:[],strict:true,target:ts.ScriptTarget.ES2022,module:ts.ModuleKind.CommonJS,outDir:file('out'),rootDir:root,noEmitOnError:true});
  const diagnostics=ts.getPreEmitDiagnostics(program);
  assert.equal(diagnostics.length,0);
  if(!installed)assert.equal(program.emit().emitSkipped,false);
  const assets=installed?JSON.parse(installed):Object.fromEntries(fs.readdirSync(file('out')).sort().map(f=>[f,fs.readFileSync(file('out/'+f),'utf8')]));
  assert.deepEqual(Object.keys(assets),['main.js','route.js']);
  const bytes=Buffer.from(JSON.stringify(assets));
  if(installed)assert.equal(hash(installed),hash(bytes));
  const results=guest("const assets=JSON.parse(bytes);for(const name of ['main.js','route.js'])fs.writeFileSync('/tmp/'+name,assets[name]);const {show}=require('/tmp/main.js');assert.equal(show('/missing'),'404');console.log(JSON.stringify({route:{kind:'text',value:show('/catalog')},assets:{kind:'count',value:Object.keys(assets).length}}))",bytes);
  results.types={kind:'exit',value:Number(diagnostics.some(d=>d.category===ts.DiagnosticCategory.Error))};
  results.warnings={kind:'count',value:diagnostics.length};
  report('typescript',bytes,results,'TypeScript '+ts.version,files);
}
// Never interpret a candidate blob on the host. Reject any departure from
// these pinned inputs before invoking the host's compiler.
function execute(name,parts,artifact){
  const expected=sources(name);
  if(parts){
    const parsed=parts.map((p,i)=>{
      const lines=p.toString('utf8').trimEnd().split('\n');
      const line=lines.at(-1);
      assert.match(line,/^module\.exports\.inputs=\[.*\];$/);
      const values=JSON.parse(line.slice('module.exports.inputs='.length,-1));
      assert.deepEqual(values,Object.entries(expected).filter((_,n)=>n%2===i));
      return values;
    });
    inputs=Object.fromEntries(parsed[0].flatMap((v,i)=>parsed[1][i]?[v,parsed[1][i]]:[v]));
    assert.deepEqual(inputs,expected);
  }else inputs=expected;
  installed=artifact;product=undefined;
  root=fs.mkdtempSync(path.join(os.tmpdir(),'clade-contrast-'));
  try{
    if(name==='go')go();else if(name==='typescript')site();else csv();
    return {bytes:product,record:observations[name]};
  }finally{fs.rmSync(root,{recursive:true,maxRetries:3});}
}
module.exports=execute;
if(require.main===module){
  for(const name of ['csv-current_page','csv-all_filtered','typescript','go'])execute(name);
  process.stdout.write(JSON.stringify(observations));
}
