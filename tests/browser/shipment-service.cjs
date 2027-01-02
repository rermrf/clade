// Disposable peer. Git effects, guest checks and installed bytes are real.
// Only the checker process may attest to the controlled observations.
const fs=require('node:fs'),assert=require('node:assert/strict');
const {join}=require('node:path');
const {spawnSync}=require('node:child_process');
const {createHmac}=require('node:crypto');
module.exports=({root,remote,bare,git,safe,put,sha,digest,encode,secret,nowMs,snapshot,close})=>{
  const records=new Map(),seen=new Set(),pointers=new Map();
  const v2=(k,v)=>sha('clade/'+k+'/v2\n'+encode(v));
  const sign=(key,body,kind='delivery_result')=>({body,mac:createHmac('sha256',secret(key)).update('clade/'+kind+'/v1\n'+encode(body)).digest('hex')});
  const read=k=>{assert.match(k,/^[a-f0-9]{64}$/);return fs.readFileSync(join(root,k+'.bin'));};
  const builds=new Map();
  function remember(artifact,evidence){
    const key=artifact.key+'/'+evidence;
    assert.equal(builds.has(key),false);
    builds.set(key,{...artifact,evidence});
  }
  const sample=process.env.CLADE_SHIPMENT_SAMPLE;
  function project(r,bytes){
    const parts=['search.cjs','search.test.cjs'].map(name=>git(remote,['cat-file','blob',r.merge.commit.value+':src/catalog/'+name]));
    return require('../../fixtures/m5-5/delivery/matrix.cjs')(sample,parts,bytes);
  }
  function projectSmoke(r,installed,fault){
    const record=project(r,installed).record;
    const check=spawnSync(process.execPath,['-e',"const r=JSON.parse(require('node:fs').readFileSync(0));if(!r.ready||!Object.keys(r.results).length)process.exitCode=1"],{env:safe,windowsHide:true,timeout:3000,input:JSON.stringify({ready:fault!=='smoke-fail',results:record.results})});
    return {log:JSON.stringify(record),exit:check.status??125};
  }
  function guest(bytes,compile,failure=false){
    const program=compile?`const s=require('fs').readFileSync(0,'utf8');new (require('vm').Script)(s);process.stdout.write(s)`:
      `const s=require('fs').readFileSync(0,'utf8');require('fs').writeFileSync('/tmp/module.cjs',s);const f=require('/tmp/module.cjs');process.stdout.write(JSON.stringify([f('Other','Other'),f('Other','Oth')]))`;
    const result=spawnSync('docker',['--host',process.env.CLADE_DOCKER_ENDPOINT,'run','--rm','-i','--pull=never','--network=none','--cap-drop=ALL','--read-only','--security-opt=no-new-privileges','--pids-limit=64','--memory=256m','--cpus=1','--user=1000:1000','--tmpfs=/tmp:uid=1000,gid=1000,size=4m','--entrypoint=/usr/bin/timeout','sha256:'+process.env.CLADE_TEST_IMAGE,'5','node','-e',program+(failure?';process.exitCode=1':'')],{input:bytes,windowsHide:true,timeout:10000,env:safe,maxBuffer:65536});
    if(compile){assert.equal(result.status,0);return result.stdout;}
    const observed=result.stdout?.toString()??'';
    const status=result.status??(result.error?.code==='ETIMEDOUT'?124:125);
    // Distinguish failed assertions and infrastructure failures without
    // persisting guest-controlled output in knowledge or diagnostic logs.
    const matched=observed==='[true,false]';
    return {exit:status||Number(!matched),log:JSON.stringify({status,matched,sha256:sha(observed)})};
  }
  function merge(r){
    const {base,head,tree,intent,permit}=r;
    const state=snapshot(),pr=state.pulls[0];
    assert.ok(state.strict&&state.base_guard&&state.protected&&pr.open&&pr.mergeable&&!pr.draft);
    assert.equal(state.protection,r.protection);assert.deepEqual(pr.head,head);
    assert.equal(pr.number,r.proposal.number);assert.equal(state.review.decision,'approved');
    assert.equal(state.check.q,permit.q);assert.equal(state.review.q,permit.q);
    assert.equal(state.check.id,r.evidence.check.id);assert.equal(state.review.id,r.evidence.review.id);
    assert.equal(bare('rev-parse',head.value+'^{tree}'),tree.value);
    const raw='tree '+tree.value+'\nparent '+base.value+'\nparent '+head.value+'\nauthor Gateway <lab@example.invalid> 1700000000 +0000\ncommitter Gateway <lab@example.invalid> 1700000000 +0000\n\nMerge PR #'+pr.number+'\n\nClade-Intent: '+intent+'\n';
    const commit={algorithm:head.algorithm,value:put('commit',raw)};
    assert.ok(nowMs()<r.expires_ms);
    git(remote,['update-ref','--stdin'],'start\nverify refs/heads/'+pr.branch+' '+head.value+'\nupdate refs/heads/main '+commit.value+' '+base.value+'\nprepare\ncommit\n');
    close(commit);
    assert.equal(bare('rev-list','--parents','-1',commit.value),[commit.value,base.value,head.value].join(' '));
    return sign('MERGE_PROOF',{outcome:'confirmed',request:permit,request_digest:digest('publication_request',r),commit,raw,tree,parents:[base,head],actor:706,applied_ms:nowMs(),guard:'atomic_base_head',closed:true},'merge_result');
  }
  let pending;
  function receive(msg){
    if(msg.shipmentProof){pending(msg.shipmentProof);pending=undefined;return;}
    const {r,body}=msg.verifyShipment;
    const build=r.action==='build',post=r.action==='post_merge',started_ms=nowMs();
    const bytes=post?git(remote,['cat-file','blob',r.merge.commit.value+':src/catalog/search.cjs']):read(build?body.artifact.key:r.intent),artifact=sha(bytes);
    if(!post)assert.equal(artifact,build?body.artifact.sha256:r.operation.artifact);
    const stage=post?'pr':r.action;
    // Reproduce the build directly from M, then compare bytes. Later
    // operations check the installed artifact and never compile a replacement.
    const reproduce=build&&!r.existing;
    const probe=sample&&!post?project(r,reproduce?undefined:bytes):undefined;
    if(probe && reproduce)assert.deepEqual(probe.bytes,bytes);
    const matrix=probe?.record;
    if(!matrix)assert.deepEqual(bytes,git(remote,['cat-file','blob',r.merge.commit.value+':src/catalog/search.cjs']));
    const check=matrix?{exit:0,log:JSON.stringify(matrix)}:guest(bytes,false);
    const log='protected:'+check.log+':'+artifact;
    const finished_ms=nowMs(),reg=r.registry;
    const results=r.spec.body.criteria.filter(rule=>rule.stages.includes(stage)).map(rule=>{
      const actual=matrix?matrix.results[rule.id]:{kind:'exit',value:check.exit};
      assert.ok(actual);
      const exit=actual.kind==='exit'?actual.value:check.exit;
      const passed=!exit&&encode(actual)===encode(rule.expected);
      return {criterion_id:rule.id,check_ref:rule.check,result_schema_ref:rule.result_schema_ref,actual,exit,verdict:passed?'pass':'fail',log_ref:'independent',log_sha256:sha(log),elapsed_ms:finished_ms-started_ms};
    });
    const subject_facts=post?v2('reverified',r.merge):build?v2('artifact',body.artifact):v2('installation',{operation:r.operation,applied_ms:body.applied_ms,smoke:body.smoke,readback:body.readback});
    const mergeRef=v2('merge_fact',r.merge);
    const git_materials=[...r.git,{role:'merge',object_kind:'commit',oid:r.merge.commit,raw_sha256:sha(r.merge.raw)}];
    for(const m of git_materials)assert.equal(sha(git(remote,['cat-file',m.object_kind,m.oid.value])),m.raw_sha256);
    const evidence={kind:'evidence',schema:2,workspace:r.workspace,repo_id:r.repo_id,origin:'fixture',rev:1,id:r.intent,body:{
      subject:r.subject,stage:post?'pr':r.action,change_ref:r.source,subject_facts,...(build||post?{}:{environment:r.operation.environment}),invocation_id:r.intent,attempt:r.attempt,
      git_materials,materials:[body.request_digest,mergeRef,...(post?[]:[artifact]),...git_materials.map(m=>v2('git_material',m))].sort(),previous_evidence:[mergeRef],
      issuer:{principal:reg.body.issuer,registry_rev:reg.rev,verifier_digest:reg.body.verifier_digest},
      started_ms,finished_ms,valid_until_ms:r.expires_ms,results}};
    const statement=v2('evidence',evidence);evidence.body.attestation_ref=r.intent;
    process.send({shipmentProof:sign('VERIFY_PROOF',{evidence,statement,attestation:r.intent,logs:{independent:log}})});
  }
  async function execute(r,fault){
    if(r.action==='merge')return merge(r);
    const main=r.main||r.merge.commit;
    const state=snapshot();
    assert.ok(state.protected&&state.base_guard&&state.strict);
    assert.equal(state.protection,r.protection);assert.equal(state.pulls.length,1);
    assert.equal(state.pulls[0].open,false);assert.deepEqual(state.pulls[0].merged,main);
    assert.equal(bare('rev-parse','main'),main.value);
    const body={outcome:'completed',main,request_digest:v2('delivery_request',r),intent:r.intent};
    if(r.action==='post_merge'){
      const state=snapshot();
      assert.equal(state.pulls[0].open,false);assert.deepEqual(state.pulls[0].merged,main);
      assert.ok(state.strict&&state.protected&&state.base_guard);
      Object.assign(body,{closed:true,protection:state.protection,applied_ms:nowMs()});
      body.verification=await new Promise(resolve=>{pending=resolve;process.send({verifyShipment:{r,body}});});
      if(r.existing){
        const check={...r,action:'build',build:r.existing.build,intent:v2('build_recheck',[r.intent,r.existing.key])};
        const fact={outcome:'completed',artifact:r.existing,applied_ms:body.applied_ms,request_digest:v2('delivery_request',check)};
        fact.verification=await new Promise(resolve=>{pending=resolve;process.send({verifyShipment:{r:check,body:fact}});});
        body.rechecked=fact;
        remember(r.existing,v2('build_recheck_proof',fact));
      }
      return sign('BUILD_PROOF',body);
    }
    const k=v2('build',r.build),op=r.operation;
    assert.equal(bare('rev-parse',r.merge.commit.value+'^{tree}'),r.build.tree.value);
    if(r.action==='build'){
      const src=git(remote,['cat-file','blob',main.value+':src/catalog/search.cjs']);
      const bytes=sample?project(r).bytes:guest(src,true);
      body.artifact={key:k,build:r.build,evidence:v2('build_proof',[r.merge,k,r.build.inputs]),sha256:sha(bytes)};
      fs.writeFileSync(join(root,k+'.bin'),bytes,{flag:'wx'});
      body.applied_ms=nowMs();
    }else{
      const previous=pointers.get(op.environment);
      assert.deepEqual(r.plan_proof.body.preview,r.preview);
      assert.ok(r.plan_proof.body.until>=op.expires_ms);
      assert.equal(op.previous,previous?.delivery_id||'empty');
      assert.equal(r.preview.state_ref,v2('installed_state',[op.environment,op.target_id,previous?.intent||'empty']));
      assert.deepEqual(r.changes,{[op.target_id]:previous?'update':'create'});
      assert.equal(op.k,k);assert.equal(op.intent,r.intent);assert.equal(op.action,r.action);
      assert.deepEqual(op.input_evidence_refs,[r.preview.artifact.evidence,v2('preview',[r.preview,r.changes])]);
      if(op.action==='promote'){
        const staged=pointers.get('preview');
        assert.equal(staged.intent,r.stage);
        assert.equal(staged.target_id,'isolated-preview');
        assert.equal(staged.target_id,r.plan_proof.body.staged.target);
        assert.equal(sha(read(staged.intent)),op.artifact);
      }
      if(op.action==='rollback'){
        assert.equal(previous.action,'promote');
        assert.equal(op.delivery_id,previous.previous);
        const parent=Array.from(records.values()).find(e=>e.body.readback?.delivery===op.delivery_id&&e.body.receipt?.issuer==='promote-v2');
        assert.equal(parent.body.readback.sha256,op.artifact);
        assert.equal(parent.body.verification.body.evidence.body.subject.spec.digest,op.spec_ref);
      }
      const bytes=read(k);assert.equal(sha(bytes),op.artifact);assert.ok(nowMs()<op.expires_ms);
      fs.writeFileSync(join(root,r.intent+'.bin'),bytes,{flag:'wx'});
      pointers.set(op.environment,op);body.applied_ms=nowMs();
      const installed=read(r.intent);
      body.readback={delivery:op.delivery_id,intent:r.intent,sha256:sha(installed)};
      body.preview=r.preview;body.changes=r.changes;
      // A read-only lookup can recover this signed partial fact even if
      // the smoke process or independent signer dies immediately here.
      const fact=sign(r.action.toUpperCase()+'_PROOF',{...body,outcome:'installed',operation:r.operation});
      fs.writeFileSync(join(root,r.intent+'.installed'),JSON.stringify(fact),{flag:'wx'});
      let smoke;
      try{
        smoke=sample?projectSmoke(r,installed,fault):guest(installed,false,fault==='smoke-fail');
      }catch(e){
        smoke={log:'smoke execution failed',exit:e.code==='ETIMEDOUT'?124:125};
      }
      body.smoke={...smoke,sha256:sha(smoke.log)};
    }
    body.verification=await new Promise(resolve=>{pending=resolve;process.send({verifyShipment:{r,body}});});
    if(!op)remember(body.artifact,v2('verified_build',[body.artifact,body.verification]));
    if(op){
      const issuer=r.action+'-v2',result_evidence_ref=v2('delivery_evidence',body.verification);
      body.receipt={schema:'receipt.v2',operation_ref:op.intent,operation_digest:v2('operation',op),applied_ms:body.applied_ms,actual_previous:op.previous,installed_sha256:body.readback.sha256,result_evidence_ref,issuer,attestation_ref:v2('installation_proof',[op.intent,result_evidence_ref,issuer])};
    }
    return sign(r.action.toUpperCase()+'_PROOF',body);
  }
  async function serve(req,res,path,fault,calls){
    const id=path.slice('delivery/'.length);assert.match(id,/^[a-f0-9]{64}$/);
    const write=req.method==='POST';
    if(write){
      let data='';for await(const chunk of req){data+=chunk;assert.ok(data.length<2**20);}
      const r=JSON.parse(data);
      assert.ok(['merge','post_merge','build','stage','promote','rollback'].includes(r.action));
      const key=secret(r.action.toUpperCase());assert.ok(key);assert.equal(req.headers.authorization,'Bearer '+key);
      assert.equal(r.schema,'clade.delivery.v2');assert.equal(r.origin,'fixture');assert.equal(r.repository_id,701);assert.equal(r.installation,702);
      assert.equal(id,r.intent);assert.ok(!seen.has(id)&&nowMs()<r.expires_ms);
      seen.add(id);calls[r.action]=(calls[r.action]||0)+1;
      const result=await execute(r,fault);
      fs.writeFileSync(join(root,id+'.result'),JSON.stringify(result),{flag:'wx'});
      records.set(id,result);
      if(fault==='lost'){records.delete(id);return res.destroy();}
    }else{
      assert.equal(req.method,'GET');assert.equal(req.headers.authorization,'Bearer '+secret('READ'));
    }
    if(!records.has(id)){
      const saved=join(root,id+'.result'),partial=join(root,id+'.installed');
      if(!fs.existsSync(saved)){
        if(!fs.existsSync(partial))return res.writeHead(404).end();
        const result=JSON.parse(fs.readFileSync(partial,'utf8'));
        assert.equal(sha(read(id)),result.body.readback.sha256);
        return res.writeHead(200,{'content-type':'application/json'}).end(JSON.stringify({repository_id:701,installation:702,result}));
      }
      records.set(id,JSON.parse(fs.readFileSync(saved,'utf8')));
    }
    let result=records.get(id);
    if(fault==='only-installed')result=JSON.parse(fs.readFileSync(join(root,id+'.installed'),'utf8'));
    if(fault==='wrong-merge'&&result.body.raw){
      result=sign('MERGE_PROOF',{...result.body,raw:result.body.raw+'unexpected trailer\n'},'merge_result');
    }
    if(['pending','conflict','missing-outcome'].includes(fault)&&result.body.receipt){
      const body=structuredClone(result.body);
      if(fault==='missing-outcome')delete body.outcome;else body.outcome=fault;
      result=sign(body.receipt.issuer.split('-')[0].toUpperCase()+'_PROOF',body);
    }
    if(fault==='wrong-time'&&result.body.receipt){
      const body=structuredClone(result.body);
      body.applied_ms=body.receipt.applied_ms=1;
      result=sign(body.receipt.issuer.split('-')[0].toUpperCase()+'_PROOF',body);
    }
    res.writeHead(write?201:200,{'content-type':'application/json','connection':'close'}).end(JSON.stringify({repository_id:701,installation:702,result}));
  }
  function preview(path,fault){
    const [,action,key,evidence]=path.split('/'),stage=action==='stage';
    assert.match(evidence,/^[0-9a-f]{64}$/);
    const environment=stage?'preview':'release',target_id='isolated-'+environment;
    const current=pointers.get(environment),previous=current?.delivery_id||'empty';
    const state_ref=v2('installed_state',[environment,target_id,current?.intent||'empty']);
    const artifact=builds.get(key+'/'+evidence);assert.equal(sha(read(key)),artifact.sha256);
    const preview={state_ref,artifact:structuredClone(artifact),environment,target_id,previous,resources:[target_id]};
    if(fault==='wrong-artifact')preview.artifact.sha256='0'.repeat(64);
    if(fault==='drift')preview.previous='unexpected';
    const changes={[target_id]:fault==='delete'?'delete':current?'update':'create'};
    const plan={action,repository_id:701,installation:702,preview,changes,until:nowMs()+900000};
    if(action==='promote'){
      const staged=pointers.get('preview');
      plan.staged={target:staged.target_id,intent:staged.intent,sha256:sha(read(staged.intent))};
      if(fault==='stage-drift')plan.staged.intent='f'.repeat(64);
    }
    return sign(action.toUpperCase()+'_PROOF',plan);
  }
  return {receive,serve,preview};
};
