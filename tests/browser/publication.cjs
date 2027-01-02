// Isolated publication verification. Only the local controller gets credentials.
const {fork,spawnSync,execFileSync}=require('node:child_process');
const {join,dirname}=require('node:path');
const fs=require('node:fs'),assert=require('node:assert/strict');
const {once}=require('node:events');
const {randomBytes,createHash}=require('node:crypto');
const {repo}=require('./candidate-repo.cjs');
const {run,layout,wait,post}=require('./review.cjs');
const sha=b=>createHash('sha256').update(b).digest('hex');
const format=process.env.CLADE_FIXTURE_FORMAT;
const safe=Object.fromEntries(Object.entries(process.env).filter(([k])=>/^(PATH|WINDIR|SYSTEMROOT|TEMP|TMP|PATHEXT)$/i.test(k)));
module.exports=async({url,get,apply,sign,propose,open,project,checkpoint,chair,merger,officer,three,clickSign,challenge,vote})=>{
  const root=process.env.CLADE_PUBLICATION_ROOT,cli=process.env.CLADE_EXEC;
  const shipping=process.env.CLADE_PG_DATABASE==='work_ship';
  const recovery=process.env.CLADE_PG_DATABASE==='work_permits';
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
  const deliveryRoles=[];
  if(shipping){
    binding.delivery={version:2,release:'isolated-release',hook:sha(process.env.CLADE_PUBLICATION_HOOK)};
    for(const verb of ['merge','build','stage','promote','rollback']){
      for(const field of verb==='merge'?['key']:['key','proof']){
        const k=verb+'_'+field,role=field==='key'?verb.toUpperCase():k.toUpperCase();
        const secret=['PROMOTE_PROOF','ROLLBACK_PROOF'].includes(role)?process.env['CLADE_PUBLICATION_'+role]:randomBytes(32).toString('hex');
        credentials['CLADE_PUBLICATION_'+role]=secret;deliveryRoles.push(role);
        binding.delivery[k]=sha(secret);
      }
    }
    deliveryRoles.push('MERGE_PROOF','POST_MERGE');
    credentials.CLADE_PUBLICATION_POST_MERGE=randomBytes(32).toString('hex');
    binding.delivery.post_merge_key=sha(credentials.CLADE_PUBLICATION_POST_MERGE);
  }
  if(recovery||shipping){
    credentials.CLADE_PUBLICATION_MERGE_PROOF=randomBytes(32).toString('hex');
    binding.merge_actor=706;binding.merge_proof=sha(credentials.CLADE_PUBLICATION_MERGE_PROOF);
  }
  const test=process.env.CLADE_TEST_IMAGE,model=process.env.CLADE_MODEL_IMAGE;
  const host=process.env.CLADE_DOCKER_ENDPOINT;
  function start(checker){
    const allowed=checker?['READ','REVIEW','VERIFY','CI','VERIFY_PROOF','REVIEW_PROOF']:['READ','PR','REF',...deliveryRoles];
    const keys=Object.fromEntries(allowed.map(k=>['CLADE_PUBLICATION_'+k,credentials['CLADE_PUBLICATION_'+k]]));
    const child=fork(join(__dirname,'publication-service.cjs'),checker?['--checker']:[],{env:{...safe,...keys,...(shipping?{CLADE_SHIPMENT_SAMPLE:process.env.CLADE_SHIPMENT_SAMPLE,CLADE_MATRIX_ENDPOINT:host,CLADE_MATRIX_TS:process.env.CLADE_MATRIX_TS}:{}),CLADE_LONG_PROOF:recovery?'yes':'no',CLADE_FIXTURE_FORMAT:format,CLADE_PUBLICATION_ROOT:root,...(checker||shipping?{CLADE_TEST_IMAGE:test,CLADE_DOCKER_ENDPOINT:host}:{})},windowsHide:true,stdio:['ignore','ignore','inherit','ipc']});
    const closed=once(child,'close');
    const response=async()=>(await once(child,'message',{signal:AbortSignal.timeout(12000)}))[0];
    return {child,ready:response(),response,async control(msg){const p=response();child.send(msg);return p;},async close(){child.kill();await closed;}};
  }
  const provider=start(false);let checker;
  const control=async msg=>{
    const [a,b]=await Promise.all([provider.control(msg),checker.control(msg)]);
    return {...a,calls:{...a.calls,...b.calls},...(recovery?{attempts:[a.attempts,b.attempts]}:{})};
  };
  try{
    binding.local_port=(await provider.ready).port;checker=start(true);binding.checker_port=(await checker.ready).port;
    if(shipping){
      provider.child.on('message',msg=>{if(msg.verifyShipment)checker.child.send(msg);});
      checker.child.on('message',msg=>{if(msg.shipmentProof)provider.child.send(msg);});
    }
    await checkpoint('binding '+JSON.stringify(binding));
    const token=run(['device-add','reader-a','fixtures/m5-5/editor-cap.json']).token;
    const handoff=process.argv.length>2;
    if(handoff)assert.ok(['work_native','work_wide'].includes(process.env.CLADE_PG_DATABASE) && format);
    const second=handoff?run(['device-add','reader-b','fixtures/m5-5/editor-cap.json']).token:undefined;
    const renewal=process.env.CLADE_PG_DATABASE==='work_renew';
    const elapsed=process.env.CLADE_PG_DATABASE==='work_elapsed',reconcile=process.env.CLADE_PG_DATABASE==='work_reconcile';
    if(renewal||elapsed)propose(get().bundle.serial);
    await sign();
    let receipt,base;
    const daemon=join(dirname(cli),process.platform==='win32'?'clade-agentd.exe':'clade-agentd');
    if(handoff){
      const capability=require('../../fixtures/m5-5/editor-cap.json');
      const poll={op:'candidate.poll',capability,model_image:model,test_image:test};
      ({receipt,base}=await require('./candidate-peer.cjs')({url,a:token,b:second,get,poll,daemon,native:format}));
      // Both peer processes and their independent roots are gone before verification.
    }else{
      const device=repo(root,'device');const scratch=join(root,'scratch');fs.mkdirSync(scratch);
      const agent=spawnSync(daemon,[format?'native-once':'once','fixtures/m5-5/editor-cap.json'],{encoding:'utf8',windowsHide:true,timeout:50000,env:{...safe,CLADE_DEVICE_REPO:device.cwd,CLADE_DEVICE_ROOT:scratch,CLADE_DOCKER_ENDPOINT:host,CLADE_DEVICE_PORT:new URL(url).port,CLADE_DEVICE_TOKEN:token,CLADE_MODEL_IMAGE:model,CLADE_TEST_IMAGE:test}});
      assert.equal(agent.status,0,agent.stderr);receipt=JSON.parse(agent.stdout);
      base=device.base;
      assert.equal(receipt.status,'sealed');
      // No writer, checker or service can fall back to the device's workspace.
      for(const dir of [device.cwd,scratch]){
        assert.equal(dirname(dir),root);assert.ok(!fs.lstatSync(dir).isSymbolicLink());fs.rmSync(dir,{recursive:true,maxRetries:3});
      }
    }
    const reference=receipt.reference,order='work-1',key={reference,order};
    if(format){
      const verified=project('query','candidate.verify',key);
      assert.equal(verified.record.schema,2);
      const object=project('query','candidate.object',{...key,key:verified.record.body.entries[0].after.content.key});
      assert.equal(sha(object.text),object.object.sha256);
      assert.equal(project('query','publication.get',key).reference,reference);
      const old=spawnSync(cli,['query','-'],{input:JSON.stringify({schema:'clade.project.v1',workspace:'library',op:'candidate.verify',payload:key}),encoding:'utf8',windowsHide:true});
      assert.equal(JSON.parse(old.stderr).error.code,'unsupported_version');
    }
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
    // The first write has happened but its receipt transaction was interrupted.
    // Compare actual objects before and after check, not just the intent count.
    const git=(...args)=>execFileSync('git',args,{cwd:join(root,reference),env:safe,windowsHide:true,timeout:5000}).toString();
    const commits=()=>git('cat-file','--batch-all-objects','--batch-check=%(objecttype) %(objectname)')
      .trim().split('\n').filter(line=>line.startsWith('commit ')).map(line=>line.slice(7)).sort();
    const original=commits();
    assert.equal(original.length,2);assert.ok(original.includes(base));
    const firstHead=original.find(id=>id!==base);
    assert.ok(firstHead);
    publish('materialize',undefined,'possibly_sent');
    if(['work_frozen','work_missing'].includes(process.env.CLADE_PG_DATABASE)){
      const missing=process.env.CLADE_PG_DATABASE==='work_missing';
      if(missing){publish('check');await control('lost');publish('review',undefined,'outcome_unknown');}
      const admin=(body,error)=>{
        const p=spawnSync(cli,['baseline','-'],{env:{...process.env,...credentials},input:JSON.stringify(body),encoding:'utf8',windowsHide:true,timeout:45000});
        assert.equal(p.status,error?2:0,p.stderr);const r=JSON.parse(error?p.stderr:p.stdout);
        assert.equal(r.error,error);return r.result;
      };
      const gate=admin({op:'freeze'});
      const reopen={op:'resume',generation:gate.generation,reconciliation:sha('test-only')};
      assert.equal(pending().length,1);assert.equal(pending()[0].reference,reference);assert.equal(pending()[0].run,order);admin(reopen,'possibly_sent');
      publish('materialize',undefined,'recovery_required');
      if(missing){
        await control('self-review');publish('check',undefined,'not_independent');
        await control('no-log');publish('check',undefined,'missing_review');
        assert.equal(pending().length,1);await control('');
      }
      assert.equal(publish('check').historical,true);
      assert.equal(pending().length,0);publish('check',undefined,'not_pending');
      assert.equal(admin(reopen).frozen,false);
      publish('materialize',undefined,'not_approved');
      console.log('PASS: frozen archive only reconciled the original H; old grant remains revoked');return;
    }
    const h=publish('check');assert.deepEqual(publish('materialize'),h);
    assert.deepEqual(commits(),original);assert.equal(h.head.value,firstHead);
    assert.equal(git('rev-list','--parents','-1',h.head.value).trim(),h.head.value+' '+base);
    assert.equal(git('rev-parse',h.head.value+'^{tree}').trim(),receipt.tree.value);
    assert.equal(git('diff','--full-index','--no-renames',base,h.head.value),h.difference);
    assert.equal(h.diff,receipt.diff);assert.equal(git('cat-file','commit',h.head.value),h.commit);
    console.log('PASS: independent H and readable Git diff from sealed objects only',reference,h.head.value,h.tree.value,h.diff);
    if(format){
      assert.equal(h.head.algorithm,format);
      const raw=git('diff-tree','-r','--raw','-z','--no-abbrev','--no-renames','--no-commit-id',base,firstHead);
      const zero='0'.repeat(format==='sha1'?40:64);
      const paths=require('./candidate-repo.cjs').paths;
      const oid=(ref,path)=>git('rev-parse',ref+':'+path).trim();
      const old=oid(base,paths[0]);
      assert.equal(raw,':100644 100644 '+old+' '+oid(firstHead,paths[0])+' M\0'+paths[0]+'\0'+
        ':000000 100644 '+zero+' '+oid(firstHead,paths[1])+' A\0'+paths[1]+'\0');
      assert.equal(sha(raw),h.raw_sha256);
      assert.equal(git('cat-file','blob',h.head.value+':.gitignore'),'ignored\n');
      assert.equal(get().bundle.schema,'clade.work.v2');
    }
    if(shipping){
      publish('review');publish('verify');apply('publish.request',key);
      await open(chair,'submit_pr');await clickSign(chair,'submit_pr');
      const submit=get('submit_pr');
      publish('publish_ref',submit.digest);publish('create_pr',submit.digest);
      const webhook=async (extra={},bad=false)=>{
        const payload=JSON.stringify({number:42,repository:{id:701,full_name:'lab/catalog'},installation:{id:702},pull_request:{number:42,head:{repo:{id:701},sha:h.head.value,ref:'clade/'+reference},base:{ref:'main',repo:{id:701}}},...extra});
        const tag=require('node:crypto').createHmac('sha256',bad?'wrong':process.env.CLADE_PUBLICATION_HOOK).update(payload).digest('hex');
        return (await fetch(new URL('/github',url),{method:'POST',headers:{'content-type':'application/json','x-github-event':'pull_request','x-github-delivery':'b5915595-0603-4417-b3a0-a72975f37a08','x-hub-signature-256':'sha256='+tag},body:payload})).status;
      };
      assert.equal(await webhook({},true),400);assert.equal(await webhook(),200);
      assert.equal(await webhook(),200);assert.equal(await webhook({changed:true}),400);
      publish('snapshot');publish('ci');await control('approve');publish('evidence');
      apply('merge.request',key);await three('merge');await open(merger,'merge');await clickSign(merger,'merge');
      const merge=get('merge'),permit=publish('authorize',merge.digest);
      async function send(op,approval,expected,previous){
        const child=require('node:child_process').spawn(cli,['publish','-'],{windowsHide:true,timeout:125000,env:{...process.env,...credentials}});
        const done=once(child,'close');
        let data='';for(const stream of [child.stdout,child.stderr])stream.on('data',chunk=>{data+=chunk.toString();});
        child.stdin.end(JSON.stringify({...key,op,approval,previous}));
        const [code]=await done,v=JSON.parse(data);
        assert.equal(code,expected?2:0,op+' '+v.error);
        assert.equal(v.error,expected,op+' '+v.error);
        return v.result;
      }
      await require('./shipment.cjs')({permit,merge,publish,send,pending,control,get,open,clickSign,officer,run,layout,checkpoint,three,merger});
      if(['conflict','exhausted'].includes(process.env.CLADE_DELIVERY_FAULT))return;
      if(process.env.CLADE_SHIPMENT_PAIR==='yes'){
        await checkpoint('shipment-next');await control('shipment-next');
        const original=key.reference;
        await sign();
        const cwd=join(root,'second-device'),scratch=join(root,'second-scratch');
        const env={...safe,GIT_CONFIG_GLOBAL:join(root,'empty'),GIT_CONFIG_NOSYSTEM:'1',GIT_TERMINAL_PROMPT:'0'};
        execFileSync('git',['-c','core.hooksPath=/dev/null','-c','core.autocrlf=false','clone','--no-local','--no-hardlinks',join(root,'remote.git'),cwd],{env,windowsHide:true,timeout:8000});
        fs.mkdirSync(scratch);
        const second=spawnSync(daemon,['once','fixtures/m5-5/editor-cap.json'],{encoding:'utf8',windowsHide:true,timeout:50000,env:{...safe,CLADE_DEVICE_REPO:cwd,CLADE_DEVICE_ROOT:scratch,CLADE_DOCKER_ENDPOINT:host,CLADE_DEVICE_PORT:new URL(url).port,CLADE_DEVICE_TOKEN:token,CLADE_MODEL_IMAGE:model,CLADE_TEST_IMAGE:test}});
        assert.equal(second.status,0,second.stderr);
        key.reference=JSON.parse(second.stdout).reference;assert.ok(key.reference&&key.reference!==original);
        for(const dir of [cwd,scratch]){assert.equal(dirname(dir),root);assert.ok(!fs.lstatSync(dir).isSymbolicLink());fs.rmSync(dir,{recursive:true,maxRetries:3});}
        publish('materialize');publish('review');publish('verify');
        apply('publish.request',key,1);await vote(chair,'submit_pr');
        const sub=get('submit_pr');
        publish('publish_ref',sub.digest);publish('create_pr',sub.digest);publish('snapshot');publish('ci');await control('approve');publish('evidence');
        apply('merge.request',key,2);await three('merge');await vote(merger,'merge');
        const m=get('merge'),p=publish('authorize',m.digest);
        assert.equal(publish('merge',m.digest,undefined,p.permit).state,'confirmed');
        assert.equal((await send('build')).state,'confirmed');assert.equal((await send('stage')).state,'confirmed');
        const plan=publish('plan_promote');await vote(officer,'promote');
        assert.equal((await send('promote',plan.digest)).state,'confirmed');
        const back=publish('plan_rollback');assert.equal(get('rollback').bundle.shipment.source,original);
        await open(officer,'rollback');await clickSign(officer,'rollback');
        const revoke=()=>apply('work.withdraw',{order,action:'submit_pr',digest:submit.digest,reason:'revoke predecessor'},submit.bundle.serial);
        if(process.env.CLADE_DELIVERY_FAULT==='revoked'){
          revoke();
          publish('rollback',back.digest,'not_approved');
          assert.equal((await control('')).calls.rollback,undefined);
          console.log('PASS: explicit predecessor withdrawal after authority and card replacement stops approved rollback');
        }else{
        await control('lost');await send('rollback',back.digest,'outcome_unknown');
        await control('');
        const recovered=publish('reconcile',undefined,undefined,pending()[0].intent);assert.equal(recovered.state,'confirmed');
        const stats=await control('');assert.equal(stats.calls.rollback,1);assert.equal(stats.calls.promote,2);
        assert.equal(stats.calls.merge,2);assert.equal(stats.calls.build,2);
        revoke();
        console.log('PASS: two independent candidates, two promotions and signed rollback to predecessor bytes, no rebuild',original,key.reference);
        }
        await checkpoint('shipment-revoke');
        apply('work.withdraw',{order,action:'submit_pr',digest:sub.digest,reason:'stop'},sub.bundle.serial);
      }else {
        if(process.env.CLADE_SHIPMENT_SAMPLE){
          for(const path of merge.bundle.paths)assert.equal(run(['query','-'],{op:'context',repository:'catalog',path}).as_built.length,1);
          const revised=apply('amend',{...require('../../fixtures/m5-5/design.json').payload,draft:{body:'# 第二版\n新增验收项',paths:['src/catalog/**']}},1);
          assert.equal(revised.document.revision,2);
          for(const path of merge.bundle.paths)assert.equal(run(['query','-'],{op:'context',repository:'catalog',path}).as_built,undefined);
          console.log('PASS: both knowledge paths hidden on design revision',process.env.CLADE_SHIPMENT_SAMPLE);
        }
        apply('work.withdraw',{order,action:'submit_pr',digest:submit.digest,reason:'stop'},submit.bundle.serial);
      }
      assert.equal(run(['query','-'],{op:'context',repository:'catalog',path:merge.bundle.paths[0]}).as_built,undefined);
      return;
    }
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
    const ci=publish('ci');assert.equal(ci.check_id,707);
    if(format){
      assert.equal(ci.record.schema,2);
      assert.equal(ci.record.body.git_materials.length,3);
      function checkArchive(error){
        const p=spawnSync(cli,['baseline','-'],{env:{...process.env,...credentials},input:JSON.stringify({op:'verify_all'}),encoding:'utf8',windowsHide:true,timeout:45000});
        assert.equal(p.status,error?2:0,p.stderr);const r=JSON.parse(error?p.stderr:p.stdout);
        if(error)assert.equal(r.error,error);else assert.equal(r.result.sealed,1);
      }
      checkArchive();
      for(const fault of ['activation','authority','part','consumed','proposal']){
        await checkpoint('archive '+fault);
        checkArchive('material_unavailable');
        await checkpoint('archive restore-'+fault);
        checkArchive();
      }
      const cache=join(root,reference),lost=join(root,'unavailable');
      assert.equal(dirname(cache),root);assert.ok(!fs.lstatSync(cache).isSymbolicLink());
      fs.renameSync(cache,lost);
      try {
        checkArchive('material_unavailable');
        const wrong=format==='sha1'?'sha256':'sha1';
        execFileSync('git',['init','--bare','--template=','--object-format='+wrong,'--initial-branch=main',cache],{env:safe,windowsHide:true,timeout:5000});
        assert.equal(git('rev-parse','--show-object-format').trim(),wrong);
        checkArchive('material_unavailable');
      } finally {
        if(fs.existsSync(cache)){
          assert.equal(fs.realpathSync(cache),cache);assert.equal(dirname(cache),root);
          fs.renameSync(cache,join(root,'wrong-format'));
        }
        fs.renameSync(lost,cache);
      }
      checkArchive();
      console.log('PASS: native Candidate/PR proof',format,ci.record.body.git_materials.map(m=>m.role));
      return;
    }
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
    if(recovery){
      // Crossing the signature window before issue closes the application only.
      await checkpoint('permit-unsigned');await control('clock-1');
      publish('authorize',merge.digest,'approval_expired');
      apply('merge.request',key,merge.bundle.serial);merge=get('merge');
      assert.equal(merge.bundle.merge_slot.generation,1);
      await three('merge');await open(merger,'merge');await clickSign(merger,'merge');
    }
    const facts=await control('');const permit=publish('authorize',merge.digest);
    assert.equal(permit.merge_sent,false);publish('authorize',merge.digest,'approval_used');
    assert.equal(facts.main,base);assert.deepEqual(facts.calls,{review:1,verify:1,publish_ref:1,create_pr:1,ci:5});
    assert.deepEqual(get('merge').consumed,['merge']);
    assert.equal(project('query','publication.get',key).permit.digest,permit.permit);
    if(recovery)await require('./permit.cjs')({key,credentials,permit,merge,apply,get,project,publish,pending,checkpoint,three,open,merger,clickSign,control,provider,post,pendingVote});
    apply('work.withdraw',{order,action:'submit_pr',digest:prOnly.digest,reason:'stop'},prOnly.bundle.serial);
    publish('snapshot',undefined,'submission_revoked');publish('ci',undefined,'submission_revoked');
    assert.equal(get('merge').approved,false);
    if(recovery){
      assert.deepEqual(facts.attempts,[2,7]);
      const end=await control('');
      assert.equal(end.main,base);
      assert.deepEqual(end.calls,{review:1,verify:1,publish_ref:1,create_pr:1,ci:6});
      assert.deepEqual(end.attempts,[2,8]);
      console.log('PASS: G4 four permits, pre-auth non-GET 2+7 -> 2+8 (one CI), unchanged main, merges 0');
    }else if(!shipping)console.log('PASS: Q, independent CI and review, three new votes, single merge permit; merges 0',q.proposal,permit.permit);
  } finally {await Promise.all([provider.close(),checker?.close()]);}
};
