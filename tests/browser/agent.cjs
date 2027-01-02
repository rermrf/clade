// The synthetic process chooses actions. This harness never supplies edits.
const fs=require('node:fs'),path=require('node:path'),assert=require('node:assert/strict');
const {createHash,randomUUID,createHmac}=require('node:crypto');
const {spawnSync}=require('node:child_process');
const {wait,layout,run}=require('./review.cjs');
const sha=x=>createHash('sha256').update(x).digest('hex');
module.exports=async({url,second,capFile,token,port,card,scope,poll,send,chair,get,project,apply,open,checkpoint})=>{
  const clade=scope.editor.toolchain.processors.test.recipe==='rust_cli_pool';
  const permit=scope.model_policy_ref;
  assert.match(permit,/^[a-f0-9]{64}$/);
  const claim={...poll,op:'agent.poll',permit};
  const codex=scope.model_permit.adapter==='clade.agent.v2';
  if(codex){
    assert.equal((await send(claim)).idle,true);
    claim.adapter=scope.model_permit.adapter;
  }
  assert.equal((await send(poll)).idle,true);
  assert.equal((await send({...claim,permit:'a'.repeat(64)})).idle,true);
  assert.equal(scope.model_permit.outbound,false);
  assert.equal(scope.model_permit.fee_micros,0);
  assert.equal(scope.local_services.installation,undefined);
  const admission=process.env.CLADE_AGENT_LAB==='admission';
  assert.equal(scope.model_permit.admission_only,admission);
  await open(chair,'develop');
  await wait(chair,admission?'本地多轮开发 · 禁止外发 · 仅能力预检':'本地多轮开发 · 禁止外发');
  if(scope.model_permit.experiment){
    await wait(chair,"A6 离线联调 · 合成回复 · 零真实费用 · 无交付资格");
    assert.match(await chair.locator('#content').innerText(),/封存后.*无外发权/);
    // Exercise the disclosure label alone. Never create or activate a live card.
    const notices=await chair.evaluate(()=>{
      const b={action:'develop',scope:{model_permit:{outbound:true}}};
      const renewed={...b,restricted:{reference:'sealed',remaining:[],check_only:['verify']}};
      return [workNotice(b),workNotice(renewed),modelHeading(b),modelHeading(renewed),
        Object.fromEntries(renewalDetails(renewed.restricted))];
    });
    assert.match(notices[0],/B1、B2.*披露.*费用.*禁止托管写入/);
    assert.doesNotMatch(notices[0],/无外发权/);
    assert.match(notices[1],/不授予编辑、模型调用/);
    assert.match(notices[2],/仅批准的推理代理可出站/);
    assert.match(notices[3],/曾申请推理披露.*不授予模型调用权/);
    assert.deepEqual(notices[4],{'封存摘要':'sealed','可新执行的取证':'无','仅查证原结果':'verify'});
  }else if(codex)await wait(chair,"Codex 离线实验 · 合成回复 · 仅本机回环 · 不保留正文 · 每次最多 4096 输出字节 · 总费用上限 0 USD · 无交付资格");
  for(const width of [1280,360]){await chair.setViewportSize({width,height:800});await layout(chair,'agent-'+width);}
  const auth=path.join(process.env.CLADE_MODEL_PERMITS,permit+'.json');
  const config=fs.readFileSync(auth,'utf8');
  try{
    fs.unlinkSync(auth);
    assert.equal(await send(claim),'model_capability_denied');
    const approved=JSON.parse(config);
    fs.writeFileSync(auth,JSON.stringify({...approved,scope_digest:'0'.repeat(64)}));
    assert.equal(await send(claim),'model_capability_denied');
    fs.writeFileSync(auth,JSON.stringify({...approved,permit:{...approved.permit,fee_micros:1}}));
    assert.equal(await send(claim),'model_capability_denied');
  }finally{fs.writeFileSync(auth,config);}
  const sorted=o=>JSON.stringify(o,(_,v)=>v&&typeof v==='object'&&!Array.isArray(v)?Object.fromEntries(Object.keys(v).sort().map(k=>[k,v[k]])):v);
  const tag=(wire,body,bytes=0)=>createHmac('sha256',process.env.CLADE_MODEL_RECEIPT_KEY).update('clade/agent-receipt/v1\n')
    .update(JSON.stringify([permit,wire,sha(sorted(body)),bytes])).digest('hex');
  const start=async grant=>{
    const fence=grant.fence,thread=randomUUID();
    const probe=codex?{protocol:claim.adapter,origin:grant.origin,profile:scope.model_permit.offline.profile,tools:[],network:false}:{protocol:'clade.agent.v1',origin:grant.origin,admission_only:false,tools:[],filesystem:false,network:false,retention:'none',meter:'bytes/v1',one_call:true};
    const open={kind:'open',thread,probe,tag:tag(grant.development,{thread,probe,fence})};
    const step=(s,id)=>send({op:'agent.step',fence,step:s},id);
    for(const change of [{tools:['shell']},{network:true},{origin:grant.origin==='live'?'fixture':'live'}]){
      assert.equal(await step({...open,probe:{...probe,...change}}),'model_capability_denied');
    }
    assert.equal(await step({...open,tag:'a'.repeat(64)}),'invalid_receipt');
    assert.equal((await step(open)).kind,'agent_opened');
    return {fence,thread,step};
  };
  if(process.env.CLADE_AGENT_LAB==='codex-pair'){
    const withoutPermit=async check=>{
      fs.unlinkSync(auth);
      try{await check();}finally{fs.writeFileSync(auth,config);}
    };
    await require('./codex-peer.cjs')({withoutPermit,url,a:token,b:second,poll:claim,agent:{permit,key:process.env.CLADE_MODEL_RECEIPT_KEY,adapter:claim.adapter},get,checkpoint});
    return;
  }
  if(process.env.CLADE_AGENT_LAB==='handoff'){
    await require('./agent-peer.cjs')({url,get,poll:claim,backup:async reference=>{
      assert.equal(project('query','candidate.verify',{order:'work-1',reference}).verified_bytes,true);
      await checkpoint('agent-backup');
    },agent:{permit,key:process.env.CLADE_MODEL_RECEIPT_KEY},
      a:token,b:second});
    return;
  }
  const fault=/^codex-(lost|stop|refused|limited|slow|tool)$/.test(process.env.CLADE_AGENT_LAB)?process.env.CLADE_AGENT_LAB:null;
  if(fault){
    const first=await send(claim);
    const {step,fence}=await start(first);
    const call_id=randomUUID(),request={kind:'request',call_id,previous:first.scope_digest,files:[],reads:[]};
    const id=randomUUID(),input=await step(request,id);
    assert.equal(input.kind,'agent_requested');assert.equal((await step(request,id)).parts,undefined);
    assert.equal(await step({kind:'abort',call_id,tag:tag(input.wire_sha256,{aborted:call_id})}),'capability_mismatch');
    const cmd={order:'work-1',digest:card.digest,epoch:fence.epoch,action:'takeover'};
    // Revoke the test permission while a request is reserved. The original
    // attempt must be closed before the test authority is restored.
    fs.unlinkSync(auth);
    try{
      assert.equal(await step({kind:'lookup',call_id}),'model_capability_denied');
      apply('work.control',cmd,card.bundle.serial);
    }finally{fs.writeFileSync(auth,config);}
    assert.equal(await step(request),'stale_attempt');
  }
  let owner=token;
  if(!codex&&!clade&&!scope.model_permit.admission_only){
    const grant=await send(claim);
    assert.equal(grant.kind,'leased');
    const {fence,thread,step}=await start(grant);
    const call_id=randomUUID(),id=randomUUID();
    const request={kind:'request',call_id,previous:card.bundle.scope_digest,files:[],reads:[]};
    const input=await step(request,id);
    assert.equal(input.kind,'agent_requested');
    const replay=await step(request,id);
    assert.equal(replay.parts,undefined);assert.equal(replay.wire_sha256,input.wire_sha256);
    assert.equal(await step({...request,call_id:randomUUID()},id),'request_id_conflict');
    assert.equal(await step({...request,call_id:randomUUID()}),'call_pending');
    assert.equal(await step({kind:'lookup',call_id:randomUUID()}),'unknown_call');
    assert.equal((await step({kind:'lookup',call_id})).pending,true);
    const respond=async change=>{
      const response={call_id,thread,turn:randomUUID(),draft:input.draft,...change};
      const output_bytes=Buffer.byteLength(sorted(response));
      return step({kind:'reply',response,output_bytes,tag:tag(input.wire_sha256,response,output_bytes)});
    };
    assert.equal(await respond({thread:randomUUID(),result:{action:'stop'}}),'invalid_receipt');
    assert.equal(await respond({result:{action:'diff',page:0}}),'test_required');
    assert.equal(await respond({result:{action:'confirm',review:'a'.repeat(64)}}),'unconfirmed');
    assert.equal(await respond({result:{action:'apply',changes:[{path:'src/catalog/search.go',before:null,text:'invalid'}],test:scope.editor.toolchain.processors.test.id}}),'stale_preimage');
    assert.equal(await respond({result:{action:'read',ranges:[{index:999,offset:0,limit:4096}]}}),'source_denied');
    if(process.env.CLADE_AGENT_LAB==='stops'){
       await require('node:timers/promises').setTimeout(scope.editor.toolchain.processors.limits.step_ms+100);
       assert.equal(await respond({result:{action:'stop'}}),'model_timeout');
    }
    const control={order:'work-1',digest:card.digest,epoch:fence.epoch,action:'takeover'};
    apply('work.control',control,card.bundle.serial);
    assert.equal((await send(claim)).idle,true);
    assert.equal(await respond({result:{action:'stop'}}),'stale_attempt');
    const closed=path.join(process.env.CLADE_MODEL_PERMITS,'closed-'+input.wire_sha256+'.json');
    fs.writeFileSync(closed,JSON.stringify({tag:'0'.repeat(64)}));
    assert.equal(await send(claim),'invalid_receipt');
    // This control-plane request was never passed to an inference process.
    fs.writeFileSync(closed,JSON.stringify({tag:tag(input.wire_sha256,{terminated:call_id,development:grant.development,fence})}));
    owner=run(['device-add','reader-b',capFile]).token;
  }
  const root=fs.realpathSync(require('node:os').tmpdir());
  const scratch=fs.mkdtempSync(path.join(root,'clade-g3-run-'));
  const env=Object.fromEntries(Object.entries(process.env).filter(([k])=>/^(PATH|WINDIR|SYSTEMROOT|TEMP|TMP|PATHEXT)$/i.test(k)));
  const daemon=path.join(path.dirname(process.env.CLADE_EXEC),process.platform==='win32'?'clade-agentd.exe':'clade-agentd');
  let clean=false;
  try{
    const agent=spawnSync(daemon,['agent-once',capFile],{env:{...env,...codex?{CLADE_AGENT_ADAPTER:claim.adapter}:{},CLADE_DEVICE_PORT:port,CLADE_DEVICE_ROOT:scratch,CLADE_DEVICE_REPO:process.env.CLADE_G2_REPO,CLADE_DEVICE_TOKEN:owner,CLADE_MODEL_IMAGE:poll.model_image,CLADE_TEST_IMAGE:poll.test_image,CLADE_DOCKER_ENDPOINT:process.env.CLADE_DOCKER_ENDPOINT,CLADE_PROCESSORS_DIGEST:poll.processors,CLADE_RUST_POOL_IMAGE:clade?poll.test_image:'',CLADE_MODEL_PERMIT:permit,CLADE_LIVE_MODEL_IMAGE:process.env.CLADE_LIVE_MODEL_IMAGE||'',CLADE_MODEL_RECEIPT_KEY:process.env.CLADE_MODEL_RECEIPT_KEY},encoding:'utf8',windowsHide:true,timeout:clade?350000:110000});
    const end=get(),events=end.context.map(x=>x.event);
    for(const instance of events.filter(e=>e.kind==='leased').map(e=>e.fence.instance)){
      const left=spawnSync('docker',['--host',process.env.CLADE_DOCKER_ENDPOINT,'ps','-aq','--filter','label=clade.instance='+instance],{env,encoding:'utf8',windowsHide:true,timeout:10000});
      assert.equal(left.status,0);assert.equal(left.stdout.trim(),'');
    }
    if(fault){
       assert.equal(agent.status,2);
       assert.equal(events.filter(e=>e.kind==='agent_aborted'&&e.termination?.status==='not_sent').length,1);
       assert.equal(events.filter(e=>e.kind==='codex_sent').length,1);
       assert.equal(events.filter(e=>e.kind==='consumed').length,fault==='codex-stop'?1:0);
       const observed=['codex-stop','codex-tool'].includes(fault);
       assert.equal(events.filter(e=>e.kind==='codex_observed').length,observed?1:0);
       assert.ok(!events.some(e=>['test_reserved','sealed','collecting'].includes(e.kind)));
       if(fault==='codex-stop')assert.equal(events.find(e=>e.kind==='consumed').manifest.state.phase,'stopped');
       const mark=events.find(e=>e.kind==='codex_sent');
       const injected=name=>path.join(process.env.CLADE_MODEL_PERMITS,name+'-'+mark.body_sha256);
       if(fault==='codex-limited'){
         assert.match(agent.stderr,/request_refused/);
         assert.deepEqual(JSON.parse(fs.readFileSync(injected('limited')+'.json','utf8')),{error:'rate_limited',status:429});
       }
       if(fault==='codex-tool'){
         assert.match(agent.stderr,/invalid_response/);
         const fact=events.find(e=>e.kind==='codex_observed').fact;
         assert.equal(fact.call_id,mark.call_id);
         assert.equal(fact.reply_sha256,sha(JSON.stringify({decision:{action:'tool_result',output:'untrusted'}})));
       }
       if(fault==='codex-slow'){
         assert.match(agent.stderr,/request_refused/);
         const sample=JSON.parse(fs.readFileSync(injected('fragment')+'.json','utf8'));
         assert.equal(sample.call_id,mark.call_id);
         assert.equal(sample.second,true);
         // A two-second total deadline, not an early disconnect or a new
         // two-second window after receiving the second chunk at 1250 ms.
         assert.ok(sample.elapsed>=1800&&sample.elapsed<2500, String(sample.elapsed));
         console.log('PASS: offline fragmented reply stopped at ms',Math.round(sample.elapsed));
       }
       const ctrl={order:'work-1',digest:card.digest,epoch:mark.fence.epoch,action:'cancel'};
       apply('work.control',ctrl,card.bundle.serial);
       const cert=path.join(process.env.CLADE_MODEL_PERMITS,'observed-'+mark.body_sha256+'.json');
       const exported=['codex-lost','codex-slow'].includes(fault);
       if(exported){
         const valid=fs.readFileSync(cert,'utf8');
         fs.unlinkSync(cert);
         assert.equal((await send(claim)).idle,true);
         assert.equal(get().context.filter(x=>x.event.kind==='agent_aborted').length,1);
         fs.writeFileSync(cert,valid);
       }
       assert.equal((await send(claim)).idle,true);
       const done=get().context.map(x=>x.event);
       assert.equal(done.filter(e=>e.kind==='agent_aborted'&&e.termination?.status==='completed_discarded').length,exported||fault==='codex-tool'?1:0);
       assert.equal(done.filter(e=>e.kind==='agent_aborted').length,exported||fault==='codex-tool'?2:1);
       assert.equal(done.filter(e=>e.kind==='codex_sent').length,1);
       assert.equal(await send({op:'heartbeat',fence:mark.fence}),'stale_attempt');
       clean=true;
       console.log('PASS: G5.5 fault',fault,'pre-send closed, no retry or seal');
       return;
    }
    if(process.env.CLADE_AGENT_LAB==='stops'){
       assert.equal(agent.status,2);assert.match(agent.stderr,/context_overflow/);
       assert.deepEqual(events.filter(e=>e.kind==='test_observed').map(e=>e.observation.reason),['compile_failed','test_failed']);
       assert.equal(events.at(-1).usage.tests,2);
       assert.equal(end.status,'paused');
       assert.ok(!events.some(e=>e.kind==='sealed'||e.kind==='collecting'));
       assert.equal(events.filter(e=>e.kind==='agent_aborted').length,2);
       clean=true;
       console.log('PASS: G3 budget stop, expired turn and two failed drafts');
       return;
    }
    assert.equal(agent.status,0,agent.stderr+' '+JSON.stringify(events.map(e=>[e.kind,e.observation?.reason])));
    const sealed=JSON.parse(agent.stdout);
    if(admission){
      assert.equal(scope.model_permit.admission_only,true);
      assert.equal(sealed.status,'admission_only');
      const opened=events.find(e=>e.kind==='agent_opened');
      assert.equal(opened.thread,sealed.thread);
      assert.equal(opened.probe.origin,'live');assert.equal(opened.probe.admission_only,true);
      const fence=sealed.fence;
      assert.equal(await send({op:'agent.step',fence,step:{kind:'request',call_id:randomUUID(),previous:card.bundle.scope_digest,files:[],reads:[]}}),'model_capability_denied');
      apply('work.control',{order:'work-1',digest:card.digest,epoch:fence.epoch,action:'cancel'},card.bundle.serial);
      assert.equal(await send({op:'heartbeat',fence}),'stale_attempt');
      assert.ok(!get().context.some(x=>['agent_requested','consumed'].includes(x.event.kind)));
      clean=true;
      console.log('PASS: G3 live admission, no inference');
      return;
    }
    assert.equal(end.status,'sealed');assert.equal(end.change_set.digest,sealed.reference);
    const checks=events.filter(e=>e.kind==='test_observed').map(e=>e.observation);
    assert.deepEqual(checks.map(o=>o.reason),['compile_failed','test_failed','pass']);
    assert.deepEqual(checks.map(o=>o.exit),clade||codex?[101,101,0]:[1,1,0]);
    for(const o of checks){
       const log=fs.readFileSync(path.join(scratch,'test-'+o.log_ref+'.log'));
       assert.equal(sha(log),o.log_sha256);
       const h=JSON.parse(log.toString().split('\n')[0]);
       if(clade&&o.reason==='test_failed')assert.ok(log.includes('explicit_banner_matches_default ... FAILED'));
       if(clade&&o.reason==='compile_failed')assert.ok(log.includes('src/banner.rs')&&log.includes('E0308'));
       if(clade&&o.reason==='pass')assert.ok(log.includes('explicit_banner_matches_default')&&log.includes('11 passed; 0 failed'));
       console.log('G3 test',o.reason,o.exit,o.ended-o.started,h.cpu_usec,h.memory_peak,h.scratch_sampled_max_bytes,o.draft_or_commit);
    }
    const calls=events.filter(e=>e.kind==='agent_requested'&&e.fence.epoch===events.at(-1).fence.epoch),turns=events.filter(e=>e.kind==='consumed');
    if(codex){
       const sent=events.filter(e=>e.kind==='codex_sent');
       assert.equal(sent.length,8);assert.equal(turns.length,8);
       for(const k of ['process','physical_thread','physical_turn'])assert.equal(new Set(sent.map(e=>e[k])).size,8);
       for(const [i,s] of sent.entries()){
         const m=turns[i].manifest;
         assert.equal(m.provider.source,'synthetic');if(scope.model_permit.experiment){
           assert.equal(m.provider.fee_micros,1410);
           assert.equal(m.provider.client_request,'clade-'+s.call_id);
           assert.notEqual(m.provider.request,'req_'+s.call_id);
           assert.equal(m.provider.usage.cached,100);
         }else assert.equal(m.provider.fee_micros,0);
         assert.equal(m.provider.body_sha256,s.body_sha256);assert.equal(s.wire_sha256,calls[i].wire_sha256);
         assert.equal(m.turn,s.physical_turn);assert.equal(m.provider.physical_thread,s.physical_thread);
       }
       console.log('OFFLINE',JSON.stringify(sent.map(e=>[e.input_bytes,e.marked_ms-calls.find(c=>c.call_id===e.call_id).requested_ms])));
    }else if(!clade){
       assert.equal(events.filter(e=>e.kind==='agent_aborted').length,1);
       assert.equal(events.filter(e=>e.kind==='leased').length,2);
       assert.equal(events.at(-1).usage.turns,calls.length+1);
       assert.equal(events.at(-1).usage.turns,8);
       assert.ok(calls.some((e,i)=>i>1 && e.diagnostic.reason==='test_failed'&&e.reads.some(id=>calls[1].reads.includes(id))));
       assert.equal(events.at(-1).usage.output_reserved,(calls.length+1)*scope.editor.toolchain.processors.limits.output);
    }
    assert.ok(turns.length>=6);assert.equal(calls.length,turns.length);
    assert.equal(calls[0].reads.length,0);assert.ok(calls[1].reads.length>=2);
    assert.equal(new Set(turns.map(e=>e.manifest.turn)).size,turns.length);
    assert.equal(new Set(calls.map(e=>e.thread)).size,1);
    for(const [i,e] of calls.entries()){
      const m=turns[i].manifest;
      assert.equal(e.call_id,m.call_id);assert.equal(e.thread,m.thread_ref);assert.notEqual(e.thread,e.fence.instance);
      assert.equal(m.round,i+1);assert.equal(e.wire_sha256,m.wire_sha256);
      assert.equal(m.previous,i?turns[i-1].consumed:card.bundle.scope_digest);
    }
    const pages=calls.filter(e=>e.review.identity);
    assert.equal(pages.length,pages[0].review.identity.pages);
    assert.deepEqual(pages.map(e=>e.review.page),pages.map((_,i)=>i));
    const final=turns.at(-1).manifest.state;
    assert.equal(final.phase,'frozen');assert.equal(final.draft,checks[2].draft_or_commit);
    assert.deepEqual(final.identity.tree,sealed.tree);assert.equal(final.identity.diff,sealed.diff);
    assert.equal(events.filter(e=>e.kind==='sealed').length,1);
    if(clade){
       for(const e of events.filter(x=>x.kind==='test_reserved')){
          assert.equal(e.files.find(f=>f.path==='tests/cli.rs').sha256,scope.local_services.assertions['tests/cli.rs']);
       }
    }
    assert.ok(!JSON.stringify(events).includes('PRIVATE-COMPILE'));
    assert.equal(await send({op:'heartbeat',fence:events.at(-1).fence}),'stale_attempt');
    const verified=project('query','candidate.verify',{order:'work-1',reference:sealed.reference});
    assert.equal(verified.verified_bytes,true);
    assert.equal(verified.record.body.entries.length,clade?3:2);
    assert.ok(verified.record.body.entries.some(e=>e.op==='add'));
    await checkpoint('agent-backup');
    clean=true;
    console.log(codex?'PASS: G5.5 offline sealed':'PASS: G3 sealed',codex?'Rust':clade?'Clade':'Go',sealed.reference,sealed.tree.value,sealed.diff,'pages',pages.length,JSON.stringify(events.at(-1).usage));
  }finally{
    assert.equal(path.dirname(fs.realpathSync(scratch)),root);assert.ok(!fs.lstatSync(scratch).isSymbolicLink());
    if(clean)fs.rmSync(scratch,{recursive:true,maxRetries:3});
    if(clean)assert.ok(!fs.existsSync(scratch));
    else console.error('Retained unverified device directory',path.basename(scratch));
  }
};
