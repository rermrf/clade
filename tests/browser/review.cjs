// Test-only Chromium virtual CTAP2 devices. No credential material is persisted by the harness.
const { chromium } = require('playwright-core');
const { spawn, spawnSync } = require('node:child_process');
const { createInterface } = require('node:readline');
const fs = require('node:fs');
const assert = require('node:assert/strict');
const { once } = require('node:events');
const cli = process.env.CLADE_EXEC;
const fixture = path => JSON.parse(fs.readFileSync(`fixtures/${path}.json`, 'utf8'));
const source = fs.readFileSync('fixtures/m3/review.yaml', 'utf8');
function run(args, value, error) {
  const r = spawnSync(cli, args, {input:JSON.stringify(value),encoding:'utf8',timeout:20000,windowsHide:true});
  assert.equal(r.status, error ? 2 : 0, `${args[0]} ${r.stderr}`);
  const result = JSON.parse(error ? r.stderr : r.stdout);
  if (error) assert.equal(result.error, error);
  return result.result;
}
const write = (data,error) => run(['apply','-'],data,error);
const status = () => run(['query','-'], {op:'review',plan:'PLAN-9'});
const publish = (n,yaml) => write({request_id:`workflow-${n}`,command:{op:'workflow',base_rev:n,yaml}});
const click = (p,name) => p.getByRole('button',{name,exact:true}).click();
const wait = (p,text) => p.getByText(text,{exact:true}).first().waitFor({state:'visible'});
const settled = p => p.waitForFunction(()=>!document.querySelector('#progress').textContent);
const post = (p,input) => p.evaluate(async data => (await fetch('/api',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(data)})).json(),input);

async function enroll(browser,url,account,role) {
  const {invitation} = run(['invite',account,role]);
  const context=await browser.newContext({viewport:{width:1280,height:900}});
  const p=await context.newPage();
  p.setDefaultTimeout(8000);
  p.on('pageerror',err=>console.error(err.message));
  const cdp=await context.newCDPSession(p);
  await cdp.send('WebAuthn.enable');
  await cdp.send('WebAuthn.addVirtualAuthenticator',{options:{protocol:'ctap2',transport:'internal',hasResidentKey:true,hasUserVerification:true,isUserVerified:true,automaticPresenceSimulation:true}});
  await p.goto(url);
  await wait(p,'首次注册');
  await click(p,'首次注册');
  await p.getByLabel('账号').fill(account);
  await p.getByLabel('一次性邀请').fill(invitation);
  await p.getByLabel('一次性邀请').press('Enter');
  await settled(p);
  assert.equal(await p.locator('#notice').textContent(),'');
  await wait(p,role==='release'?'生产审批':'评审队列');
  assert.equal((await post(p,{op:'register',account,invitation})).error,'unauthorized');
  return p;
}

async function detail(p) {
  await click(p,'刷新');
  await settled(p);
  if (await p.locator('.row').count()) await p.locator('.row').first().click();
  await settled(p);
  assert.equal(await p.locator('#notice').textContent(),'');
}

async function authorize(p,action,plan='PLAN-9') {
  const c=await post(p,{op:'detail',plan});
  const request={plan,round:c.round,serial:c.bundle.serial,digest:c.digest,seq:c.seq,decision:action};
  const start=await post(p,{op:'decide',request});
  assert.ok(!start.error,start.error);
  return p.evaluate(async ({options,ceremony})=>{
    const publicKey=PublicKeyCredential.parseRequestOptionsFromJSON(options.publicKey);
    const key=await navigator.credentials.get({publicKey});
    return {op:'finish',ceremony,credential:key.toJSON()};
  },start);
}

