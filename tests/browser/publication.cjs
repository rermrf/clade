// Isolated publication verification. Only the local controller gets credentials.
const {fork,spawnSync,execFileSync}=require('node:child_process');
const {join,dirname}=require('node:path');
const fs=require('node:fs'),assert=require('node:assert/strict');
const {once}=require('node:events');
const {randomBytes,createHash}=require('node:crypto');
const {repo}=require('./candidate-repo.cjs');
const {run,layout,wait,post}=require('./review.cjs');
const sha=b=>createHash('sha256').update(b).digest('hex');
const safe=Object.fromEntries(Object.entries(process.env).filter(([k])=>/^(PATH|WINDIR|SYSTEMROOT|TEMP|TMP|PATHEXT)$/i.test(k)));
module.exports=async({url,get,apply,sign,propose,open,project,checkpoint,chair,merger,three,clickSign,challenge})=>{
  const root=process.env.CLADE_PUBLICATION_ROOT,cli=process.env.CLADE_EXEC;
  const binding={repository_id:701,installation:702,owner:'lab',repository:'catalog',author_id:703,reviewer_id:705,check_app:704,protection:sha('policy'),preview:'isolated-preview',build_policy:sha('build'),gateway:'loopback'};
  const credentials={};
  for(const role of ['REF','PR','CI','READ','REVIEW','VERIFY']){
    const key=role==='READ'?process.env.CLADE_PUBLICATION_READ:randomBytes(32).toString('hex');credentials['CLADE_PUBLICATION_'+role]=key;
    binding[role.toLowerCase()+'_key']=sha(key);
  }
  for(const role of ['REVIEW_PROOF','VERIFY_PROOF']){
    const key=randomBytes(32).toString('hex');credentials['CLADE_PUBLICATION_'+role]=key;
    binding[role.toLowerCase()]=sha(key);
  }
  const test=process.env.CLADE_TEST_IMAGE,model=process.env.CLADE_MODEL_IMAGE;
  const host=process.env.CLADE_DOCKER_ENDPOINT;
  function start(checker){
    const allowed=checker?['READ','REVIEW','VERIFY','CI','VERIFY_PROOF','REVIEW_PROOF']:['READ','PR','REF'];
    const keys=Object.fromEntries(allowed.map(k=>['CLADE_PUBLICATION_'+k,credentials['CLADE_PUBLICATION_'+k]]));
    const child=fork(join(__dirname,'publication-service.cjs'),checker?['--checker']:[],{env:{...safe,...keys,CLADE_PUBLICATION_ROOT:root,...(checker?{CLADE_TEST_IMAGE:test,CLADE_DOCKER_ENDPOINT:host}:{})},windowsHide:true,stdio:['ignore','ignore','inherit','ipc']});
    const closed=once(child,'close');
    const response=async()=>(await once(child,'message',{signal:AbortSignal.timeout(12000)}))[0];
    return {ready:response(),async control(msg){const p=response();child.send(msg);return p;},async close(){child.kill();await closed;}};
  }
  const provider=start(false);let checker;
  const control=async msg=>{
    const [a,b]=await Promise.all([provider.control(msg),checker.control(msg)]);
    return {...a,calls:{...a.calls,...b.calls}};
  };
  try{
    binding.local_port=(await provider.ready).port;checker=start(true);binding.checker_port=(await checker.ready).port;
    await checkpoint('binding '+JSON.stringify(binding));
    const token=run(['device-add','reader-a','fixtures/m5-5/editor-cap.json']).token;
    const renewal=process.env.CLADE_PG_DATABASE==='work_renew';
    const elapsed=process.env.CLADE_PG_DATABASE==='work_elapsed',reconcile=process.env.CLADE_PG_DATABASE==='work_reconcile';
    if(renewal||elapsed)propose(get().bundle.serial);
    await sign();
    const device=repo(root,'device');const scratch=join(root,'scratch');fs.mkdirSync(scratch);
    const agent=spawnSync(join(dirname(cli),'clade-agentd.exe'),['once','fixtures/m5-5/editor-cap.json'],{encoding:'utf8',windowsHide:true,timeout:50000,env:{...safe,CLADE_DEVICE_REPO:device.cwd,CLADE_DEVICE_ROOT:scratch,CLADE_DOCKER_ENDPOINT:host,CLADE_DEVICE_PORT:new URL(url).port,CLADE_DEVICE_TOKEN:token,CLADE_MODEL_IMAGE:model,CLADE_TEST_IMAGE:test}});
    assert.equal(agent.status,0,agent.stderr);const receipt=JSON.parse(agent.stdout);
    assert.equal(receipt.status,'sealed');
    // No writer, checker or service can fall back to the device's workspace.
    for(const dir of [device.cwd,scratch]){
      assert.equal(dirname(dir),root);assert.ok(!fs.lstatSync(dir).isSymbolicLink());fs.rmSync(dir,{recursive:true,maxRetries:3});
    }
    const reference=receipt.reference,order='work-1',key={reference,order};
    function publish(op,approval,expected,previous,omit){
      const vars={...process.env,...credentials};if(omit)delete vars[omit];
      const r=spawnSync(cli,['publish','-'],{windowsHide:true,encoding:'utf8',timeout:50000,input:JSON.stringify({...key,op,approval,previous}),env:vars});
      const v=JSON.parse(r.status===0?r.stdout:r.stderr);
      assert.equal(r.status,expected?2:0,op+': '+(v.error||'success'));
      assert.equal(v.error,expected,op+' '+v.error);return v.result;
    }
    const pending=()=>run(['query','-'],{op:'pending'}).items;
    apply('publish.request',key,0,'not_ready');publish('verify',undefined,'not_ready');
    if(elapsed){
      const original=get();publish('materialize');publish('review');
      await control('short-proof');publish('verify',undefined,'outcome_unknown');
      await new Promise(resolve=>setTimeout(resolve,Math.max(0,original.bundle.expires_at-Date.now()+200)));
      apply('work.renew',key,original.bundle.serial);await sign();
      assert.deepEqual(get().bundle.restricted.check_only,['verify']);
      const proof=publish('check');assert.ok(proof.valid_until_ms<Date.now());
      assert.deepEqual(pending(),[]);apply('publish.request',key,0,'evidence_expired');
      console.log('PASS: expired verifier proof reconciled by actual execution time, no renewed validity');return;
    }
    if(reconcile){
      publish('materialize');publish('review');publish('verify');apply('publish.request',key);
      await open(chair,'submit_pr');await clickSign(chair,'submit_pr');const approved=get('submit_pr');
      publish('publish_ref',approved.digest);publish('create_pr',approved.digest);publish('snapshot');
      await control('lost');publish('ci',undefined,'outcome_unknown');assert.equal(pending().length,1);
      apply('work.withdraw',{order,action:'submit_pr',digest:approved.digest,reason:'stop'},approved.bundle.serial);
      assert.equal(publish('check').historical,true);assert.deepEqual(pending(),[]);
      publish('evidence',undefined,'submission_revoked');publish('ci',undefined,'submission_revoked');
      console.log('PASS: CI accepted before withdrawal, query-only recovery after withdrawal, no approval');return;
    }
    if(renewal){
      const original=get();publish('materialize',undefined,'database_error');
      const prior=execFileSync('git',['fsck','--no-reflogs','--unreachable','--no-progress'],{cwd:join(root,reference),env:safe,windowsHide:true,stdio:['ignore','pipe','ignore']}).toString();
      apply('work.renew',key,original.bundle.serial,'renewal_denied');
      await new Promise(resolve=>setTimeout(resolve,Math.max(0,original.bundle.expires_at-Date.now()+200)));
      publish('review',undefined,'not_approved');
      apply('work.renew',key,original.bundle.serial);await sign();
      const renewed=get();assert.equal(renewed.status,'forensics_only');
      assert.deepEqual(renewed.bundle.restricted.remaining,['review','verify']);
      assert.deepEqual(renewed.bundle.restricted.check_only,['materialize']);
      assert.equal(renewed.attempt,undefined);
      const first=publish('check');assert.ok(prior.includes(first.head.value));assert.deepEqual(publish('materialize'),first);
      await control('blocked');assert.equal(publish('review').blocking,true);
      publish('verify',undefined,'review_blocked');apply('publish.request',key,0,'review_blocked');
      apply('work.withdraw',{order,action:'develop',digest:renewed.digest,reason:'stop'},renewed.bundle.serial);
      publish('materialize',undefined,'not_approved');
      console.log('PASS: expiry, limited re-signature without reissuing H or lease, blocking review, withdrawal');
      return;
    }
    publish('materialize',undefined,'invalid_configuration',undefined,'CLADE_PUBLICATION_ROOT');assert.deepEqual(pending(),[]);
    publish('materialize',undefined,'database_error');assert.equal(pending()[0].action,'materialize');
    publish('materialize',undefined,'possibly_sent');
    const h=publish('check');assert.deepEqual(publish('materialize'),h);
    const git=(...args)=>execFileSync('git',args,{cwd:join(root,reference),env:safe,windowsHide:true,timeout:5000}).toString();
    assert.equal(git('rev-list','--parents','-1',h.head.value).trim(),h.head.value+' '+device.base);
    assert.equal(git('rev-parse',h.head.value+'^{tree}').trim(),receipt.tree.value);
    assert.equal(git('diff','--full-index','--no-renames',device.base,h.head.value),h.difference);
    assert.equal(h.diff,receipt.diff);assert.equal(git('cat-file','commit',h.head.value),h.commit);
    console.log('PASS: independent H and readable Git diff from sealed objects only',reference,h.head.value,h.tree.value,h.diff);
    publish('publish_ref','0'.repeat(64),'not_found');
    await control('lost');publish('review',undefined,'outcome_unknown');
    await control('self-review');publish('check',undefined,'not_independent');
    await control('no-log');publish('check',undefined,'missing_review');
    await control('bad-mac');publish('check',undefined,'invalid_attestation');
    await control('');assert.equal(publish('check').blocking,false);publish('verify');
    apply('publish.request',key);const submit=get('submit_pr');
    publish('publish_ref',submit.digest,'not_approved');assert.equal((await control('')).calls.publish_ref,undefined);
    await open(chair,'submit_pr');await wait(chair,h.difference);
    for(const width of [1280,360]){await chair.setViewportSize({width,height:800});await layout(chair,'submit-actual-'+width);}
    await clickSign(chair,'submit_pr');
    publish('publish_ref',get().digest,'not_approved');
    apply('work.trial.consume',{order,action:'submit_pr',digest:submit.digest,effect:'publish_ref'},1,'not_approved');
    await control('collision');publish('publish_ref',submit.digest,'ref_conflict');
    await control('base');publish('publish_ref',submit.digest,'base_mismatch');
    await control('');publish('publish_ref',submit.digest,'invalid_configuration',undefined,'CLADE_PUBLICATION_REF');
    assert.deepEqual(get('submit_pr').consumed,[]);
    await control('timeout');publish('publish_ref',submit.digest,'outcome_unknown');
    assert.equal(pending()[0].action,'publish_ref');publish('publish_ref',submit.digest,'possibly_sent');
    await control('future');publish('check',undefined,'receipt_conflict');assert.equal(pending().length,1);
    await control('move-ref');publish('check',undefined,'ref_conflict');assert.equal(pending().length,1);
    await control('restore-ref');publish('check');assert.equal(pending().length,0);
    publish('create_pr',get().digest,'not_approved');
    apply('publish.request',key,1);const prOnly=get('submit_pr');
    assert.deepEqual(prOnly.bundle.effects,['create_pr']);await open(chair,'submit_pr');await clickSign(chair,'submit_pr');
    publish('create_pr',submit.digest,'not_approved');
    await control('lost');publish('create_pr',prOnly.digest,'outcome_unknown');
    publish('create_pr',prOnly.digest,'possibly_sent');
    await control('truncated');publish('check',undefined,'incomplete_snapshot');assert.equal(pending().length,1);
    await control('closed');assert.equal(publish('check').number,42);assert.equal(pending().length,0);
    assert.deepEqual(get('submit_pr',1).consumed,['publish_ref']);assert.deepEqual(get('submit_pr').consumed,['create_pr']);
    console.log('PASS: separate signatures, atomic branch, real ref timeout and lost PR acknowledgement; query-only recovery');
    for(const [fault,code] of [['closed','pr_conflict'],['truncated','incomplete_snapshot'],['missing','file_mismatch'],['base','base_mismatch'],['collision','ref_conflict']]){
      await control(fault);publish('snapshot',undefined,code);
    }
    await control('');let q=publish('snapshot');assert.equal(q.number,42);
    assert.equal(publish('ci').check_id,707);
    publish('evidence',undefined,'missing_review');
    apply('merge.request',key,0,'evidence_required');
    await control('approve');
    for(const [fault,code] of [['app','untrusted_check'],['stale','untrusted_check'],['revoked','missing_review'],['protection','base_mismatch']]){
      await control(fault);publish('evidence',undefined,code);
    }
    await control('');publish('evidence',undefined,'stale_proposal');
    q=publish('snapshot',undefined,undefined,q.proposal);
    assert.equal(publish('ci').check_id,708);await control('approve');
    publish('evidence');apply('merge.request',key);
    let merge=get('merge');assert.equal(merge.bundle.target.proposal,q.proposal);
    assert.equal(merge.bundle.evidence.check.id,708);assert.equal(merge.bundle.evidence.review.id,709);
    publish('authorize',merge.digest,'not_approved');
    await three('merge');
    const pendingVote=await challenge(merger,'merge');await control('revoked');
    assert.equal((await post(merger,pendingVote)).error,'missing_review');assert.equal(get('merge').approved,false);
    await control('');assert.equal((await post(merger,pendingVote)).error,'unauthorized');
    async function recheck(){
      const old=q.proposal;
      q=publish('snapshot',undefined,undefined,old);assert.notEqual(q.proposal,old);
      publish('ci');await control('approve');publish('evidence');
      apply('merge.request',key,merge.bundle.serial);merge=get('merge');
      await three('merge');await open(merger,'merge');await clickSign(merger,'merge');
    }
    await recheck();
    for(const width of [1280,360]){await merger.setViewportSize({width,height:800});await layout(merger,'merge-actual-'+width);}
    publish('authorize',submit.digest,'not_approved');
    for(const [fault,code] of [['changed','untrusted_check'],['move-main','base_mismatch']]){
      await control(fault);publish('authorize',merge.digest,code);assert.deepEqual(get('merge').consumed,[]);
      await control(fault==='move-main'?'restore-main':'');
      assert.equal(get('merge').approved,false);publish('authorize',merge.digest,'not_approved');
      await recheck();
    }
    const facts=await control('');const permit=publish('authorize',merge.digest);
    assert.equal(permit.merge_sent,false);publish('authorize',merge.digest,'approval_used');
    assert.equal(facts.main,device.base);assert.deepEqual(facts.calls,{review:1,verify:1,publish_ref:1,create_pr:1,ci:5});
    assert.deepEqual(get('merge').consumed,['merge']);
    assert.equal(project('query','publication.get',key).permit.digest,permit.permit);
    apply('work.withdraw',{order,action:'submit_pr',digest:prOnly.digest,reason:'stop'},prOnly.bundle.serial);
    publish('snapshot',undefined,'submission_revoked');publish('ci',undefined,'submission_revoked');
    assert.equal(get('merge').approved,false);
    console.log('PASS: Q, independent CI and review, three new votes, single merge permit; merges 0',q.proposal,permit.permit);
  } finally {await Promise.all([provider.close(),checker?.close()]);}
};
