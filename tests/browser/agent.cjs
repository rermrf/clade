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
  assert.equal((await send(poll)).idle,true);
  assert.equal((await send({...claim,permit:'a'.repeat(64)})).idle,true);
  assert.equal(scope.model_permit.outbound,false);
  assert.equal(scope.model_permit.fee_micros,0);
  assert.equal(scope.local_services.installation,undefined);
  const admission=process.env.CLADE_AGENT_LAB==='admission';
  assert.equal(scope.model_permit.admission_only,admission);
  await open(chair,'develop');
  await wait(chair,admission?'本地多轮开发 · 禁止外发 · 仅能力预检':'本地多轮开发 · 禁止外发');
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
    const probe={protocol:'clade.agent.v1',origin:grant.origin,admission_only:false,tools:[],filesystem:false,network:false,retention:'none',meter:'bytes/v1',one_call:true};
    const open={kind:'open',thread,probe,tag:tag(grant.development,{thread,probe,fence})};
    const step=(s,id)=>send({op:'agent.step',fence,step:s},id);
    for(const change of [{tools:['shell']},{network:true},{origin:grant.origin==='live'?'fixture':'live'}]){
      assert.equal(await step({...open,probe:{...probe,...change}}),'model_capability_denied');
    }
    assert.equal(await step({...open,tag:'a'.repeat(64)}),'invalid_receipt');
    assert.equal((await step(open)).kind,'agent_opened');
    return {fence,thread,step};
  };
  if(process.env.CLADE_AGENT_LAB==='handoff'){
    await require('./agent-peer.cjs')({url,get,poll:claim,backup:async reference=>{
      assert.equal(project('query','candidate.verify',{order:'work-1',reference}).verified_bytes,true);
      await checkpoint('agent-backup');
    },agent:{permit,key:process.env.CLADE_MODEL_RECEIPT_KEY},
      a:token,b:second});
    return;
  }
  let owner=token;
  if(!clade&&!scope.model_permit.admission_only){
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
    const agent=spawnSync(daemon,['agent-once',capFile],{env:{...env,CLADE_DEVICE_PORT:port,CLADE_DEVICE_ROOT:scratch,CLADE_DEVICE_REPO:process.env.CLADE_G2_REPO,CLADE_DEVICE_TOKEN:owner,CLADE_MODEL_IMAGE:poll.model_image,CLADE_TEST_IMAGE:poll.test_image,CLADE_DOCKER_ENDPOINT:process.env.CLADE_DOCKER_ENDPOINT,CLADE_PROCESSORS_DIGEST:poll.processors,CLADE_RUST_POOL_IMAGE:clade?poll.test_image:'',CLADE_MODEL_PERMIT:permit,CLADE_LIVE_MODEL_IMAGE:process.env.CLADE_LIVE_MODEL_IMAGE||'',CLADE_MODEL_RECEIPT_KEY:process.env.CLADE_MODEL_RECEIPT_KEY},encoding:'utf8',windowsHide:true,timeout:clade?350000:110000});
    const end=get(),events=end.context.map(x=>x.event);
    for(const instance of events.filter(e=>e.kind==='leased').map(e=>e.fence.instance)){
      const left=spawnSync('docker',['--host',process.env.CLADE_DOCKER_ENDPOINT,'ps','-aq','--filter','label=clade.instance='+instance],{env,encoding:'utf8',windowsHide:true,timeout:10000});
      assert.equal(left.status,0);assert.equal(left.stdout.trim(),'');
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
    assert.deepEqual(checks.map(o=>o.exit),clade?[101,101,0]:[1,1,0]);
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
    if(!clade){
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
    console.log('PASS: G3 sealed',clade?'Clade':'Go',sealed.reference,sealed.tree.value,sealed.diff,'pages',pages.length,JSON.stringify(events.at(-1).usage));
  }finally{
    assert.equal(path.dirname(fs.realpathSync(scratch)),root);assert.ok(!fs.lstatSync(scratch).isSymbolicLink());
    if(clean)fs.rmSync(scratch,{recursive:true,maxRetries:3});
    if(clean)assert.ok(!fs.existsSync(scratch));
    else console.error('Retained unverified device directory',path.basename(scratch));
  }
};