async function layout(p,name) {
  const bytes=await p.screenshot({path:`target/m3-${name}.png`,fullPage:true});
  const result=await p.evaluate(async png=>{
    const image=await createImageBitmap(new Blob([Uint8Array.from(atob(png),c=>c.charCodeAt(0))],{type:'image/png'}));
    const canvas=document.createElement('canvas');
    canvas.width=image.width; canvas.height=image.height;
    const ctx=canvas.getContext('2d');
    ctx.drawImage(image,0,0);
    const pixels=ctx.getImageData(0,0,image.width,image.height).data;
    let ink=0;
    for(let i=0;i<pixels.length;i+=4) if(pixels[i]<110 && pixels[i+1]<135) ink++;
    const visible=selector=>[...document.querySelectorAll(selector)].filter(e=>e.offsetWidth);
    return {ink,width:document.documentElement.scrollWidth,viewport:innerWidth,
      clipped:visible('button,dd,pre,nav').filter(e=>e.scrollWidth>e.clientWidth+1).map(e=>e.tagName),
      icons:visible('button svg').every(e=>e.getBBox().width>0),
      targets:visible('button').every(e=>e.offsetHeight>=40)};
  },bytes.toString('base64'));
  assert.ok(result.ink>1000 && result.width<=result.viewport && result.icons && result.targets,JSON.stringify(result));
  assert.deepEqual(result.clipped,[]);
}

