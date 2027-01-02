const assert=require('node:assert/strict');
module.exports=async({permit,merge,publish,send,pending,control,get,open,clickSign,officer,run,layout,checkpoint,three,merger})=>{
  const history=()=>publish('history').items;
  const check=()=>publish('reconcile',undefined,undefined,pending()[0].intent);
  publish('build',undefined,'not_approved');
  await control('lost');
  publish('merge',merge.digest,'outcome_unknown',permit.permit);
  assert.equal(pending().length,1);
  publish('merge',merge.digest,'approval_used',permit.permit);
  if(process.env.CLADE_DELIVERY_FAULT==='conflict'){
    await control('wrong-merge');
    assert.equal(check().state,'conflict');
    await control('');
    const later=check();
    assert.equal(later.matches_request,true);assert.equal(later.frozen,true);
    publish('build',undefined,'not_approved');
    assert.equal(pending().length,1);assert.equal((await control('')).calls.merge,1);
    console.log('PASS: wrong signed merge bytes freeze the slot, later observations retained without restoring eligibility');
    return;
  }
  await control('');
  assert.equal(check().state,'confirmed');
  assert.equal(pending().length,0);
  const priorBuild=process.env.CLADE_SHIPMENT_PAIR==='yes';
  if(priorBuild)assert.equal((await send('build')).state,'confirmed');
  const grant='7'.repeat(64);
  await checkpoint('shipment-expire');await control('shipment-expire');
  assert.equal(get('develop').approved,false);
  publish('build',undefined,'not_approved');
  await control('protection');publish('post_merge',undefined,'base_mismatch',grant);
  await control('');
  assert.equal((await send('post_merge',undefined,undefined,grant)).state,'confirmed');
  publish('plan_post_merge',undefined,undefined,grant);
  await three('merge');await open(merger,'merge');await clickSign(merger,'merge');
  const renewed=get('merge');assert.equal(renewed.bundle.post_merge.original,merge.digest);
  publish('authorize',renewed.digest,'not_approved');
  if(!priorBuild)assert.equal((await send('build')).state,'confirmed');
  publish('build',undefined,'approval_used');
  for(const fault of ['delete','wrong-artifact','drift']){
    await control(fault);publish('stage',undefined,'unsafe_preview');
  }
  assert.equal(pending().length,0);
  await control('smoke-fail');
  const failed=await send('stage');
  assert.equal(failed.state,'failed');
  assert.equal(failed.appendix,undefined);
  publish('plan_promote',undefined,'ineligible_predecessor');
  publish('stage',undefined,'invalid_predecessor');
  if(process.env.CLADE_DELIVERY_FAULT==='exhausted'){
    const second=await send('stage',undefined,undefined,failed.intent);
    assert.equal(second.state,'failed');
    publish('stage',undefined,'invalid_predecessor',failed.intent);
    const last=await send('stage',undefined,undefined,second.intent);
    assert.equal(last.state,'failed');
    publish('stage',undefined,'attempts_exhausted',last.intent);
    assert.equal((await control('')).calls.stage,3);
    console.log('PASS: three real failed smoke checks exhaust the budget, no fourth send or appendix');
    return;
  }
  await control('');
  await send('stage',undefined,'database_error',failed.intent);
  assert.equal(pending().length,1);
  assert.equal(history().at(-1).state,'possibly_sent');
  await control('only-installed');
  const incomplete=check();
  assert.equal(incomplete.reason,'verification_incomplete');assert.equal(incomplete.installed.intent,pending()[0].intent);
  for(const invalid of ['pending','conflict','missing-outcome','wrong-time']){
    await control(invalid);
    const unresolved=check();
    assert.equal(unresolved.state,'possibly_sent');assert.equal(unresolved.appendix,undefined);
    assert.equal(pending().length,1);
  }
  await control('');
  const success=check();
  assert.equal(success.state,'confirmed');
  assert.ok(success.appendix);
  publish('reconcile',undefined,'not_pending',success.intent);
  for(const path of merge.bundle.paths){
    const a=run(['query','-'],{op:'context',repository:'catalog',path}).as_built;
    assert.equal(a.length,1);assert.equal(a[0].stage,success.intent);
    assert.equal(a[0].operation.input_evidence_refs[0],a[0].evidence_refs[0]);
    const sample=process.env.CLADE_SHIPMENT_SAMPLE;
    if(sample){
      const rules=require('../../fixtures/m5-5/contracts/vectors.json').vectors.find(v=>v.name===sample).acceptance.body.criteria;
      assert.deepEqual(a[0].results.map(r=>[r.criterion_id,r.actual]),rules.map(r=>[r.id,r.expected]));
      console.log('PASS: installed',sample,path,a[0].artifact,a[0].criteria.length);
    }else assert.equal(a[0].results[0].actual.value,0);
  }
  for(const fault of ['stage-drift','drift']){
    await control(fault);publish('plan_promote',undefined,'unsafe_preview');
  }
  await control('');
  const plan=publish('plan_promote');
  assert.equal(get('promote').bundle.shipment.stage,success.intent);
  publish('promote',plan.digest,'not_approved');
  await open(officer,'promote');
  for(const width of [1280,360]){await officer.setViewportSize({width,height:800});await layout(officer,'release-v2-'+width);}
  await clickSign(officer,'promote');
  await control('stage-drift');publish('promote',plan.digest,'unsafe_preview');
  assert.equal(pending().length,0);
  await control('lost');
  await send('promote',plan.digest,'outcome_unknown');
  await control('');
  assert.equal(check().state,'confirmed');
  publish('promote',plan.digest,'not_approved');
  publish('plan_rollback',undefined,'ineligible_predecessor');
  assert.equal(history().filter(x=>x.action==='build').length,1);
  assert.deepEqual(history().map(x=>x.state),['confirmed','confirmed','confirmed','failed','confirmed','confirmed']);
  const facts=await control('');
  assert.equal(facts.calls.merge,1);assert.equal(facts.calls.stage,2);
  assert.equal(facts.calls.promote,1);
  console.log('PASS: trusted delivery atomic B/H merge, immutable build, failed smoke, appendix rollback, two paths, WebAuthn promotion, lost receipts',facts.main,success.appendix);
};
