// All inputs are generated in the isolated M5 fixture. Every CLI invocation
// uses a fresh process, including the query-only recovery after timeout.
const {chromium}=require('playwright-core');
const {spawn}=require('node:child_process');
const {createInterface}=require('node:readline');
const {once}=require('node:events');
const {randomUUID,createHmac}=require('node:crypto');
const assert=require('node:assert/strict');
const {layout,settled,click,wait,enroll,authorize,post,run,fixture,write,publish,source}=require('./review.cjs');
const cli=process.env.CLADE_EXEC;
const apply=(command,error)=>write({request_id:randomUUID(),command},error);
const query=(op,runId)=>run(['query','-'],{op,run:runId});
const status=key=>query('delivery',key);
const deliver=(input,error)=>run(['deliver','-'],input,error);
const check=(intent,error)=>deliver({op:'check',intent},error);
const release=(key,action='promote',ttl_seconds=900,error)=>apply({op:'request_release',run:key,action,ttl_seconds},error);
const deploy=p=>({op:'deploy',intent:p.intent,artifact:p.operation.artifact,environment:'production'});
const capability=fixture('m4/formatter');
const delay=n=>new Promise(resolve=>setTimeout(resolve,n));
const headers={'Content-Type':'application/json'};
async function labRequest(url,data,extra={}) {
  const res=await fetch(url,{method:'POST',headers:{...headers,...extra},body:JSON.stringify(data),signal:AbortSignal.timeout(6000)});
  return res.json();
}
const control=(fault='',params={})=>labRequest(`http://127.0.0.1:${Number(process.env.CLADE_LAB_PORT)}/control`,{fault,...params},
  {Authorization:'Bearer '+process.env.CLADE_LAB_CONTROL});
