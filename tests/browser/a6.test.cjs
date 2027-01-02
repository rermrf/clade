'use strict';
const test=require('node:test'),assert=require('node:assert/strict');
const fs=require('node:fs'),os=require('node:os'),path=require('node:path'),crypto=require('node:crypto');
const http=require('node:http'),net=require('node:net'),{once}=require('node:events');
const {execFileSync}=require('node:child_process');
const {response,stream,sign}=require('./a6-provider.cjs');
const {select}=require('../../infra/a6/cli.cjs');
const {Ledger}=require('../../infra/a6/ledger.cjs');
const {serve}=require('../../infra/a6/gateway.cjs');
const {checkBody,post,result,decode,transport}=require('../../infra/a6/responses.cjs');
const {sha,canonical,encode,message,tag,approve,permitId,hold,charge,checkPolicy}=require('../../infra/a6/policy.cjs');
const {git}=require('../../infra/a6/blind.cjs');
const checker=require('../../infra/a6/checker.cjs');
const contract=JSON.parse(execFileSync(process.env.CLADE_TEST_AGENTD||path.resolve('target/debug/clade-agentd'+(process.platform==='win32'?'.exe':'')),
  ['experiment-contract'],{windowsHide:true}));
const text=JSON.stringify({decision:{action:'stop'}});
const good=()=>response({model:contract.model,max_output_tokens:4096},text);