async function main() {
  assert.equal(run(['migrate']).storage_version,12);
  assert.equal(run(['migrate']).storage_version,12);
  run(['approve','PLAN-9'],undefined,'usage');
  const service=spawn(cli,['serve'],{stdio:['ignore','ignore','pipe'],windowsHide:true});
  let browser;
  const timeout=setTimeout(()=>{service.kill();process.exitCode=1;},180000);
  try {
    const lines=createInterface({input:service.stderr});
    const [ready]=await once(lines,'line',{signal:AbortSignal.timeout(15000)});
    assert.match(ready,/^Clade http:\/\/localhost:\d+$/);
    const url=ready.slice(6);
    const denied=await fetch(url+'/api',{method:'POST',headers:{Origin:'http://example.invalid','Content-Type':'application/json'},body:'{}'});
    assert.equal(denied.status,403);
    const env=Object.fromEntries(Object.entries(process.env).filter(([k])=>!k.startsWith('CLADE_')));
    browser=await chromium.launch({channel:'chrome',headless:true,env});
    console.log('Chromium',browser.version());
    const chair=await enroll(browser,url,'chair','approver');
    await wait(chair,'暂无评审卡');
    await click(chair,'退出登录');
    await wait(chair,'使用通行密钥登录');
    await chair.getByLabel('账号').fill('chair');
    await click(chair,'使用通行密钥登录');
    await wait(chair,'身份、权限或凭据无效，请重新验证。');
    await chair.getByLabel('账号').fill('chair');
    await click(chair,'使用通行密钥登录');
    await wait(chair,'暂无评审卡');
    const reviewers=[];
    for (const name of ['safety','simplicity','source']) reviewers.push(await enroll(browser,url,name,name));
    console.log('PASS: enrolment, login, logout, empty queue, origin');
    const design=fixture('m1/design');
    design.command.draft.body+='\r\n甲\r\n乙\n甲\n乙\n'+'例'.repeat(101);
    write(fixture('m1/idea'));write(design);write(fixture('m1/plan'));
    write({request_id:'invalid',command:{op:'workflow',base_rev:0,yaml:source.replace('reject: denied','reject: accepted')}},'invalid_transition');
    publish(0,source);
    const proposal=fixture('m3/propose');
    const initial=write(proposal);
    assert.deepEqual(write(proposal),initial);
    publish(1,source.replaceAll('decide','confirm'));
    assert.equal(status().bundle.flow,1);
    write(fixture('m1/start'),'not_approved');
    await Promise.all(reviewers.map(detail));
    assert.ok((await reviewers[0].locator('#content').innerText()).includes('current_page · src/tasks/**'));
    for (const p of reviewers) {
      if (p===reviewers[0]) {
        await click(p,'添加发现');
        await p.getByLabel('原文引证').fill('不存在的原文');
        await p.getByLabel('问题与触发条件').fill('范围不明确');
        await p.getByLabel('影响与复查方式').fill('检查第二页');
        await p.getByLabel('阻断').check();
        await click(p,'提交评审');
        await wait(p,'引文必须出现在本次设计或计划原文中。');
        await p.getByLabel('原文引证').fill('例');
        await click(p,'提交评审');
        await wait(p,'匹配超过 100 处，请扩展原文引证。');
        await p.getByLabel('原文引证').fill('甲\n乙');
        const position=p.getByLabel('引文位置');
        assert.equal(await position.locator('option').count(),2);
        assert.equal(await position.inputValue(),'');
        await click(p,'提交评审');
        await wait(p,'请指定引文对应的原文位置。');
        await position.selectOption({index:0});
        await click(p,'提交评审');
        await wait(p,'请求未完成，请刷新核对结果。');
        assert.equal(status().seq,0);
        await click(p,'提交评审');
      } else {
        assert.equal(await p.getByText('范围不明确').count(),0);
        await click(p,'确认无发现');
      }
      await settled(p);
      assert.equal(await p.locator('#notice').textContent(),'');
    }
    assert.equal(status().node,'escalate');
    await detail(chair);
    await wait(chair,'待人工裁定');
    const evidence=status().events[0].decision.findings[0];
    assert.deepEqual(evidence.document,{id:'DES-35',revision:1});
    const original=Buffer.from(design.command.draft.body);
    assert.equal(evidence.quote,'甲\r\n乙');
    assert.equal(evidence.offset,original.indexOf(Buffer.from('甲\r\n乙')));
    assert.equal(original.subarray(evidence.offset,evidence.offset+Buffer.byteLength(evidence.quote)).toString(),evidence.quote);
    assert.equal(await chair.getByText('批准此版本').count(),0);
    await layout(chair,'desktop');
    await chair.setViewportSize({width:360,height:780});
    assert.ok(await chair.evaluate(()=>document.documentElement.scrollWidth<=innerWidth));
    await layout(chair,'mobile');
    await chair.getByLabel('处置理由').fill('本次明确选择当前页，另立后续需求');
    await click(chair,'裁定争议');
    await wait(chair,'批准此版本');
    assert.equal(status().node,'decide');
    const used=await authorize(chair,{action:'approve'});
    assert.equal((await post(reviewers[1],used)).error,'unauthorized');
    await click(chair,'批准此版本');
    await wait(chair,'已批准');
    assert.equal((await post(chair,used)).error,'unauthorized');
    assert.equal(status().approved,true);
    console.log('PASS: three roles, independent reports, manual escalation, WebAuthn approval');
    for (const [key,value] of [['head','another'],['environment','other'],['serial',2]]) {
      const bad=fixture('m3/start');bad.command.approval[key]=value;bad.request_id='wrong-'+key;
      write(bad,'target_mismatch');
    }
    assert.equal(write(fixture('m3/start')).status,'ready');
    const duplicate=fixture('m3/start');duplicate.request_id='duplicate';duplicate.command.run='another';
    write(duplicate,'approval_used');
    const next=fixture('m3/propose');next.request_id='retarget';next.command.previous=1;next.command.target.head='h2';
    assert.equal(write(next).flow,2);
    assert.equal(status().approved,false);
    const inspect=run(['query','-'],{op:'inspect',run:'reviewed'});
    assert.equal(inspect.report.state.status,'stopped');
    assert.equal(inspect.approval.reviewer,'chair');
    assert.equal(inspect.approval.bundle.flow,1);
    assert.equal(inspect.approval.bundle.target.head,'h1');
    assert.equal(inspect.approval.serial,1);
    assert.equal(inspect.binding.error,'not_approved');
    const identical=await authorize(reviewers[1],{action:'report',findings:[]});
    const race=await Promise.all([post(reviewers[1],identical),post(reviewers[1],identical)]);
    assert.equal(race.filter(r=>r.seq===1).length,1);
    assert.equal(race.filter(r=>r.error==='unauthorized').length,1);
    assert.equal(status().seq,1);
    const chair2=await enroll(browser,url,'chair2','approver');
    async function decide(page,action,plan) {
      const finish=await authorize(page,action,plan);
      const accepted=await post(page,finish);
      assert.ok(accepted.node,accepted.error);
      return accepted;
    }
    async function complete(plan,people=reviewers) {
      await Promise.all(people.map(p=>decide(p,{action:'report',findings:[]},plan)));
      assert.equal((await decide(chair2,{action:'approve'},plan)).node,'accepted');
    }
    await complete('PLAN-9',[reviewers[0],reviewers[2]]);
    const second=fixture('m3/start');second.request_id='reviewed2';second.command.run='reviewed2';
    second.command.approval={serial:2,head:'h2',environment:'preview'};
    assert.equal(write(second).status,'ready');
    const current=()=>run(['query','-'],{op:'inspect',run:'reviewed2'});
    assert.equal(current().approval.reviewer,'chair2');
    assert.equal(current().approval.bundle.flow,2);
    assert.equal(current().binding.current,true);
    function submit(plan,design,rev,path,designRev=rev) {
      const input=fixture('m1/plan');input.request_id=`plan-${plan}-${rev}`;
      input.command.id=plan;input.command.base_rev=rev-1;input.command.design={id:design,revision:designRev};
      write(input);
      const card=fixture('m3/propose');card.request_id=`card-${plan}-${rev}`;card.command.plan={id:plan,revision:rev};
      card.command.previous=rev-1;card.command.target.path=path;
      write(card);
    }
    const extra=fixture('m1/design');extra.command.id='DES-36';extra.request_id='extra';write(extra);
    submit('PLAN-10','DES-36',1,'src/tasks/a  b.rs');
    await complete('PLAN-10');
    assert.equal(current().report.state.status,'stopped');
    const move=fixture('m1/amend');move.command.id='DES-36';move.request_id='move';move.command.draft.paths=['src/other/**'];write(move);
    submit('PLAN-10','DES-36',2,'src/other/a  b.rs');
    await complete('PLAN-10');
    assert.equal(current().report.state.status,'stopped');
    assert.equal(current().binding.error,'not_approved');
    assert.equal(status().current,false);
    const third=fixture('m3/propose');third.request_id='retarget-env';third.command.previous=2;third.command.target.environment='test';write(third);
    const delayed=await authorize(reviewers[0],{action:'report',findings:[]});
    write(fixture('m1/amend'));
    assert.equal((await post(reviewers[0],delayed)).error,'stale_card');
    assert.equal((await post(reviewers[0],delayed)).error,'unauthorized');
    assert.equal(status().current,false);
    console.log('PASS: independent parallel reports, re-approval, overlap and permanent withdrawal');
    for (let i=3;i<=101;i++) submit(`ZZ-${String(i).padStart(3,'0')}`,'DES-36',1,'src/other/a  b.rs',2);
    await chair.reload();await wait(chair,'下一页');
    for (let page=0;page<2;page++) {await click(chair,'下一页');await settled(chair);}
    await chair.locator('.row',{hasText:'ZZ-101'}).click();
    await wait(chair,'升级缺席评审');
    assert.equal(await chair.locator('dd.path').innerText(),'src/other/a  b.rs');
    await click(chair,'升级缺席评审');await wait(chair,'待人工裁定');
    assert.equal(await chair.getByText('裁定争议').count(),0);
    await chair.getByLabel('处置理由').fill('未完成交叉评审');
    await click(chair,'拒绝');await wait(chair,'已拒绝');
    run(['revoke','chair']);
    assert.equal((await post(chair,{op:'list'})).error,'unauthorized');
    console.log('PASS: frozen definition, head/environment mismatch, amendment, revocation, pagination and timeout');
  } finally {
    clearTimeout(timeout);
    service.kill();
    await browser?.close();
  }
}
if(require.main===module) main().catch(e=>{console.error(e);process.exitCode=1;});
module.exports={layout,settled,click,wait,enroll,authorize,post,run,fixture,write,publish,source};