function parallel(input) {
  const child=spawn(cli,['deliver','-'],{windowsHide:true,timeout:15000});
  let result='';for(const stream of [child.stdout,child.stderr])stream.on('data',chunk=>result+=chunk);
  child.stdin.end(JSON.stringify(input));
  return once(child,'close').then(([code])=>{assert.ok(code===0||code===2);return JSON.parse(result);});
}
async function main(){
  const service=spawn(cli,['serve'],{stdio:['ignore','ignore','pipe'],windowsHide:true});
  let browser;
  const timeout=setTimeout(()=>{service.kill();process.exitCode=1;},180000);
  try {
    const [ready]=await once(createInterface({input:service.stderr}),'line',{signal:AbortSignal.timeout(15000)});
    assert.match(ready,/^Clade http:\/\/localhost:\d+$/);
    const url=ready.slice(6);
    const env=Object.fromEntries(Object.entries(process.env).filter(([key])=>!key.startsWith('CLADE_')));
    browser=await chromium.launch({channel:'chrome',headless:true,env});
    console.log('Chromium',browser.version());
    const people=[];
    for(const role of ['safety','simplicity','source','approver','release'])people.push(await enroll(browser,url,role,role));
    const officer=people[4];await wait(officer,'暂无待审批的发布');
    publish(0,source);write(fixture('m1/idea'));write(fixture('m1/design'));
    const original=()=>run(['query','-'],{op:'export',document:{id:'DES-35',revision:1}}).body;
    const frozen=original();
    const {token}=run(['device-add','worker','-'],capability);
    const device=command=>labRequest(url+'/device',{id:randomUUID(),command},{Authorization:'Bearer '+token}).then(v=>{assert.ok(v.result,v.error);return v.result;});
    async function candidate(key,n,changed=false,all=false){
      const {head,base,file}=await control('',{create:n,all});
      const plan=fixture('m1/plan').command;plan.id=key;if(all){plan.design.revision=2;plan.body='A1 全部命中记录，A2 不含私人字段。';}apply(plan);
      const card=fixture('m3/propose').command;card.plan.id=key;
      Object.assign(card.target,{pr:n,head,base,path:'src/tasks/sample.json'});
      const {digest}=apply(card);await control('',{pr:n,card:digest,scope:all?'all_filtered':'current_page'});
      async function sign(p,action){const result=await post(p,await authorize(p,action,key));assert.ok(result.node,result.error);}
      await Promise.all(people.slice(0,3).map(p=>sign(p,{action:'report',findings:[]})));
      await sign(people[3],{action:'approve'});
      const start=fixture('m3/start').command;
      Object.assign(start,{pr:n,base,run:key,path:card.target.path,plan:card.plan});start.approval.head=head;
      apply(start);apply({op:'schedule',run:key,capability,budget_seconds:90,attempts:1});
      const {fence}=await device({op:'poll',capability});assert.equal(fence.run,key);
      const update=change=>device({op:'update',fence,change});
      await update({kind:'prepared',tree:fence.instance,head});
      await update({kind:'submit',head,digest:file,changed,report:'CI passed (device claim only)'});
      assert.equal(query('inspect',key).can_dispatch,false);
      const body={number:n,installation:{id:19},repository:{id:17,full_name:'lab/tasks'},pull_request:{number:n,base:{ref:'main'},head:{sha:head}}};
      const delivery=randomUUID();
      const hook=(data,secret=process.env.CLADE_LAB_HOOK)=>labRequest(url+'/github',data,{'X-GitHub-Event':'pull_request','X-GitHub-Delivery':delivery,
        'X-Hub-Signature-256':'sha256='+createHmac('sha256',secret).update(JSON.stringify(data)).digest('hex')});
      assert.equal((await hook(body,'bad')).error,'unauthorized');
      assert.equal((await hook({...body,installation:{id:23}})).error,'target_mismatch');
      const result=await hook(body);assert.equal(result.delivery,delivery,JSON.stringify(result));
      assert.deepEqual(await hook(body),result);
      assert.equal((await hook({...body,extra:true})).error,'delivery_conflict');
      return {op:'merge',run:key,delivery};
    }
    const dirty=await candidate('dirty',10,true);
    deliver(dirty,'uncommitted_candidate');
    const merge=await candidate('smoke',11);
    for(const [fault,code] of Object.entries({head:'head_mismatch',base:'base_mismatch',review:'missing_review',blocking:'missing_review',app:'missing_evidence',
      'no-ci':'missing_evidence',ambiguous:'missing_evidence','stale-ci':'missing_evidence',strict:'unprotected_branch'})) {
      await control(fault);deliver(merge,code);
    }
    assert.equal((await control('timeout')).merges,0);
    console.log('PASS: webhook integrity, duplicate/conflict, candidate, exact head/base, independent review and protected CI');
    const started=Date.now();
    const race=await Promise.all([parallel(merge),parallel(merge)]);
    const lost=race.find(r=>r.error==='outcome_unknown');
    assert.equal(lost?.cause,'provider_timeout',JSON.stringify(race));
    assert.ok(Date.now()-started>=1800);
    const pending=status('smoke').intents;
    assert.equal(run(['query','-'],{op:'pending'}).items[0].intent,lost.intent);
    assert.equal(pending.length,1);assert.equal(pending[0].pending,true);
    assert.equal(query('inspect','smoke').report.state.status,'reconciling');
    assert.equal((await control('conflict')).merges,1);
    check(lost.intent,'outcome_unknown');
    assert.equal(status('smoke').intents[0].pending,true);
    const git=await control();const receipt=check(lost.intent);
    assert.equal(receipt.commit,git.main);assert.notEqual(receipt.commit,pending[0].bundle.contract.head);
    assert.equal(query('inspect','smoke').report.state.commit,git.main);
    check(lost.intent,'not_pending');assert.equal((await control('build')).merges,1);
    console.log('PASS: concurrent CLI, actual transport timeout, conflicting receipt, restart and exactly one Git merge');
    const stage=(key,error)=>deliver({op:'stage',run:key},error);
    stage('smoke','invalid_build');await control('delete');stage('smoke','unsafe_preview');
    assert.equal((await control('smoke')).installs,0);
    stage('smoke','smoke_failed');
    assert.notEqual(status('smoke').intents[1].result.receipt.smoke_exit,0);
    release('smoke','promote',900,'acceptance_required');
    assert.equal((await control()).live.production,null);
    const failedStage=status('smoke').intents[1];
    const logs=await control('',{log:failedStage.result.receipt.log});
    assert.ok(logs.some(l=>l.step==='smoke'&&l.exit!==0&&l.message==='smoke: check failed'));
    stage('smoke','action_conflict');
    const retry={op:'stage',run:'smoke',retry_of:failedStage.bundle.id};
    const fixed=deliver(retry);
    assert.notEqual(fixed.intent,failedStage.bundle.id);
    assert.equal(fixed.receipt.installed_sha256,failedStage.result.receipt.installed_sha256);
    deliver(retry,'action_conflict');
    console.log('PASS: wrong build, destructive infrastructure preview, real smoke failure, no production request');
    async function prepare(key,n,all=false) {
      const {commit}=deliver(await candidate(key,n,false,all));
      const {receipt}=stage(key);
      const appendix=status(key).appendix;
      assert.deepEqual(appendix.actual,{scope:all?'all_filtered':'current_page',columns:['title','status'],private_notes:false});
      assert.equal(appendix.acceptance.suite,'csv-v1');
      assert.ok(!('display' in appendix));
      assert.equal(appendix.commit,commit);assert.equal(appendix.artifact,receipt.installed_sha256);
      assert.deepEqual([receipt.smoke_exit,receipt.a1_exit,receipt.a2_exit],[0,0,0]);
      assert.equal((await control()).preview,appendix.artifact);
      assert.equal(original(),frozen);
      const context=run(['query','-'],{op:'context',repository:'tasks',path:'src/tasks/sample.json'});
      assert.ok(context.as_built.some(a=>a.commit===commit && a.manifest.run===key));
      return appendix.artifact;
    }
    const first=await prepare('first',12);
    async function decide(page,p,approve=true){
      const request={intent:p.intent,digest:p.digest,approve};
      const start=await post(page,{op:'release',request});assert.ok(start.options,start.error);
      const finish=await page.evaluate(async ({options,ceremony})=>{
        const publicKey=PublicKeyCredential.parseRequestOptionsFromJSON(options.publicKey);
        const key=await navigator.credentials.get({publicKey});
        return {op:'finish',ceremony,credential:key.toJSON()};
      },start);
      assert.equal((await post(page,finish)).approved,approve);
      assert.equal((await post(page,finish)).error,'unauthorized');
    }
    release('first','promote',3);
    await click(officer,'刷新');await wait(officer,'批准提升');await delay(3100);
    await click(officer,'批准提升');await wait(officer,'发布审批已过期，请重新申请。');
    await click(officer,'刷新');await wait(officer,'暂无待审批的发布');
    const deny=release('first');await decide(officer,deny,false);deliver(deploy(deny),'approval_required');
    const temp=await enroll(browser,url,'temporary','release');
    const revoked=release('first');await decide(temp,revoked);run(['revoke','temporary']);deliver(deploy(revoked),'approval_required');
    const short=release('first','promote',3);await decide(officer,short);await delay(3100);deliver(deploy(short),'approval_expired');
    const refused=release('first');await decide(officer,refused);await control('refuse');
    deliver(deploy(refused),'outcome_unknown');await control('unavailable');check(refused.intent,'outcome_unknown');
    assert.equal(run(['query','-'],{op:'pending'}).items[0].intent,refused.intent);
    await control();check(refused.intent,'not_applied');
    assert.equal(status('first').production,null);deliver(deploy(refused),'already_dispatched');
    const p=release('first','promote',6);deliver(deploy(p),'approval_required');
    const request={intent:p.intent,digest:p.digest,approve:true};
    assert.equal((await post(people[3],{op:'release',request})).error,'unauthorized');
    assert.equal((await post(officer,{op:'release',request:{...request,digest:'different'}})).error,'target_mismatch');
    await click(officer,'刷新');await wait(officer,'批准提升');await wait(officer,first);
    await wait(officer,'旧版推断');
    await wait(officer,'当前页 · 仅标题和状态，不含私人备注');
    await wait(officer,'csv-v1 · 冒烟=0，A1=0，A2=0');
    await layout(officer,'release-desktop');await officer.setViewportSize({width:360,height:780});await layout(officer,'release-mobile');
    let unblock;
    const hold=new Promise(resolve=>{unblock=resolve;});
    await officer.route('**/api',async route=>{await hold;await route.continue();},{times:1});
    try {
      await officer.getByRole('button',{name:'批准提升'}).press('Enter');
      await wait(officer,'正在核验发布决定…');assert.ok(await officer.locator('#board').evaluate(el=>el.inert));
    } finally {unblock();}
    await wait(officer,'暂无待审批的发布');
    deliver({...deploy(p),artifact:'0'.repeat(64)},'target_mismatch');deliver({...deploy(p),environment:'preview'},'target_mismatch');
    assert.equal((await control('timeout')).live.production,null);
    const other=release('first');
    deliver(deploy(p),'outcome_unknown');
    release('first','promote',900,'environment_pending');
    const waiting=await post(officer,{op:'list'});
    assert.equal(waiting.cards.find(c=>c.bundle.id===other.intent).current,false);
    assert.equal((await post(officer,{op:'release',request:{intent:other.intent,digest:other.digest,approve:true}})).error,'environment_pending');
    assert.equal((await control('wrong-artifact')).production,first);
    check(p.intent,'target_mismatch');assert.equal(status('first').production,null);
    deliver(deploy(p),'environment_pending');await control();
    await delay(Math.max(0,p.operation.expires_ms-Date.now()+250));
    const late=check(p.intent);
    assert.ok(late.receipt.applied_ms<p.operation.expires_ms && Date.now()>=p.operation.expires_ms);
    assert.equal(status('first').production,p.intent);
    console.log('PASS: signed release, independent roles, expiry, revocation, mismatch, narrow layout, deployment reconciliation');
    const second=await prepare('second',13);
    const next=release('second');await decide(officer,next);deliver(deploy(next));
    assert.notEqual(first,second);assert.equal((await control()).production,second);
    // Superseding the original development card does not erase a historic deployment.
    const reissue=fixture('m3/propose').command;reissue.plan.id='first';reissue.previous=1;
    reissue.target.path='src/tasks/sample.json';apply(reissue);
    assert.equal(query('inspect','first').binding.error,'not_approved');
    const back=release('first','rollback');assert.notEqual(back.intent,p.intent);assert.equal(back.operation.previous,next.intent);
    deliver(deploy(back),'approval_required');
    await click(officer,'刷新');await wait(officer,'批准回退');await wait(officer,second);await wait(officer,first);await click(officer,'批准回退');await settled(officer);
    deliver(deploy(back));assert.equal(status('first').production,back.intent);
    const outcome=await control();assert.equal(outcome.production,first);assert.equal(outcome.installs,7);
    console.log('PASS: two real artifact promotions and independently approved rollback to the previous bytes');
    const stalled=await candidate('stalled',16);
    deliver(stalled);await control('smoke');
    let retryOf;
    for(let i=0;i<3;i++){
      deliver({op:'stage',run:'stalled',retry_of:retryOf},'smoke_failed');
      retryOf=status('stalled').intents.at(-1).bundle.id;
    }
    deliver({op:'stage',run:'stalled',retry_of:retryOf},'stage_budget_exhausted');
    assert.equal((await control()).installs,10);
    console.log('PASS: bounded stage retries, unresolved environment blocks approval, on-time install reconciled after expiry');
    const last=await candidate('revision',14);await control('timeout');
    const inFlight=parallel(last);
    for(let n=0;n<40;n++){if((await control('timeout')).merges===5)break; await delay(25);}
    assert.equal((await control('timeout')).merges,5);
    write(fixture('m1/amend'));
    const uncertain=await inFlight;assert.equal(uncertain.error,'outcome_unknown');
    const actual=await control();check(uncertain.intent,'stale_binding');
    const state=query('inspect','revision').report.state;
    assert.equal(state.status,'stopped');assert.equal(state.observed_commit,actual.main);
    assert.equal(status('revision').intents[0].accepted,false);
    stage('revision','not_approved');assert.equal(original(),frozen);
    assert.equal(run(['query','-'],{op:'context',repository:'tasks',path:'src/tasks/sample.json'}).as_built,undefined);
    console.log('PASS: concurrent amendment, late effect recorded without reviving the run or overwriting the design');
    const renewed=await candidate('revised',15,false,true);
    // Kill just this worker after the external commit, before it can return any ID.
    await control('timeout');
    const worker=spawn(cli,['deliver','-'],{windowsHide:true,timeout:15000});
    const closed=once(worker,'close');
    let output='';worker.stdout.on('data',v=>output+=v);
    worker.stdin.end(JSON.stringify(renewed));
    try {
      for(let n=0;n<50;n++){if((await control('timeout')).merges===6)break;await delay(20);}
      assert.equal((await control('timeout')).merges,6);
    } finally {worker.kill();}
    assert.equal((await closed)[0],null);assert.equal(output,'');
    const restarted=spawn(cli,['serve'],{windowsHide:true,stdio:['ignore','ignore','pipe'],timeout:10000});
    try {
      const lines=createInterface({input:restarted.stderr});
      const scan=lines[Symbol.asyncIterator]();
      assert.match((await scan.next()).value,/^Clade http:/);
      assert.match((await scan.next()).value,/^Pending delivery:/);
    } finally {restarted.kill();}
    const queue=run(['query','-'],{op:'pending'});
    assert.equal(queue.items.length,1);assert.equal(queue.items[0].run,'revised');
    assert.equal((await control()).merges,6);
    const repaired=check(queue.items[0].intent);assert.equal(repaired.commit,(await control()).main);
    stage('revised');assert.equal(original(),frozen);assert.equal((await control()).merges,6);
    const fresh=run(['query','-'],{op:'context',repository:'tasks',path:'src/tasks/sample.json'});
    assert.equal(fresh.as_built.length,1);assert.equal(fresh.as_built[0].actual.scope,'all_filtered');
    assert.equal(fresh.as_built[0].manifest.design.revision,2);
    const latest=release('revised');
    // Drop only the read projection for this card; never mutate signed evidence.
    await officer.route('**/api',async route=>{
      const res=await route.fetch();const json=await res.json();
      for(const card of json.cards||[]) if(card.bundle.id===latest.intent)card.display=null;
      await route.fulfill({response:res,json});
    });
    await click(officer,'刷新');await settled(officer);
    const unverified=officer.locator('article').filter({hasText:latest.intent});
    assert.ok((await unverified.innerText()).includes('无法核对'));
    assert.equal(await unverified.getByRole('button').count(),0);
    await officer.unroute('**/api');
    await click(officer,'刷新');await wait(officer,'全部命中 · 仅标题和状态，不含私人备注');
    await decide(officer,latest,false);
    assert.deepEqual(run(['query','-'],{op:'pending'}).items,[]);
    console.log('PASS: re-approved revision, multi-page scope with new checks, only new appendix visible');
  } finally {clearTimeout(timeout);service.kill();await browser?.close();}
}
main().catch(e=>{console.error(e);process.exitCode=1;});