function fixture(t,live=false,termsOverride={},compatible,delivery=false){
  const dir=fs.mkdtempSync(path.join(os.tmpdir(),'clade-a6-'));
  const file=p=>path.join(dir,p);
  const handles=[];
  t.after(()=>{
    for(const db of handles)db.close();
    assert.equal(path.dirname(fs.realpathSync(dir)),fs.realpathSync(os.tmpdir()));
    assert.match(path.basename(dir),/^clade-a6-[a-zA-Z0-9]{6}$/);
    fs.rmSync(dir,{recursive:true});
  });
  const write=(p,v)=>{fs.writeFileSync(file(p),typeof v==='string'||Buffer.isBuffer(v)?v:JSON.stringify(v));return file(p);};
  const key=crypto.randomBytes(48),box='external-tests',expires_ms=Date.now()+300000;
  const price={currency:'USD',version:'example',until:expires_ms,input:400000,cached:100000,output:1600000,fixed:0};
  const account={witness:file('witness/project'),project:'proj_example',source:'real',currency:'USD',
    input:204800,output:32768,limit:134352,rpm:8,tpm:300000};
  fs.mkdirSync(file('witness'));fs.mkdirSync(file('books'));
  const cfg={account,ledger:file('books/db'),directory:dir,contract:write('contract',contract)};
  if(compatible){
    const model='test-model',endpoint=require('../../infra/a6/compatible.cjs').endpoint(compatible,model);
    Object.assign(cfg,{compatible,model});
    Object.assign(account,{model,provider:compatible.id,endpoint,protocol:compatible.protocol});
    Object.assign(termsOverride,{model,compatible,endpoint,protocol_evidence:sha('offline')});
  }
  const identities={};
  if(delivery){
    cfg.purpose=account.purpose='delivery';
    for(const role of ['b1','b2','attestor','verifier','reviewer','ci']){
      const pair=crypto.generateKeyPairSync('ed25519');
      identities[role]={...pair,pub:Buffer.from(pair.publicKey.export({format:'jwk'}).x,'base64url')};
    }
  }
  const config=write('config',cfg);
  const metadata={workspace:'library',repo_id:'local-books',order:'work-1',processors:sha('suite'),data_class:'public',
    base:{algorithm:'sha1',value:'f'.repeat(40)},suite:sha(box),region:'test',retention:'approved',destruction:'after',
    identity:sha('no-secret'),generation:1,port:18080,proxy_key:sha(key),price,single:16794,total:134352,expires_ms,receipt_key:sha('host')};
  const terms={model:contract.model,tier:'default',identity:metadata.identity,project:account.project,price,
    endpoint:contract.endpoint,until:expires_ms,max_output_tokens:4096,envelope_bytes:24576,extra_tokens:1024,
    tokens_per_byte:1,usage:'responses-usage/v1',token_evidence:sha('test bound'),price_evidence:sha('test price'),
    reconciliation:sha('test id'),retention_evidence:sha('test retention'),...termsOverride};
  metadata.reviewer=sha('test reviewer');metadata.terms=sha(JSON.stringify(terms));write('terms.json',terms);
  if(delivery){
    metadata.reviewer=identities.reviewer.pub.toString('hex');
    metadata.authority=Object.fromEntries(['b1','b2','attestor','verifier'].map(k=>[k,identities[k].pub.toString('hex')]));
    metadata.task='Offline contract only';
  }
  const p=select('template',config,write('meta',metadata)),x=p.delivery||p.experiment;
  if(!live){
    delete x.terms;delete x.reviewer;
    Object.assign(account,{source:'synthetic',project:'offline'});
    Object.assign(x,{source:'synthetic',route:'loopback',region:'local',retention:'none',project:'offline',identity:'offline'});
    Object.assign(p,{outbound:false,origin:'fixture',provider:'synthetic',fee_micros:0,destination:x.route,retention:x.retention,region:x.region});
  }
  const policy=permitId(p);
  const scope={mode:'local',model_permit:p,model_policy_ref:policy,base:x.base,
    ranges:{read:['src/lib.rs','src/normalize.rs','src/types.rs'],compile:['Cargo.lock','Cargo.toml','src/lib.rs','src/normalize.rs','src/types.rs','tests/protected.rs']},
    editor:{toolchain:{processors:{test:{id:'rust'}}},writes:[{path:'src/lib.rs',ops:['modify']},{path:'src/normalize.rs',ops:['add']}]},mandatory:[],
    optional:[{source:{kind:'section'},byte_range:[0,10]}]};
  if(delivery){
    scope.data_policy={class:p.data_class,inference_outbound:true};
    scope.editor.snapshot={source_ref:'local-source'};
    scope.processors_digest=p.processors;
  }
  write('scope.json',scope);
  write('black-box.rs',box);
  write(delivery?'active-'+policy+'.json':'active.json',{policy,generation:1,suite:x.suite});
  write('proxy-'+policy+'.key',key);
  const record={permit:p,scope_digest:sha('clade/scope/v2\n'+encode(scope)),development:sha('order')};
  if(live){
    for(const role of ['B1','B2']){
      const {privateKey,publicKey}=identities[role.toLowerCase()]||crypto.generateKeyPairSync('ed25519');
      write(role+'.pub',Buffer.from(publicKey.export({format:'jwk'}).x,'base64url'));
      record[role]=crypto.sign(null,message(role,record),privateKey).toString('hex');
    }
  }else sign(record,dir,contract);
  write(policy+'.json',record);write('config',{...cfg,policy});
  const a=approve(dir,policy,contract,live);
  const envelope=(call,edit=()=>{})=>{
    const f={protocol:p.adapter,call_id:call,origin:p.origin,goal:delivery?x.task:contract.task,instructions:contract.developer[1],
      method:'turn/start',test:'rust',seq:0,issued:[],remaining:{turns:7,tests:3,output_bytes:4096},
      files:[],inputs:[],available:scope.optional,selected:[],writes:scope.editor.writes,diagnostic:{},review:{},patch:'',
      draft:sha('draft'),round:1,previous:record.scope_digest,thread:'logical'};
    edit(f);
    const wire=canonical(f);
    const input=[...contract.developer,wire].map((text,i)=>({type:'message',role:i===2?'user':'developer',content:[{type:'input_text',text}]}));
    const body={model:x.model,stream:true,input,tools:[],tool_choice:'none',parallel_tool_calls:false,
      store:false,service_tier:'default',max_output_tokens:x.output,
      text:{format:{name:'codex_output_schema',type:'json_schema',strict:true,schema:contract.schema}}};
    const raw=canonical(compatible?.protocol==='chat'?require('../../infra/a6/compatible.cjs').chatBody(body):body);
    const context={order:record.development,stop_ms:expires_ms,wire:sha(wire),fence:{epoch:1},
      context:{policy:x,scope:record.scope_digest,thread:f.thread,round:1,previous:f.previous,draft:f.draft,
        ...(delivery?{reservation:{input:x.input,output:x.output,fee_micros:hold(x),source:'real'}}:{}),
        parts:sha((delivery?'clade/delivery_parts/v2\n':'clade/experiment_parts/v2\n')+encode(f.inputs.map(i=>i.reference)))}};
    const intent={context,client_request:'clade-'+call,physical_thread:'thread',physical_turn:'turn',process:sha('pid'),
      body_sha256:sha(raw),input_bytes:Buffer.byteLength(raw)};
    return {raw,ticket:[call,'thread','turn',intent.process,context],intent};
  };
  function open(){
    Ledger.init(cfg.ledger,account);
    const db=new Ledger(cfg.ledger);handles.push(db);return db;
  }
  function proof(id,intent){
    const usage={input:3200,output:100,cached:100,reasoning:0};
    const {context,...fields}=intent;
    const fact={...fields,call_id:id,price:x.price.version,fee_micros:charge(x.price,usage),tier:x.tier,source:x.source,
      binding:sha(canonical(context)),request:'req_'+id,response:'resp_'+id,item:'msg_'+id,identity:x.identity,project:x.project,
      meter:p.meter,status:'completed',model:x.model,reply_sha256:sha(text),output_bytes:text.length,observed_ms:Date.now(),usage};
    return {fact,tag:tag(key,policy,intent.body_sha256,fact,text.length)};
  }
  return {a,x,p,dir,write,file,open,proof,policy,account,cfg,config,envelope,identities};
}
test('formal Local grant has independent roles, billing witness and no conversion from A6',t=>{
  const {a,x,p,dir,write,open,proof,policy,config,envelope,identities}=fixture(t,true,{},undefined,true);
  const {challenge}=require('../../infra/a6/witness.cjs');
  const {raw,ticket,intent}=envelope('formal');
  checkBody(raw,contract,a,ticket);
  assert.throws(()=>checkBody(canonical({...JSON.parse(raw),tools:['shell']}),contract,a,ticket));
  assert.throws(()=>checkPolicy({...p,experiment:x},contract,true));
  assert.throws(()=>checkPolicy({...p,delivery:{...x,purpose:'experiment'}},contract,true));
  assert.throws(()=>checkPolicy({...p,delivery:{...x,source:'synthetic'}},contract,true));
  assert.throws(()=>checkPolicy({...p,delivery:{...x,reviewer:x.authority.attestor}},contract,true));
  assert.throws(()=>checkPolicy({...p,delivery:{...x,authority:{...x.authority,verifier:x.authority.b1}}},contract,true));
  assert.ok(message('B1',a.record).toString().startsWith('clade/delivery/B1/v1'));
  const book=open();
  assert.equal(select('check',config).outbound,false);
  assert.throws(()=>select('serve',config,'disabled'),/disabled/);
  const held=book.reserve(a,'formal',intent);book.mark('formal',held,()=>{});
  const receipt=proof('formal',intent);
  const f=receipt.fact;
  assert.equal(f.witness,undefined);
  const observation=Object.fromEntries(['project','identity','model','tier','client_request','request','response','body_sha256','reply_sha256','usage','price','fee_micros'].map(k=>[k,f[k]]));
  const independent={observation,evidence_sha256:sha('offline independent evidence')};
  assert.throws(()=>challenge(policy,f,{observation}));
  assert.throws(()=>challenge(policy,{...f,fee_micros:0},independent));
  assert.throws(()=>challenge(policy,{...f,source:'synthetic'},independent));
  const attestation=challenge(policy,f,independent);
  const signature=crypto.sign(null,attestation.message,identities.attestor.privateKey);
  assert.ok(!crypto.verify(null,attestation.message,identities.verifier.publicKey,signature));
  assert.ok(!crypto.verify(null,challenge(sha('other'),f,independent).message,identities.attestor.publicKey,signature));
  const receipts=path.join(dir,'independent');
  fs.mkdirSync(receipts);
  write('independent/'+policy+'-'+f.body_sha256+'.json',{provider_record:attestation.provider_record,signature:signature.toString('hex')});
  if(process.env.CLADE_DELIVERY_VECTOR==='yes'){
    // Test-only cross-language signatures, no persistent grants or network.
    const sign=(role,domain,fact)=>crypto.sign(null,Buffer.from(checker.bytes(domain,fact)),identities[role].privateKey).toString('hex');
    const fields={request_digest:sha(raw),statement:sha('checked')};
    const evidence={...fields,signature:sign('verifier','delivery_verification',fields)};
    const ci={...fields,signature:sign('ci','delivery_ci',fields)};
    write('contract-vector.json',{record:a.record,scope:a.scope,intent,receipt,evidence,ci,ciKey:identities.ci.pub.toString('hex')});
    const env={...process.env,CLADE_MODEL_PERMITS:dir,CLADE_DELIVERY_RECONCILIATIONS:receipts};
    delete env.CLADE_PUBLICATION_LIVE_BINDING;
    const output=execFileSync('cargo',['test','--locked','--offline','-p','clade-store','--lib',
      'signed_delivery_interop','--','--ignored','--test-threads=1'],{env,windowsHide:true,encoding:'utf8',timeout:180000});
    assert.match(output,/3 passed; 0 failed/);
  }
  book.unknown('formal','reset',{});assert.throws(()=>book.capacity(a),/pending/);
  book.settle(a,'formal',held,receipt,true);
  assert.equal(book.get('formal').state,'discarded');
  write('active-'+policy+'.json',{policy,generation:2,suite:x.suite});
  assert.throws(()=>approve(dir,policy,contract,true),/revoked/);
});
test('checker propagates only the pinned Rust pool image to the cold job',()=>{
  const image=sha('test-pool'),scope={editor:{toolchain:{processors:{verify:{recipe:'rust_cli_pool',image_digest:image}}}}};
  const pinned={CLADE_RUST_POOL_IMAGE:image};
  assert.deepEqual(checker.poolConfig(scope,{...pinned,OTHER:'unused'}),pinned);
  assert.throws(()=>checker.poolConfig(scope,{}),/pool_not_registered/);
  assert.throws(()=>checker.poolConfig(scope,{CLADE_RUST_POOL_IMAGE:sha('other')}),/pool_not_registered/);
  scope.editor.toolchain.processors.verify.recipe='rust_workspace';
  assert.deepEqual(checker.poolConfig(scope,pinned),{});
});
test('no-network real-shape preflight, no implicit activation, incompatible identities',t=>{
  const {config,write,p,policy,a,dir}=fixture(t,true);
  assert.equal(select('plan',config,write('permit',p)).worst,134352);
  assert.equal(select('challenge',write('draft',a.record)).permit,policy);
  select('init',config);
  assert.equal(select('check',config).outbound,false);
  assert.throws(()=>select('serve',config,'wrong'),/disabled/);
  assert.throws(()=>approve(dir,policy,contract,false));
  write(policy+'.json',{...a.record,B2:a.record.B1});
  assert.throws(()=>select('check',config),/unauthorized/);
  write(policy+'.json',a.record);write('black-box.rs','modified');
  assert.throws(()=>select('check',config),/revoked/);
  write('contract',{...contract,schema:{}});
  assert.throws(()=>select('check',config),/unexpected_client/);
});
test('even approved terms require a finite millisecond timestamp',t=>{
  assert.throws(()=>fixture(t,true,{until:'Infinity'}),/unverified_terms/);
});
test('compatible providers pin identity, account, HTTPS destination and one protocol',async t=>{
  const {endpoint}=require('../../infra/a6/compatible.cjs');
  for(const protocol of ['responses','chat']){
    const c={id:'dedicated',base_url:'https://test.invalid:8443/v1',protocol};
    const {x,a,config,write,envelope,cfg,open}=fixture(t,true,{},c);
    const {raw,ticket}=envelope('dry');
    checkBody(raw,contract,a,ticket);
    assert.equal(a.record.permit.provider,'dedicated');
    assert.throws(()=>checkBody(canonical({...JSON.parse(raw),tools:[{}]}),contract,a,ticket));
    const opts=transport(x,'clade-dry',raw,'no-secret');
    assert.equal(opts.hostname,'test.invalid');
    assert.equal(opts.port,8443);
    assert.equal(opts.path,protocol==='chat'?'/v1/chat/completions':'/v1/responses');
    assert.equal(opts.headers['OpenAI-Project'],undefined);
    const book=open();book.capacity(a);
    assert.equal(select('check',config).outbound,false);
    write('config',{...cfg,policy:a.policy,model:'fallback'});
    assert.throws(()=>select('check',config),/account_mismatch/);
    for(const base_url of ['http://test.invalid/v1','https://api.openai.com/v1','https://user@test.invalid/v1',
      'https://test.invalid/v1?query','https://test.invalid/v1/..','https://test.invalid/v1#foo']){
      assert.throws(()=>endpoint({...c,base_url},x.model));
    }
    assert.throws(()=>endpoint({...c,id:'openai'},x.model));
    if(protocol!=='chat')continue;
    const response={object:'chat.completion',id:'chatcmpl-test',model:x.model,service_tier:'default',
      choices:[{index:0,finish_reason:'stop',message:{role:'assistant',content:text}}],
      usage:{prompt_tokens:200,completion_tokens:30,total_tokens:230,prompt_tokens_details:{cached_tokens:0},
      completion_tokens_details:{reasoning_tokens:0}}};
    const port=await local(t,(req,res)=>{assert.equal(req.url,'/v1/chat/completions');
      assert.equal(req.headers.authorization,undefined);
      res.writeHead(200,{'content-type':'application/json','x-request-id':'req_42'}).end(JSON.stringify(response));});
    const run=()=>post({x:{...x,source:'synthetic'}},'c',raw,undefined,{},undefined,port);
    assert.equal((await run()).item,'choice_0');
    response.choices[0].finish_reason='length';assert.equal((await run()).usable,false);
    response.choices[0].finish_reason='stop';response.choices[0].message.tool_calls=[{}];
    assert.equal((await run()).usable,false);
    delete response.choices[0].message.tool_calls;
    response.store=true;assert.equal((await run()).usable,false);delete response.store;
    response.usage.cache_creation_input_tokens=2;await assert.rejects(run());delete response.usage.cache_creation_input_tokens;
    response.choices={0:response.choices[0],length:1};assert.equal((await run()).usable,false);
    const unknown=good();unknown.usage.cache_creation_input_tokens=1;
    assert.throws(()=>result(unknown,{...x,model:unknown.model},{}),/invalid_usage/);
    response.model='fallback';await assert.rejects(run());
  }
});
test('signed probe stops at first charged call and incompatible budgets fail before init',t=>{
  const {x,a,p,open,config,cfg,write,envelope,proof}=fixture(t,true,{},{
    id:'dedicated',base_url:'https://test.invalid/v1',protocol:'responses',probe:true});
  assert.throws(()=>checkPolicy({...p,receipt_key:x.identity},contract,true));
  assert.throws(()=>checkPolicy({...p,experiment:{...x,proxy_key:x.identity}},contract,true));
  write('config',{...cfg,account:{...cfg.account,limit:2000001}});
  assert.throws(()=>select('init',config));assert.equal(fs.existsSync(cfg.ledger),false);
  const book=open(),{intent}=envelope('unique');
  const held=book.reserve(a,'unique',intent);book.mark('unique',held,()=>{});
  book.settle(a,'unique',held,proof('unique',intent),false);
  assert.throws(()=>book.capacity(a),/request_limit/);
});
test('a read interrupts diff pagination on the same draft',()=>{
  const {advanceReview}=require('../../infra/a6/audit.cjs'),pages=[];
  const page={draft:'v',review:{page:0,page_sha256:'a',identity:{draft:'v',page_hashes:['a','b']}}};
  advanceReview(pages,page,true);
  assert.throws(()=>advanceReview(pages,page,true),/stale_diff/);
  advanceReview(pages,{draft:'v',review:{}},true);
  assert.throws(()=>advanceReview(pages,{draft:'v',review:{...page.review,page:1,page_sha256:'b'}},true),/stale_diff/);
  advanceReview(pages,page,true);
  assert.deepEqual(pages,['a']);
});
test('fixed provider, expiry, unapproved 12/8192, partial budget, and single/total price limits',t=>{
  const {p,x}=fixture(t);
  for(const [k,v] of Object.entries({input:8192,total_input:x.input,output:1,total_output:4096,total:134351,single:16793,
    rpm:1,tpm:30000,model:'fallback',route:'other',tier:'flex',generation:0,source:'real'})){
    assert.throws(()=>checkPolicy({...p,experiment:{...x,[k]:v}},contract,false),k);
  }
  assert.throws(()=>checkPolicy({...p,max_calls:12},contract,false));
  assert.throws(()=>checkPolicy(p,contract,false,p.expires_ms));
  assert.equal(hold(x),16794);
  assert.equal(charge(x.price,{input:3200,output:100,reasoning:90,cached:100}),1410);
});
test('real request options are provider-bound without opening a socket',t=>{
  const {x,a,envelope}=fixture(t,true);
  const {ticket,raw}=envelope('dry');
  checkBody(raw,contract,a,ticket);
  const opts=transport(x,'clade-dry',raw,'no-secret');
  assert.equal(opts.hostname,'api.openai.com');
  assert.equal(opts.servername,opts.hostname);
  assert.equal(opts.method,'POST');
  assert.equal(opts.path,'/v1/responses');
  assert.equal(opts.rejectUnauthorized,true);
  assert.equal(opts.agent,false);
  assert.equal(opts.headers['OpenAI-Project'],x.project);
  assert.equal(opts.headers['x-client-request-id'],'clade-dry');
  assert.equal(opts.headers.authorization,'Bearer no-secret');
  assert.throws(()=>transport(x,'clade-dry',raw,'no-secret',18082));
  assert.throws(()=>transport(x,'clade-dry',raw,'wrong'));
  assert.throws(()=>transport({...x,route:'other'},'clade-dry',raw,'no-secret'));
});
test('final disclosure rejects tools, wrong material, hidden paths, diagnostic logs or patch injection',t=>{
  const {a,envelope}=fixture(t);
  const {ticket,raw}=envelope('ok');
  checkBody(raw,contract,a,ticket);
  for(const change of [{tools:[{}]},{model:'other'},{store:true},{max_output_tokens:4097},{metadata:{}}]){
    assert.throws(()=>checkBody(canonical({...JSON.parse(raw),...change}),contract,a,ticket));
  }
  for(const change of [f=>f.files.push({path:'src/protected.rs'}),f=>f.inputs.push({reference:{source:'rules'},text:'unapproved'}),
    f=>f.selected.push({index:0,text:'secret'}),f=>f.diagnostic.log='secret',f=>f.extra='secret',f=>f.diagnostic.details='secret',f=>f.patch='secret',f=>f.goal='other']){
    const e=envelope('bad',change);
    assert.throws(()=>checkBody(e.raw,contract,a,e.ticket));
  }
});
test('SSE rejects inconsistent item phase/status, missing events, duplicate JSON and partial streams',t=>{
  const {x}=fixture(t);
  const full=stream(good());
  for(const data of [full.replace('"status":"completed"','"status":"incomplete"'),
    full.replace('"status":"in_progress"','"status":"failed"'),
    full.replace('"status":"in_progress"','"store":true,"status":"in_progress"'),
    full.replace('"status":"in_progress"','"model":"other","status":"in_progress"'),
    full.replace('"status":"completed"','"phase":"commentary","status":"completed"'),
    full.replace(/event: response.output_text.done[\s\S]*?\n\n/,'')]){
    assert.equal(result(decode(data,'text/event-stream',{}),x,{}).usable,false);
  }
  assert.throws(()=>decode(full.slice(0,full.indexOf('event: response.completed')),'text/event-stream',{}));
  assert.throws(()=>decode('{"key":0,"\\u006bey":1}','application/json',{}));
  for(const mutate of [r=>r.status='incomplete',r=>r.tools.push({type:'shell'}),r=>r.output.push({}),r=>r.output[0].content[0].type='refusal',
    r=>r.output[0].content[0].text='{"decision":{"action":"apply"}}',r=>r.output[0].content[0].text='x'.repeat(4097)]){
    const r=good();mutate(r);assert.equal(result(r,x,{}).usable,false);
  }
  assert.throws(()=>result({...good(),model:'other'},x,{}),/wrong_model/);
  assert.throws(()=>result({...good(),usage:{}},x,{}),/invalid_usage/);
});
async function local(t,handler){
  const s=http.createServer(handler);s.listen(0,'127.0.0.1');await once(s,'listening');
  t.after(()=>{s.closeAllConnections();s.close();});
  return s.address().port;
}
test('loopback Responses HTTP and split SSE, status codes, disconnect and abort, zero retries',async t=>{
  const {a,envelope}=fixture(t);
  const {raw}=envelope('local');
  let n=0,mode;
  const port=await local(t,(req,res)=>{
    n++;assert.equal(req.headers.authorization,undefined);assert.equal(req.url,'/v1/responses');
    if(mode==='lost')return req.socket.destroy();
    if(mode==='cancel')return;
    res.setHeader('x-request-id','req_test');
    if(typeof mode==='number'){res.writeHead(mode);return res.end();}
    res.setHeader('content-type',mode==='json'?'application/json':'text/event-stream');
    if(mode==='json')return res.end(JSON.stringify(good()));
    const data=stream(good());res.write(data.slice(0,200));res.end(data.slice(200));
  });
  for(mode of ['json','sse',401,429,500,503,'lost','cancel']){
    const ids={},signal=AbortSignal.timeout(mode==='cancel'?80:2000);
    const p=post(a,'clade-local',raw,signal,ids,undefined,port);
    if(mode==='json'||mode==='sse'){
      const r=await p;assert.equal(r.text,text);assert.equal(r.usable,true);assert.ok(ids.response.startsWith('resp_'));
    }else await assert.rejects(p,typeof mode==='number'?new RegExp('http_'+mode):undefined);
  }
  assert.equal(n,8);
});
test('stream disconnect preserves known correlation IDs without accepting a reply',async t=>{
  const {a,envelope}=fixture(t);
  const r=good(),ids={};
  const port=await local(t,(req,res)=>{
    res.writeHead(200,{'content-type':'text/event-stream','x-request-id':'req_broken'});
    res.write(stream(r).split('event: response.in_progress')[0],()=>setTimeout(()=>res.destroy(),30));
  });
  await assert.rejects(post(a,'clade-broken',envelope('broken').raw,AbortSignal.timeout(2000),ids,undefined,port));
  assert.deepEqual(ids,{request:'req_broken',response:r.id});
});
test('local cancellation preserves the creation ID before rejecting the request',async t=>{
  const {a,envelope}=fixture(t),r=good(),ids={},controller=new AbortController();
  const port=await local(t,(req,res)=>{
    res.writeHead(200,{'content-type':'text/event-stream','x-request-id':'req_cancel'});
    const start=stream(r).split('event: response.in_progress')[0].replaceAll('\n','\r\n');
    res.write(': heartbeat\r\n\r\n'+start.slice(0,-1));
    setTimeout(()=>res.write(start.slice(-1)),10);
  });
  const pending=post(a,'clade-cancel',envelope('cancel').raw,controller.signal,ids,undefined,port);
  for(let i=0;!ids.response&&i<50;i++)await new Promise(resolve=>setTimeout(resolve,10));
  const beforeAbort=ids.response;
  controller.abort();
  await assert.rejects(pending);
  assert.equal(beforeAbort,r.id);
  assert.deepEqual(ids,{request:'req_cancel',response:r.id});
});
test('only a fresh release can send, revoked or late caller cannot adopt; rejected output is still settled',async t=>{
  const {a,dir,open,policy,envelope,write}=fixture(t);
  const ledger=open();let requests=0;
  const port=await local(t,(req,res)=>{
    requests++;
    const r=good();r.status='incomplete';r.usage.output_tokens=0;r.usage.total_tokens=3200;
    res.writeHead(200,{'content-type':'application/json','x-request-id':'req_incomplete'});res.end(JSON.stringify(r));
  });
  const s=serve({ledger,policy,contract,dir,localPort:port},0);
  await once(s,'listening');t.after(()=>s.close());
  for(const call of ['no_release','expired','revoked','cut']){
    const {ticket,raw}=envelope(call),digest=sha(raw);
    const socket=net.connect(s.address().port,'127.0.0.1');
    const read=async()=>String((await once(socket,'data'))[0]);
    const done=once(socket,'close');
    socket.write(JSON.stringify({ticket,digest,permit:policy,nonce:crypto.randomUUID(),tag:tag(a.key,policy,digest,ticket)})+'\n');
    assert.equal((await read()).length,64);
    socket.write(raw+'\n');const ready=await read();
    if(call==='revoked')write('active.json',{generation:2});
    const until=Date.now()+(call==='expired'?-1:300);
    socket.write(JSON.stringify({until,ack:call==='no_release'?'0'.repeat(64):tag(a.key,policy,digest,{ready,until})})+'\n');
    socket.resume();await done;
    write('active.json',{policy,generation:1,suite:a.x.suite});
  }
  assert.equal(requests,1);
  assert.deepEqual(ledger.facts().map(r=>r.state),['not_sent','not_sent','not_sent','discarded']);
  assert.equal(ledger.get('cut').cost,1250);
  assert.ok(fs.existsSync(path.join(dir,'observed-'+envelope('cut').intent.body_sha256+'.json')));
});
test('shared worst-case balance required before first dispatch, no double reservation, 9th fails',t=>{
  const {a,open,envelope,proof,account}=fixture(t);
  const db=open();
  for(let n=0;n<8;n++){
    const id='call'+n,{intent}=envelope(id);
    const binding=db.reserve(a,id,intent);
    assert.equal(db.reserve(a,id,intent),false);
    assert.throws(()=>db.reserve(a,'other'+n,envelope('other'+n).intent),/pending/);
    db.mark(id,binding,()=>{});
    assert.throws(()=>db.mark(id,binding,()=>{}));
    const cert=proof(id,intent);
    assert.equal(db.settle(a,id,binding,cert),true);
    assert.equal(db.settle(a,id,binding,cert),false);
  }
  assert.throws(()=>db.reserve(a,'extra',envelope('extra').intent),/request_limit/);
  assert.equal(db.facts().reduce((sum,r)=>sum+r.cost,0),8*1410);
  assert.equal(account.limit,134352);
});
test('insufficient project headroom blocks first request',t=>{
  const {a,open,envelope,account}=fixture(t);
  account.limit--;
  assert.throws(()=>open().reserve(a,'id',envelope('id').intent),/over_budget/);
});
test('same order with new permit cannot reopen funding, and witness cannot share backup root',t=>{
  const {a,open,proof,envelope,cfg,account,file}=fixture(t);
  const db=open(),{intent}=envelope('one'),b=db.reserve(a,'one',intent);
  db.mark('one',b,()=>{});db.settle(a,'one',b,proof('one',intent));
  assert.throws(()=>db.capacity({...a,policy:sha('changed'),record:{...a.record,development:sha('new')}}),/order_already_bound/);
  assert.throws(()=>Ledger.init(cfg.ledger+'.new',{...account,source:'real',witness:file('books/history')}),/witness_required/);
});
test('unknown freezes project; late original proof settles without adoption, conflict persists',t=>{
  const {open,a,proof,envelope,cfg}=fixture(t);
  const db=open(),{intent}=envelope('late'),b=db.reserve(a,'late',intent);
  db.mark('late',b,()=>{});db.unknown('late','timeout',{request:'req_late'});
  assert.throws(()=>db.stopUnsent('late'));
  assert.throws(()=>db.reserve(a,'other',envelope('other').intent),/pending/);
  const cert=proof('late',intent);
  assert.equal(db.settle(a,'late',b,cert,true),true);
  assert.equal(db.get('late').state,'discarded');
  cert.fact.binding=sha('other');cert.tag=tag(a.key,a.policy,intent.body_sha256,cert.fact,text.length);
  assert.throws(()=>db.settle(a,'late',b,cert,true),/settlement_conflict/);
  const again=new Ledger(cfg.ledger);
  try{assert.throws(()=>again.reserve(a,'new',envelope('new').intent),/frozen/);}
  finally{again.close();}
});
test('real-shaped evidence recovery uses only original signed facts and leaves unknown frozen',t=>{
  const {open,a,proof,envelope,config,file}=fixture(t,true);
  const db=open();
  db.reserve(a,'never',envelope('never').intent);
  assert.equal(select('close-unsent',config,'never').action,'not_sent_closed');
  const {intent}=envelope('ok'),b=db.reserve(a,'ok',intent);
  db.mark('ok',b,()=>{});db.settle(a,'ok',b,proof('ok',intent));
  assert.equal(select('recover',config,'ok').action,'exported_for_inquiry_only');
  assert.ok(fs.existsSync(file('observed-'+intent.body_sha256+'.json')));
  const lost=db.reserve(a,'lost',envelope('lost').intent);
  db.mark('lost',lost,()=>{});db.unknown('lost','http_429',{request:'req_pending'});
  assert.equal(select('recover',config,'lost').action,'hold_for_manual_provider_reconciliation');
  assert.throws(()=>select('close-unsent',config,'lost'));
  assert.throws(()=>select('check',config),/pending/);
  const status=select('status',config);
  assert.equal(status.calls.at(-1).cost,16794);
  assert.equal(status.frozen,true);
  assert.deepEqual(status.pending,['lost']);
});
test('stale backup cannot reactivate an earlier balance',t=>{
  const {a,open,cfg,envelope,file}=fixture(t,true);
  const db=open();fs.copyFileSync(cfg.ledger,file('books/old'));
  db.reserve(a,'one',envelope('one').intent);
  assert.throws(()=>new Ledger(file('books/old')),/history_incomplete/);
});
test('delivery inspection preserves literal portable paths in Git',t=>{
  const {dir,file}=fixture(t,true),root=file('blind');
  const selected=select('prepare',root),repo=path.join(root,selected.variant,'repository');
  const paths=['src/a b.rs','src/a..b.rs'];
  for(const name of paths)fs.writeFileSync(path.join(repo,name),'// new file\n');
  git(repo,['add','src']);
  const tree=git(repo,['write-tree']).toString().trim();
  const head=git(repo,['-c','user.name=Review','-c','user.email=nobody@clade.invalid','commit-tree',tree,
    '-p',selected.base.value,'-m','Review paths']).toString().trim();
  const req={base:selected.base,head:{algorithm:'sha1',value:head},tree:{value:tree},intent:sha(dir),action:'review',
    reference:sha('change'),service:{principal:'reviewer'},paths};
  assert.deepEqual(checker.inspection(repo,req,true).files.map(f=>f.path),paths);
  for(const p of ['src/../b.rs','src/.git/config','src/con.rs','src/a b.rs ']){
    assert.throws(()=>checker.inspection(repo,{...req,paths:[p]},true));
  }
});
test('independent blind inputs, separate hidden tests, signed file-level veto at H',async t=>{
  const {dir,file,write,p}=fixture(t,true),root=file('blind');
  const selected=select('prepare',root),folder=path.join(root,selected.variant),repo=path.join(folder,'repository');
  assert.equal(sha(fs.readFileSync(path.join(folder,'black-box.rs'))),selected.suite);
  assert.equal(git(repo,['rev-parse','HEAD']).toString().trim(),selected.base.value);
  assert.equal(git(repo,['ls-tree','--name-only','-r','HEAD']).toString().includes('black-box'),false);
  fs.appendFileSync(path.join(repo,'src/lib.rs'),'// additional line\n');
  fs.writeFileSync(path.join(repo,'src/normalize.rs'),'// independent inspection sample\n');
  git(repo,['add','src']);
  const tree=git(repo,['write-tree']).toString().trim();
  const head=git(repo,['-c','user.name=Review','-c','user.email=nobody@clade.invalid','commit-tree',tree,
    '-p',selected.base.value,'-m','Review sample']).toString().trim();
  const req={base:selected.base,head:{algorithm:'sha1',value:head},tree:{value:tree},intent:sha(dir),action:'review',
    reference:sha('change'),service:{principal:'reviewer'},paths:['src/lib.rs','src/normalize.rs']};
  const view=checker.inspection(repo,req);
  const {privateKey,publicKey}=crypto.generateKeyPairSync('ed25519');
  const pub=Buffer.from(publicKey.export({format:'jwk'}).x,'base64url');
  const report={request_digest:view.request_digest,session:view.session,principal:view.principal,head:view.head,
    files:view.files.map(v=>({path:v.path,sha256:v.sha256,offset:0,note:'missing behavior',decision:'blocked'}))};
  const signature=crypto.sign(null,Buffer.from(checker.bytes('experiment_review',report)),privateKey).toString('hex');
  assert.equal(checker.review(repo,req,{report,signature},pub).observations[0].decision,'blocked');
  assert.throws(()=>checker.review(repo,req,{report,signature},pub,true));
  const deliverySignature=crypto.sign(null,Buffer.from(checker.bytes('delivery_review',report)),privateKey).toString('hex');
  assert.equal(checker.review(repo,req,{report,signature:deliverySignature},pub,true).observations[0].decision,'blocked');
  assert.throws(()=>checker.review(repo,req,{report,signature:deliverySignature},pub));
  for(const extra of [{...report,before:view.before},{...report,files:report.files.map(o=>({...o,bytes:1}))}]){
    const signed=crypto.sign(null,Buffer.from(checker.bytes('experiment_review',extra)),privateKey).toString('hex');
    assert.throws(()=>checker.review(repo,req,{report:extra,signature:signed},pub),/unsigned_review/);
  }
  // Exercise the actual checker transport on loopback with disposable keys.
  const env={},services={checker_port:0,assertions:{}};
  for(const role of ['review','read','verify','review_proof','verify_proof']){
    const name='CLADE_PUBLICATION_'+role.toUpperCase();
    env[name]=crypto.randomBytes(32).toString('hex');
    services[role.includes('proof')?role:role+'_key']=sha(env[name]);
  }
  const development=sha('card'),spool=file('spool');
  fs.mkdirSync(spool);
  p.experiment.reviewer=pub.toString('hex');
  p.experiment.base=req.base;
  const scope={model_permit:p,mode:'local',local_services:services,after_seal:{review:req.service}};
  const runner=write('unused-check-runner','unused');
  const cfg={scope:write('checker-scope',scope),reviewer:write('review.pub',pub),development,
    registry:write('registry',{origin:'live',workspace:p.workspace,repo_id:p.repo_id,body:{issuer:'verifier'}}),
    profile:write('profile',{}),acceptance:write('acceptance',{body:{}}),cache:folder,
    scratch:file('scratch'),ledger:file('checks'),spool,active:write('active-card',development),
    runner,runner_sha256:sha('unused')};
  const h=sha('experiment-order');
  fs.renameSync(repo,path.join(folder,h));
  const server=checker.run(write('checker',cfg),env);
  t.after(()=>server.close());
  await once(server,'listening');
  const request={...req,reference:h,order:p.order,scope:sha('clade/scope/v2\n'+encode(scope)),
    binding:sha(checker.bytes('local_services',services)),started_ms:Date.now(),expires_ms:Date.now()+30000,spec:{}};
  const send=(endpoint,credential,body)=>new Promise((resolve,reject)=>{
    const q=http.request({hostname:'127.0.0.1',port:server.address().port,path:'/v1/local/live/'+endpoint,
      agent:false,method:body?'POST':'GET',headers:{authorization:'Bearer '+credential},signal:AbortSignal.timeout(5000)},async res=>{
      let data='';for await(const c of res)data+=c;
      resolve([res.statusCode,JSON.parse(data)]);
    });
    q.on('error',reject);q.end(body&&JSON.stringify(body));
  });
  assert.equal((await send('review',env.CLADE_PUBLICATION_READ,{request}))[0],400);
  assert.equal((await send('review',env.CLADE_PUBLICATION_REVIEW,{request}))[0],201);
  assert.equal((await send('review',env.CLADE_PUBLICATION_REVIEW,{request}))[0],400);
  const get=()=>send('receipts/'+request.intent,env.CLADE_PUBLICATION_READ);
  assert.equal((await get())[0],404);
  const inspection=JSON.parse(fs.readFileSync(path.join(spool,request.intent+'.inspection.json')));
  const signedReport={...report,request_digest:inspection.request_digest};
  const signed=crypto.sign(null,Buffer.from(checker.bytes('experiment_review',signedReport)),privateKey).toString('hex');
  write('spool/'+request.intent+'.report.json',{report:signedReport,signature:signed});
  let response;
  for(let i=0;i<40;i++){
    await new Promise(resolve=>setTimeout(resolve,100));
    response=await get();if(response[0]===200)break;
  }
  assert.equal(response[0],200);
  assert.equal(response[1].result.body.observations[0].decision,'blocked');
  assert.equal(response[1].result.body.review_signature,signed);
  assert.deepEqual(await get(),response);
  report.files[0].decision='clear';
  assert.throws(()=>checker.review(path.join(folder,h),req,{report,signature},pub),/unsigned_review/);
});
