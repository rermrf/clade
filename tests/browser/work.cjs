// Disposable M5.5.3 workspace. Only the M3 virtual authenticators sign.
const { chromium } = require('playwright-core');
const { spawn, spawnSync } = require('node:child_process');
const { createInterface } = require('node:readline');
const { once } = require('node:events');
const { randomUUID } = require('node:crypto');
const assert = require('node:assert/strict');
const {enroll,post,run,fixture,write,authorize,layout,click,wait,settled}=require('./review.cjs');
const proofKeys={};
const cli=process.env.CLADE_EXEC, order='work-1';
const schema='clade.project.v1', workspace='library';
const report={action:'report',findings:[]}, approve={action:'approve'};
const answers=createInterface({input:process.stdin});
async function checkpoint(key) {
  const event=once(answers,'line',{signal:AbortSignal.timeout(key==='agent-backup'||key.startsWith('service-local ')?45000:15000)});
  console.log('CHECK '+key);
  assert.equal((await event)[0],'ok');
}
function project(verb,op,payload,base_rev,expected,id=randomUUID()) {
  const protocol=process.env.CLADE_FIXTURE_FORMAT && /^(work\.(get|propose|renew|withdraw|control)|publish\.request|merge\.request|candidate\.(object|verify)|publication\.get)$/.test(op)?'clade.project.v2':schema;
  const msg={schema:protocol,workspace,op,payload};
  if (verb==='apply') Object.assign(msg,{request_id:id,base_rev});
  const r=spawnSync(cli,[verb,'-'],{env:{...process.env,...proofKeys},input:JSON.stringify(msg),encoding:'utf8',windowsHide:true,timeout:15000});
  assert.equal(r.status,expected?2:0,op+' '+r.stderr);
  const wire=JSON.parse(expected?r.stderr:r.stdout);
  assert.equal(wire.schema,protocol); assert.equal(wire.error?.code,expected,op+': '+r.stderr);
  return wire.result;
}
const get=(action='develop',serial)=>project('query','work.get',{order,action,serial});
const apply=(op,payload,base=0,error,id)=>project('apply',op,payload,base,error,id);
const trial=(action,id=action,error,base=0)=>apply('work.trial',{order,action,id},base,error);
const consume=(card,effect,error,id)=>apply('work.trial.consume',{
  order,action:card.bundle.action,digest:card.digest,effect
},card.bundle.serial,error,id);
const detail=(page,action,key=order)=>post(page,{op:'work_detail',order:key,action});
function request(c,decision=approve) {
  const {order,action,serial,expires_at}=c.bundle;
  return {op:'work_decide',request:{order,action,serial,expires_at,seq:c.seq,round:c.round,digest:c.digest,decision}};
}
async function challenge(page,action,decision,key) {
  const c=await detail(page,action,key);assert.ok(c.bundle,c.error);
  const start=await post(page,request(c,decision));assert.ok(start.options,start.error);
  return page.evaluate(async({options,ceremony})=>{
    const publicKey=PublicKeyCredential.parseRequestOptionsFromJSON(options.publicKey);
    const key=await navigator.credentials.get({publicKey});
    return {op:'finish',ceremony,credential:key.toJSON()};
  },start);
}
async function vote(page,action,decision,key) {
  const finish=await challenge(page,action,decision,key);
  const result=await post(page,finish);
  assert.equal(result.action,action,result.error);assert.equal(result.outbound,false);
  assert.equal((await post(page,finish)).error,'unauthorized');
  return result;
}
const labels={develop:'批准本地开发',submit_pr:'推送此候选并创建 PR（不合并）',merge:'合并 PR',promote:'提升至隔离发布目标',rollback:'回退至直接前驱'};
const actionButton=(p,action)=>p.getByRole('button',{name:labels[action]+(action==='merge'?' #42':''),exact:true});
async function open(p,action) {
  await p.reload();await settled(p);await click(p,'工作单审批');await settled(p);
  const label=action==='merge'&&get(action).bundle.post_merge?'复核已合并提交（不再合并）':action==='submit_pr'&&get(action).bundle.confirmed_ref?'仅创建 PR（不推送、不合并）':labels[action];
  await p.locator('.row').filter({hasText:order}).filter({hasText:label}).click();await settled(p);
  assert.equal(await p.locator('#notice').textContent(),'');
}
async function screen(p,action) {
  await open(p,action);
  const card=get(action), b=card.bundle;
  for (const width of [1280,360]) {
    await p.setViewportSize({width,height:800});
    const cells=await p.locator('dl.summary div').evaluateAll(rows=>Object.fromEntries(rows.map(row=>[row.firstChild.textContent,row.lastChild.textContent])));
    assert.equal(cells['审批包 SHA-256'],card.digest);assert.equal(cells['范围 SHA-256'],b.scope_digest);
    assert.equal(cells['动作'],labels[action]+(action==='merge'?' #42':''));
    assert.equal(cells['写入路径'],b.paths.join('\n'));assert.equal(cells['基线'],b.base.value);
    assert.equal(cells['截止'],new Date(b.expires_at).toISOString());
    const expectations={develop:['新增目录测试，注意访问范围','本地两项检查'],submit_pr:['候选代码将出域','分支与 PR 各一次'],
      merge:['主干将变更','一次条件合并'],promote:['隔离目标将切换','一次安装'],rollback:['撤销检索功能','一次回退']};
    assert.deepEqual([cells['风险'],cells['成本']],expectations[action]);
    assert.equal(cells['风险'],b.risk);assert.equal(cells['成本'],b.cost);
    if (b.target) assert.equal(await p.locator('h2',{hasText:'本次差异'}).locator('+ pre').textContent(),b.difference);
    assert.deepEqual(JSON.parse(await p.locator('#content pre').last().textContent()),b);
    if (b.target?.candidate) {
      assert.equal(cells['差异摘要'],b.target.candidate.diff);
      assert.equal(cells['目标'],b.target.branch||b.target.preview);
      assert.equal(cells['候选提交'],b.target.candidate.head.value);
    } else if (b.target) {
      assert.equal(cells['当前制品'],b.target.deployment.previous.artifact);
      assert.equal(cells['目标制品'],b.target.deployment.artifact);assert.equal(cells['发布目标'],b.target.deployment.environment);
    } else {
      assert.match(await p.locator('#content').innerText(),/封存后.*无外发权/);
      assert.equal(cells['候选提交'],undefined);
    }
    assert.equal(await actionButton(p,action).count(),1);
    await layout(p,'work-'+action+'-'+width);
  }
  console.log('PASS screen 1280/360: '+action+' '+card.digest.slice(0,12));
}
async function clickSign(p,action) {
  const before=get(action);
  const sent=p.waitForRequest(r=>r.url().endsWith('/api') && r.postDataJSON()?.op==='work_decide');
  const button=before.bundle.post_merge?p.getByRole('button',{name:'复核已合并提交（不再合并）',exact:true}):before.bundle.confirmed_ref?p.getByRole('button',{name:'仅创建 PR（不推送、不合并）',exact:true}):actionButton(p,action);await button.focus();
  assert.ok(await button.evaluate(el=>document.activeElement===el));
  await button.press('Enter');
  assert.deepEqual((await sent).postDataJSON(),request(before));
  await settled(p);assert.equal(await p.locator('#notice').textContent(),'');
  assert.equal(get(action).approved,true);assert.equal(await button.count(),0);
}
async function readOnly(p) {
  for (const width of [1280,360]) {
    await p.setViewportSize({width,height:800});
    for (const [field,corrupt] of [
      ['design',c=>c.design.draft.body+=' changed'],['plan',c=>c.plan.body+=' changed'],
      ['source',c=>c.sources[0].content.body+=' changed'],['version',c=>c.bundle.schema='unknown'],
      ['missing',c=>delete c.acceptance],['digest',c=>c.digest='0'.repeat(64)],
    ]) {
      await p.route('**/api',async route=>{
        const response=await route.fetch();const json=await response.json();
        if (route.request().postDataJSON().op==='work_detail') corrupt(json);
        await route.fulfill({response,json});
      });
      try {
        await click(p,'刷新');await settled(p);
        assert.equal(await p.locator('#content button').count(),0,field+' must be read-only');
        assert.match(await p.locator('#content').innerText(),/仅可查看/);
      } finally {await p.unroute('**/api');}
    }
  }
  await click(p,'刷新');await settled(p);
  await p.route('**/api',r=>r.abort('failed'),{times:1});
  await click(p,labels.develop);await settled(p);
  await wait(p,'请求未完成，请刷新核对结果。');
  assert.equal(await p.locator('#content button').count(),0);
  assert.equal(get().status,'eligible');
  let release;
  const blocked=new Promise(resolve=>{release=resolve;});
  await p.route('**/api',async r=>{await blocked;await r.continue();},{times:1});
  try {
    await click(p,'刷新');await wait(p,'正在加载…');
    assert.ok(await p.locator('#board').evaluate(el=>el.inert));
  } finally {release();}
  await settled(p);await click(p,'全部评审');await settled(p);
  assert.equal(await p.locator('h1#heading').innerText(),'工作单审批');
  console.log('PASS: missing, corrupt and unknown inputs read-only; network, loading, back');
}
async function main() {
  const reader=process.env.CLADE_PG_DATABASE==='work_context';
  const publishing=['work_missing','work_frozen','work_native','work_wide','work_publish','work_ship','work_permits','work_renew','work_reconcile','work_elapsed'].includes(process.env.CLADE_PG_DATABASE);
  const processed=['work_sources','work_processors','work_compile','work_failure'].includes(process.env.CLADE_PG_DATABASE);
  const editor=processed || publishing || process.env.CLADE_PG_DATABASE==='work_editor';
  if (!reader && !editor) assert.equal(process.env.CLADE_PG_DATABASE,'work_browser');
  if(process.env.CLADE_PG_DATABASE==='work_ship'){
    for(const role of ['HOOK','PROMOTE_PROOF','ROLLBACK_PROOF'])process.env['CLADE_PUBLICATION_'+role]=require('node:crypto').randomBytes(32).toString('hex');
  }
  if(publishing||process.env.CLADE_G5_CONTRACT==='yes')process.env.CLADE_PUBLICATION_READ=require('node:crypto').randomBytes(32).toString('hex');
  for(const k of ['CLADE_PUBLICATION_VERIFY_PROOF','CLADE_PUBLICATION_REVIEW_PROOF']){
    if(process.env.CLADE_G5_CONTRACT==='yes'){proofKeys[k]=process.env[k];delete process.env[k];}
  }
  const server=spawn(cli,['serve'],{env:{...process.env,...proofKeys},stdio:['ignore','ignore','pipe'],windowsHide:true,timeout:(process.env.CLADE_AGENT_LAB||process.env.CLADE_SHIPMENT_PAIR||process.env.CLADE_PG_DATABASE==='work_permits')?420000:editor?240000:180000});
  let browser;
  try {
    const [ready]=await once(createInterface({input:server.stderr}),'line',{signal:AbortSignal.timeout(15000)});
    assert.match(ready,/^Clade http:\/\/localhost:\d+$/);
    const url=ready.slice(6);
    const env=Object.fromEntries(Object.entries(process.env).filter(([k])=>!k.startsWith('CLADE_')));
    browser=await chromium.launch({channel:'chrome',headless:true,env});
    console.log('Chromium',browser.version());
    const pages={};
    for (const {account,duty} of fixture('m5-5/authority').members) pages[account]=await enroll(browser,url,account,duty);
    const {chair,chair2,merger,author,alias,officer,other,safety,simplicity,source,spare,limited}=pages;
    const legacy=await enroll(browser,url,'legacy','approver');
    const first=get(), b=first.bundle;
    const proposal={order,plan:b.binding.plan,profile:b.profile,spec:b.acceptance,base:b.base,paths:b.paths,risk:b.risk,cost:b.cost};
    const propose=(base,error)=>apply('work.propose',proposal,base,error);
    const withdraw=(card,reason)=>apply('work.withdraw',{order,action:card.bundle.action,digest:card.digest,reason},card.bundle.serial);
    const three=async(action,third=source)=>{
      const people=[safety,simplicity,third];
      const finishes=await Promise.all(people.map(p=>challenge(p,action,report)));
      const results=await Promise.all(people.map((p,i)=>post(p,finishes[i])));
      assert.deepEqual(results.map(r=>r.seq).sort(),[1,2,3]);
    };
    if(editor){
      const sign=async()=>{await three('develop');await vote(chair,'develop');};
      if(processed){
        await require('./processors.cjs')({url,get,apply,sign,project,open,chair,checkpoint});
        if(process.env.CLADE_G5_CONTRACT==='yes'){
          assert.equal(process.env.CLADE_AGENT_LAB,'handoff');
          await require('./service-local.cjs')({first,chair,open,get,clickSign,checkpoint});
        }
        return;
      }
      if(publishing){
        await require('./publication.cjs')({url,get,apply,sign,propose,open,project,checkpoint,chair,merger,officer,three,clickSign,vote,challenge});
        return;
      }
      await require('./candidate.cjs')({url,chair,get,apply,sign,propose,open,project});
      return;
    }
    if(reader) {
      const sign=async()=>{await three('develop');await vote(chair,'develop');};
      const another=async()=>{
        const key='work-2';
        const plan=apply('plan',{id:'P2',body:'补充验证',design:b.binding.design,acceptance:{spec:b.acceptance,tasks:['search']}}).document;
        apply('work.propose',{...proposal,plan,order:key});
        for (const actor of [safety,simplicity,source,chair]) await vote(actor,'develop',actor===chair?approve:report,key);
      };
      await require('./context.cjs')({url,chair,get,apply,sign,propose,open,checkpoint,another});
      return;
    }
    const context=()=>run(['query','-'],{op:'context',repository:b.repository,path:b.paths[0]}).rules;
    assert.deepEqual(context(),[]);
    // Pending work for a second design cannot override any rule. Approval
    // of the first must retire it, even before the second is ever signed.
    const alt=fixture('m5-5/design').payload;alt.id='Other';
    const altDoc=apply('design',alt).document;
    const altSpec=project('query','acceptance.get',{reference:b.acceptance}).record.body;
    altSpec.design=project('query','show',{document:altDoc}).revision_ref;
    for (const item of altSpec.criteria) item.source=altDoc;
    const altRef=apply('acceptance.put',{repo_id:b.repo_id,id:'other',body:altSpec}).reference;
    const altPlan=apply('plan',{id:'OtherPlan',body:'独立方案',design:altDoc,acceptance:{spec:altRef,tasks:['search']}}).document;
    const altProposal={...proposal,order:'other',spec:altRef,plan:altPlan};
    apply('work.propose',altProposal);
    assert.equal(get().current,true);
    assert.equal(first.status,'proposed');
    for (const field of ['head','pr','target','candidate']) assert.ok(!(field in b));
    for (const op of ['work.approve','work_decide','publish.request','merge.request','release.request','rollback.request']) apply(op,{},0,'invalid_input');
    const deniedSchedule=()=>write({request_id:randomUUID(),command:{op:'schedule',run:order,capability:fixture('m4/formatter'),budget_seconds:60,attempts:1}},'not_found');
    deniedSchedule();
    trial('submit_pr','submit_pr','not_ready');
    assert.equal((await post(chair,request(first))).error,'action_not_allowed');
    assert.equal((await post(legacy,request(first))).error,'permission_denied');
    assert.deepEqual(await post(legacy,{op:'work_list'}),{cards:[],last:'',more:false});
    await click(legacy,'工作单审批');await wait(legacy,'暂无工作单');
    assert.equal((await detail(author,'develop')).error,'unauthorized');
    await vote(safety,'develop',report);
    assert.equal((await post(alias,request(get(),report))).error,'not_independent');
    await vote(simplicity,'develop',report);
    assert.equal((await detail(source,'develop')).events,undefined);
    await vote(source,'develop',report);
    const eligible=get();assert.equal(eligible.status,'eligible');
    for (const who of [legacy,author,officer]) assert.equal((await post(who,request(eligible))).error,'permission_denied');
    for (const change of [{digest:'0'.repeat(64)},{seq:0},{round:2},{serial:2},{expires_at:b.expires_at+1}]) {
      const bad=request(eligible);Object.assign(bad.request,change);
      assert.equal((await post(chair,bad)).error,'stale_card');
    }
    assert.equal((await post(chair,{...request(eligible),op:'decide'})).error,'invalid_input');
    await screen(chair,'develop');await readOnly(chair);
    const [a,z]=await Promise.all([challenge(chair,'develop'),challenge(chair2,'develop')]);
    assert.equal((await post(chair2,a)).error,'unauthorized');
    const race=await Promise.all([post(chair,a),post(chair2,z)]);
    assert.equal(race.filter(r=>r.node==='accepted').length,1);
    assert.equal(race.filter(r=>r.error==='stale_card').length,1);
    assert.equal((await post(chair,a)).error,'unauthorized');
    assert.equal((await post(chair2,z)).error,'unauthorized');
    assert.equal(get().status,'queued');assert.equal(get().seq,4);assert.equal(context()[0].suspended,false);deniedSchedule();
    assert.equal(project('query','work.get',{order:'other'}).reason,'path_overlap');
    apply('work.propose',altProposal,1,'path_binding_mismatch');
    await checkpoint('activated');
    console.log('PASS develop: three independent principals, one concurrent activation, no job or PR');
    trial('merge','missing','not_ready');trial('merge','submit_pr','target_mismatch');
    trial('submit_pr');
    const submit=get('submit_pr');
    const wrong=request(submit);wrong.request.action='develop';assert.equal((await post(chair,wrong)).error,'stale_card');
    assert.equal((await post(limited,request(submit))).error,'permission_denied');
    consume(submit,'publish_ref','not_approved');
    await screen(chair,'submit_pr');await clickSign(chair,'submit_pr');
    assert.deepEqual(get('submit_pr').consumed,[]);
    consume(submit,'create_pr','action_not_allowed');consume(submit,'merge','action_not_allowed');
    const published=consume(submit,'publish_ref',undefined,'publish-1');assert.equal(published.outbound,false);
    assert.deepEqual(consume(submit,'publish_ref',undefined,'publish-1'),published);
    consume(submit,'publish_ref','approval_used');
    assert.deepEqual(get('submit_pr').consumed,['publish_ref']);
    trial('submit_pr','submit_pr','approval_used',1);
    await checkpoint('submitted');trial('merge','merge','not_ready');
    consume(submit,'create_pr');consume(submit,'create_pr','approval_used');
    trial('merge');const merge=get('merge');
    assert.equal(merge.bundle.parent_digest,submit.digest);
    assert.equal((await post(chair,request(merge))).error,'action_not_allowed');
    await three('merge');await screen(merger,'merge');await clickSign(merger,'merge');
    consume(merge,'merge');consume(merge,'merge','approval_used');
    trial('merge','merge','approval_used',1);
    await checkpoint('merged');
    trial('promote','expired','approval_expired');trial('rollback','wrong','target_mismatch');
    trial('rollback','empty-back','target_mismatch');
    trial('promote');trial('rollback');
    assert.equal(get('promote').bundle.parent_digest,merge.digest);
    assert.equal((await post(chair,request(get('promote')))).error,'permission_denied');
    assert.equal((await post(other,request(get('promote')))).error,'not_independent');
    const promote=await challenge(officer,'promote'), rollback=await challenge(officer,'rollback');
    const crossed=await post(officer,{...rollback,credential:promote.credential});
    assert.equal(crossed.error,'unauthorized');assert.equal(get('rollback').seq,0);
    await screen(officer,'promote');await clickSign(officer,'promote');
    assert.equal((await post(officer,promote)).error,'unauthorized');
    assert.equal((await post(officer,rollback)).error,'unauthorized');
    consume(get('promote'),'promote');consume(get('promote'),'promote','approval_used');
    await screen(officer,'rollback');await clickSign(officer,'rollback');
    consume(get('rollback'),'rollback');consume(get('rollback'),'rollback','approval_used');
    for (const action of ['submit_pr','merge','promote','rollback']) {
      const card=get(action);assert.equal(card.status,'trial_only');assert.equal(card.outbound,false);
      assert.equal(card.bundle.development_digest,first.digest);assert.equal(card.bundle.serial,1);
      assert.equal(card.bundle.action,action);assert.notEqual(card.digest,first.digest);
      assert.ok(card.bundle.expires_at-card.bundle.not_before<=(action==='merge'?86400000:900000));
    }
    assert.equal(get().status,'queued');await checkpoint('signed');
    console.log('PASS: five actions signed separately; crossed challenges, wrong account, role and digest denied');
    // Both approved before either is consumed. A single deployment intent
    // cannot mean both directions, even across distinct approval digests.
    trial('promote','shared',undefined,1);trial('rollback','shared-back',undefined,1);
    await vote(officer,'promote');await vote(officer,'rollback');
    const up=get('promote'), down=get('rollback');
    assert.notEqual(up.digest,down.digest);assert.equal(up.bundle.target_key,down.bundle.target_key);
    consume(up,'promote');consume(down,'rollback','approval_used');
    assert.deepEqual(get('rollback').consumed,[]);
    console.log('PASS: single consumption across promote and rollback for shared intent');
    const empty=trial('promote','empty',undefined,2);
    assert.equal(get('promote').bundle.target.deployment.previous.state,'empty');
    await open(officer,'promote');await wait(officer,'首次部署');
    const revoked=await challenge(officer,'promote');run(['revoke','merger']);
    assert.equal(get('merge').approved,false);assert.equal(get('promote').current,false);
    assert.equal((await post(officer,revoked)).error,'stale_card');
    assert.equal(get('promote').digest,empty.digest);assert.equal(get().status,'queued');
    await click(officer,'刷新');await settled(officer);
    assert.equal(await officer.locator('#content button').count(),0);await wait(officer,'已失效');
    withdraw(get(),'stop');assert.equal(get().status,'blocked');assert.equal(get('rollback').current,false);
    propose(1);const replaced=await challenge(safety,'develop',report);propose(2);
    assert.equal((await post(safety,replaced)).error,'stale_card');
    assert.equal((await post(safety,replaced)).error,'unauthorized');assert.equal(get().seq,0);
    const delayed=await challenge(source,'develop',report);withdraw(get(),'cancel');
    assert.equal((await post(source,delayed)).error,'stale_card');assert.equal((await post(source,delayed)).error,'unauthorized');
    assert.equal(get('develop',2).current,false);
    await checkpoint('short');propose(3);
    await three('develop');await vote(chair,'develop');
    const short=get();assert.equal(short.status,'queued');
    await open(chair,'develop');await wait(chair,'已排队，尚未投递');
    await new Promise(resolve=>setTimeout(resolve,Math.max(0,short.bundle.expires_at-Date.now()+200)));
    assert.equal(get().reason,'approval_expired');assert.equal(get().approved,false);
    await wait(chair,'此工作单已过期，请重新申请。');
    assert.equal(await chair.getByText('已排队，尚未投递').count(),0);
    await checkpoint('historic');trial('rollback','historic',undefined,2);
    await vote(officer,'rollback');assert.equal(get().approved,false);
    propose(4);
    const pending=await challenge(safety,'develop',report);
    await open(simplicity,'develop');await wait(simplicity,'确认无发现');
    const pendingExpiry=get().bundle.expires_at;
    await new Promise(resolve=>setTimeout(resolve,Math.max(0,pendingExpiry-Date.now()+200)));
    assert.equal(await simplicity.locator('#content button').count(),0,'open form expired');
    assert.match(await simplicity.locator('#content').innerText(),/已过期/);
    assert.equal((await post(safety,pending)).error,'unauthorized');
    assert.equal(get().seq,0);assert.equal(get().reason,'approval_expired');
    await checkpoint('normal');propose(5);
    await three('develop',spare);await vote(chair,'develop');run(['revoke','spare']);
    assert.equal(get().approved,false);assert.equal(get().reason,'role_revoked');
    propose(6);await three('develop');await open(chair,'develop');await clickSign(chair,'develop');
    await wait(chair,'已排队，尚未投递');
    const plan=fixture('m5-5/plan').payload;plan.acceptance={spec:b.acceptance,tasks:['search']};plan.body+=' 修改测试。';
    apply('plan',plan,1,'frozen');proposal.plan=apply('plan.amend',plan,1).document;
    assert.equal(get().reason,'documents');assert.equal(proposal.plan.revision,2);
    propose(7);await three('develop');await vote(chair,'develop');
    const original=get();assert.equal(original.bundle.binding.generation,1);
    // A legacy design becomes effective via the old, fully signed M3 graph.
    write(fixture('m1/idea'));
    const old=fixture('m1/design').command;old.repository=b.repository;old.draft.paths=[b.paths[1]];
    const oldWrite=command=>write({request_id:randomUUID(),command});
    oldWrite(old);
    async function signLegacy(revision,path) {
      const p=fixture('m1/plan').command;p.design.revision=revision;p.base_rev=revision-1;oldWrite(p);
      const card=fixture('m3/propose').command;card.plan.revision=revision;card.previous=revision-1;card.target.path=path;oldWrite(card);
      for (const who of [safety,simplicity,source,chair]) {
        const signed=await post(who,await authorize(who,who===chair?approve:report));
        assert.ok(signed.seq,signed.error);
      }
    }
    assert.equal(get().current,true);
    await signLegacy(1,b.paths[1]);
    assert.equal(get().reason,'path_overlap');propose(8,'path_binding_mismatch');
    oldWrite({op:'amend',id:old.id,base_rev:1,draft:{...old.draft,paths:['other.go']}});
    propose(8,'path_binding_mismatch');
    await signLegacy(2,'other.go');
    assert.equal(get().digest,original.digest);assert.equal(get().reason,'path_overlap');
    propose(8);await three('develop');await vote(chair,'develop');
    // Editing a mandatory page stops this grant without changing the design.
    oldWrite({op:'replace',id:'Guide',base_rev:1,body:'# 规范\n新版规范',confirm_rewrite:true});
    assert.equal(get().reason,'documents');propose(9,'stale_binding');
    await checkpoint('new-guide');propose(9);await three('develop');await vote(chair,'develop');
    const amend=fixture('m5-5/design').payload;amend.draft.paths=b.paths;
    const newer=apply('amend',amend,1).document;
    assert.equal(get().reason,'documents');assert.equal(context()[0].suspended,true);
    const spec=project('query','acceptance.get',{reference:b.acceptance}).record.body;
    spec.design=project('query','show',{document:newer}).revision_ref;
    for (const item of spec.criteria) item.source=newer;
    proposal.spec=apply('acceptance.put',{repo_id:b.repo_id,id:'acceptance',body:spec},1).reference;
    plan.design=newer;plan.acceptance.spec=proposal.spec;proposal.plan=apply('plan.amend',plan,2).document;
    propose(10);await three('develop');await vote(chair,'develop');
    assert.equal(get('develop',10).current,false);assert.equal(get().bundle.binding.generation,2);
    // An old serial used both paths. An overlap on the retired second
    // path must not withdraw the new single-path scope.
    const narrower=project('query','profile.get',{reference:proposal.profile}).record.body;
    narrower.write_rules=narrower.write_rules.slice(0,1);
    proposal.profile=apply('profile.put',{repo_id:b.repo_id,id:'narrow',body:narrower}).reference;
    spec.profile=proposal.profile;
    proposal.spec=apply('acceptance.put',{repo_id:b.repo_id,id:'narrow',body:spec}).reference;
    plan.acceptance.spec=proposal.spec;proposal.plan=apply('plan.amend',plan,3).document;
    proposal.paths=b.paths.slice(0,1);propose(11);await three('develop');await vote(chair,'develop');
    oldWrite({op:'amend',id:old.id,base_rev:2,draft:{...old.draft,paths:[b.paths[1]]}});
    await signLegacy(3,b.paths[1]);assert.equal(get().status,'queued');
    await checkpoint('hold');assert.equal((await detail(chair,'develop')).error,'unauthorized');
    await checkpoint('restore');assert.equal(get().current,false);assert.equal(get().reason,'workspaces');
    console.log('PASS: replacement, withdrawal, delayed ceremony, authority expiry, independent historical rollback, account/plan/access revocation');
  } finally {server.kill();await browser?.close();answers.close();process.stdin.destroy();}
}
main().catch(e=>{console.error(e.message,e.stack?.match(/(?:work|context|candidate|publication|shipment|permit|processors|agent)\.cjs:\d+:\d+/g));process.exitCode=1;});
