'use strict';
const $ = id => document.getElementById(id);
const roles = { release:'生产审批人', safety: '安全与并发', simplicity: '简化设计', source: '源码核对', approver: '审批人' };
const labels = { debate: '独立评审', manual: '待人工裁定', human: '待批准', approved: '已批准', rejected: '已拒绝', stale: '已失效' };
const errors = {
  environment_pending:'生产环境有待核对的部署，请核对后刷新。',
  approval_expired:'发布审批已过期，请重新申请。', deployment_changed:'当前部署已变化，请重新核对。',
  target_mismatch:'审批对象不一致，请刷新后核对。', already_decided:'其他审批人已处理此请求。',
  stage_changed:'预发布制品已更换，请重新核对。',
  round_deadline:'评审轮次已超时，请刷新查看。',
  too_many_matches:'匹配超过 100 处，请扩展原文引证。',
  select_position:'请指定引文对应的原文位置。',
  unauthorized: '身份、权限或凭据无效，请重新验证。', stale_card: '评审卡已变更，请刷新后核对。',
  invalid_evidence: '引文必须出现在本次设计或计划原文中。', invalid_finding: '请检查引文、问题和影响，每项最多 1024 字节。',
  too_many_challenges: '验证请求过多，请稍后重试。', unsupported: '当前浏览器不支持通行密钥 JSON 接口。',
  NotAllowedError: '验证已取消或超时。', action_not_allowed: '当前步骤不允许此操作，请检查裁定理由和权限。',
};
let user, selected, busy = false;
function el(tag, text, cls) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  if (cls) node.className = cls;
  return node;
}
function button(label, icon, handler, cls) {
  const b = el('button', label, cls);
  b.type = 'button';
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  const use = document.createElementNS(svg.namespaceURI, 'use');
  use.setAttribute('href', '/icons.svg#' + icon);
  svg.setAttribute('aria-hidden', 'true');
  svg.append(use);
  b.prepend(svg);
  b.onclick = handler;
  return b;
}
async function api(data) {
  const res = await fetch('/api', {method:'POST', headers:{'Content-Type':'application/json'}, body:JSON.stringify(data),signal:AbortSignal.timeout(32000)});
  const value = await res.json();
  if (!res.ok || value.error) throw new Error(value.error || 'unavailable');
  return value;
}
async function perform(fn, message='正在加载…') {
  if (busy) return;
  busy = true;
  $('notice').textContent = '';
  $('progress').textContent = message;
  $('board').inert = $('access').inert = $('logout').disabled = true;
  try { await fn(); }
  catch (error) {
    if (error.message === 'unauthorized') signedOut();
    $('notice').textContent = errors[error.message] || errors[error.name] || '请求未完成，请刷新核对结果。';
    $('notice').scrollIntoView();
  } finally {
    $('progress').textContent = '';
    $('board').inert = $('access').inert = $('logout').disabled = busy = false;
    if (!$('board').hidden) $('heading').focus({preventScroll:true});
  }
}
async function verify(start) {
  if (!window.PublicKeyCredential?.parseRequestOptionsFromJSON) throw new Error('unsupported');
  const {options, ceremony} = await api(start);
  const creating = start.op === 'register';
  const publicKey = creating ? PublicKeyCredential.parseCreationOptionsFromJSON(options.publicKey)
    : PublicKeyCredential.parseRequestOptionsFromJSON(options.publicKey);
  const credential = creating ? await navigator.credentials.create({publicKey}) : await navigator.credentials.get({publicKey});
  await api({op:'finish', ceremony, credential:credential.toJSON()});
}
function signedOut() {
  user = selected = null;
  $('content').replaceChildren();
  $('workspace').textContent = '评审工作区';
  $('identity').textContent = '';
  $('logout').hidden = $('board').hidden = true;
  $('access').hidden = false;
  $('access').reset();
}
$('switch').onclick = () => {
  const register = $('invite').hidden;
  $('invite').hidden = !register;
  $('access').elements.invitation.required = register;
  $('access').querySelector('h1').textContent = register ? '注册通行密钥' : '登录工作区';
  $('access').querySelector('button span').textContent = register ? '注册并登录' : '使用通行密钥登录';
  $('switch').textContent = register ? '已有账号' : '首次注册';
};
$('access').onsubmit = e => {
  e.preventDefault();
  const {account, invitation} = Object.fromEntries(new FormData(e.currentTarget));
  perform(async () => {
    await verify($('invite').hidden ? {op:'login',account} : {op:'register',account,invitation});
    $('access').reset();
    if (!$('invite').hidden) $('switch').onclick();
    await list();
  }, '正在验证通行密钥…');
};
$('logout').onclick = () => perform(async () => { await api({op:'logout'}); signedOut(); });
$('back').onclick = () => perform(list);
$('refresh').onclick = () => perform(() => selected ? openCard(selected) : list());
function status(card) {
  if (card.current && card.timed_out) return el('span','缺席待升级','danger');
  const kind = card.current ? card.step.kind : 'stale';
  const s = el('span', labels[kind], 'state');
  s.dataset.kind = kind;
  return s;
}
async function list(after) {
  user = await api({op:'list',after});
  selected = null;
  $('workspace').textContent = user.workspace;
  $('identity').textContent = `${user.account} · ${roles[user.role]}`;
  $('access').hidden = $('back').hidden = true;
  $('logout').hidden = $('board').hidden = false;
  if (user.role==='release') return releaseList(after);
  $('heading').textContent = '评审队列';
  $('content').replaceChildren();
  if (!user.cards.length) $('content').append(el('p', '暂无评审卡', 'empty'));
  for (const card of user.cards) {
    const row = button(card.plan, 'git-pull-request', () => perform(() => openCard(card.plan)), 'row');
    row.append(el('small', `${card.repository} · #${card.serial}${card.submitted ? ' · 已提交' : ''}`),status(card));
    $('content').append(row);
  }
  if (after) $('content').append(button('首页','arrow-left',()=>perform(list)));
  if (user.more) {
    const last=user.cards.at(-1).plan;
    $('content').append(button('下一页','git-branch',()=>perform(()=>list(last))));
  }
  window.scrollTo(0,0);
}
function releaseList(after) {
  $('heading').textContent='生产审批';
  const root=$('content');
  root.replaceChildren();
  if (!user.cards.length) root.append(el('p','暂无待审批的发布','empty'));
  for (const {bundle:b,digest,current} of user.cards) {
    const {operation:op,evidence:e,contract:c}=b;
    const action=b.action==='rollback'?'回退':'提升';
    const panel=el('article');
    panel.append(el('h2',action+' · '+b.run),el('p',current?'将切换生产环境的运行制品。请核对当前部署与目标摘要。':'此申请已失效。', 'danger'));
    const details=el('dl',undefined,'summary');
    const binding=e.manifest;
    for (const [name,value] of [['环境',op.environment],['仓库与 PR',c.full_name+' #'+c.number],['受影响路径',c.path],
      ['设计与计划',binding.design.id+' @'+binding.design.revision+' · '+binding.plan.id+' @'+binding.plan.revision],
      ['基线',c.base],['评审提交',c.head],['合并提交',op.commit],['制品 SHA-256',op.artifact],
      ['当前部署',op.previous||'首次部署'],['当前提交',b.comparison.current?.commit||'无'],
      ['当前制品 SHA-256',b.comparison.current?.artifact||'无'],['差异核对',b.comparison.diff],
      ['操作风险',b.comparison.risk],['设计风险',b.comparison.design_risk],['发布意图',b.id],['有效期',new Date(op.expires_ms).toLocaleString('zh-CN')],
      ['实施结果',(c.scope==='current_page'?'当前页':'全部命中')+' · 仅标题和状态'],
      ['预演',e.preview.changes.join('、')||'无变更'],['预发布验收',e.acceptance.suite+' · 冒烟、A1 和 A2 通过'],
      ['日志',e.preview.log+' · '+e.acceptance.log],['证据 SHA-256',op.evidence],['审批包 SHA-256',digest]]) {
      const cell=el('div');cell.append(el('dt',name),el('dd',value,name==='受影响路径'?'path':''));details.append(cell);
    }
    panel.append(details);
    if (current) {
      const decide=approve=>perform(async()=>{
        await verify({op:'release',request:{intent:b.id,digest,approve}});
        await list();
      },'正在核验发布决定…');
      const actions=el('div',undefined,'actions');
      actions.append(button('拒绝','x',()=>decide(false),'danger'),button('批准'+action,'shield-check',()=>decide(true),'primary'));
      panel.append(actions);
    }
    root.append(panel);
  }
  if (after) root.append(button('首页','arrow-left',()=>perform(list)));
  if (user.more) root.append(button('下一页','git-branch',()=>perform(()=>list(user.cards.at(-1).bundle.id))));
  window.scrollTo(0,0);
}
function compare(key, title, data, rev) {
  const box = el('div', undefined, 'compare');
  for (const previous of [true,false]) {
    const version = data[previous ? 'old_' + key : key];
    if (!version) continue;
    const block = el('div', undefined, previous ? 'old' : 'new');
    const text = version.draft ? `${version.draft.scope} · ${version.draft.paths.join(', ')}\n${version.draft.body}` : version.body;
    const pre = el('pre', text);
    pre.tabIndex = 0;
    block.append(el('small', `${previous ? '上一版' : '候选'} r${previous ? rev-1 : rev}`),pre);
    box.append(block);
  }
  $('content').append(el('h2', title), box);
}
function field(parent, title, type='textarea') {
  const label = el('label',title);
  const input = el(type);
  if (type==='input') input.type='checkbox';
  else input.required=true;
  label.append(input);
  parent.append(label);
  return input;
}
// A textarea presents CRLF and lone CR as LF. Keep a UTF-16 boundary map
// back to the immutable source, then convert the selected start to UTF-8.
function locations(text, value) {
  const offsets=[];
  let view='';
  for(let i=0;i<text.length;i++) {
    offsets.push(i);
    if(text[i]==='\r') {
      if(text[i+1]==='\n') i++;
      view+='\n';
    } else view+=text[i];
  }
  offsets.push(text.length);
  const matches=[];
  for(let i=0; value && (i=view.indexOf(value,i))!==-1; i++) {
    if(matches.length===100) return null;
    const start=offsets[i];
    matches.push({offset:new TextEncoder().encode(text.slice(0,start)).length,
      quote:text.slice(start,offsets[i+value.length]),sample:view.slice(Math.max(0,i-12),i+24)});
  }
  return matches;
}
function controls(card) {
  const form = el('form');
  form.onsubmit = e => e.preventDefault();
  const actions = el('div', undefined, 'actions');
  const submit = decision => {
    if (!form.reportValidity()) return;
    const request = {plan:card.bundle.binding.plan.id, serial:card.bundle.serial, round:card.round, seq:card.seq,digest:card.digest,decision};
    perform(async () => {await verify({op:'decide',request}); await openCard(request.plan);}, '正在核验本次决定…');
  };
  if (card.timed_out && user.role==='approver') {
    actions.append(button('升级缺席评审','circle-alert',()=>submit({action:'escalate'}),'primary'));
  } else if (card.step.kind==='debate' && !card.timed_out && user.role!=='approver' && !card.slots.includes(user.role)) {
    const findings = new Map();
    const send = button('确认无发现','send',()=>{
      const rows=[...findings.values()].map(read=>read());
      const problem=rows.find(r=>r.error);
      if (problem) {
        $('notice').textContent=errors[problem.error];
        $('notice').scrollIntoView();
        return;
      }
      submit({action:'report',findings:rows});
    }, 'primary');
    const add = button('添加发现','plus',()=>{
      const group = el('fieldset');
      const source = field(group,'引证文档','select');
      for (const key of ['design','plan']) {
        const doc=card.bundle.binding[key];
        source.add(new Option(`${doc.id} @${doc.revision}`,key));
      }
      const quote = field(group,'原文引证');
      const position = field(group,'引文位置','select');
      let matches=[];
      function locate() {
        const text=source.value==='plan'?card.plan.body:card.design.draft.body;
        position.replaceChildren();
        matches=locations(text,quote.value);
        for (const match of matches || []) {
          position.add(new Option(`字节 ${match.offset} · ${match.sample}`,match.offset));
        }
        if (matches?.length>1) position.selectedIndex=-1;
        position.required=true;
      }
      quote.oninput=source.onchange=locate;
      const issue = field(group,'问题与触发条件');
      const impact = field(group,'影响与复查方式');
      const blocking = field(group,'阻断','input');
      findings.set(group,()=>{
        if (!matches) return {error:'too_many_matches'};
        if (!matches.length) return {error:'invalid_evidence'};
        const selected=matches[position.selectedIndex];
        if (!selected) return {error:'select_position'};
        return {document:card.bundle.binding[source.value],offset:selected.offset,quote:selected.quote,
          issue:issue.value,impact:impact.value,blocking:blocking.checked};
      });
      group.append(button('移除','trash-2',()=>{
        group.remove(); findings.delete(group);add.disabled=false;
        if (!findings.size) send.lastChild.textContent='确认无发现';
      }));
      form.insertBefore(group,actions);
      send.lastChild.textContent='提交评审';
      add.disabled=findings.size>=8;
      quote.focus();
    });
    actions.append(add,send);
  } else if (user.role==='approver' && ['manual','human'].includes(card.step.kind)) {
    const reason = field(form,'处置理由');
    const decide = action => {reason.required=action!=='approve'; submit(action==='approve'?{action}:{action,reason:reason.value});};
    actions.append(button('拒绝','x',()=>decide('reject'),'danger'));
    if (card.step.kind==='manual') {
      if (card.round<card.rounds) actions.append(button('重新评审','rotate-ccw',()=>decide('retry')));
      if (card.slots.length===3) actions.append(button('裁定争议','check',()=>decide('resolve'),'primary'));
    } else actions.append(button('批准此版本','shield-check',()=>decide('approve'),'primary'));
  } else return;
  form.append(actions);
  $('content').append(el('h2','我的决定'),form);
}
async function openCard(plan) {
  const c=await api({op:'detail',plan});
  selected=plan;
  $('back').hidden=false;
  const {binding:b,target:t,repository,serial,flow,policy}=c.bundle;
  $('heading').textContent=`${plan} · #${serial}`;
  const root=$('content');
  const details=el('dl',undefined,'summary');
  root.replaceChildren(status(c),details);
  for (const [name,value] of [ ['仓库与 PR',`${repository} #${t.pr}`], ['环境',t.environment], ['受影响路径',t.path],
    ['基线',t.base], ['提交',t.head], ['有效期',new Date(c.expires).toLocaleString('zh-CN')],
    ['风险',t.risk], ['测试成本',t.cost], ['流程与策略',`v${flow} · P${policy} · G${b.generation}`]]) {
    const item=el('div');item.append(el('dt',name),el('dd',value,name==='受影响路径'?'path':''));details.append(item);
  }
  root.append(el('small','审批包 SHA-256 · '+c.digest));
  compare('design',`设计 ${b.design.id}`,c,b.design.revision);
  compare('plan',`计划 ${plan}`,c,b.plan.revision);
  root.append(el('h2',`独立评审 · 第 ${c.round} 轮`),el('p',['safety','simplicity','source'].map(r=>`${roles[r]}：${c.slots.includes(r)?'已提交':'等待中'}`).join('　')));
  let count=0;
  for (const {actor,role,decision:d} of c.events || []) {
    if (d.action==='report') {
      if (!d.findings.length) root.append(el('p',`${roles[role]} · ${actor}：无发现`));
      for (const finding of d.findings) {
        if (count++ % 3===0) root.append(el('h3',`问题组 ${Math.ceil(count/3)}`));
        const part=el('article');
        part.append(el('strong',`${roles[role]} · ${actor} · ${finding.blocking?'阻断':'建议'}`,finding.blocking?'danger':''),
          el('p',`${finding.document.id} @${finding.document.revision} · 字节 ${finding.offset}`),
          el('pre',finding.quote),el('p',finding.issue),el('p',finding.impact));
        root.append(part);
      }
    } else root.append(el('h3',`${actor} · ${{escalate:'缺席升级',resolve:'裁定',retry:'重新评审',approve:'批准',reject:'拒绝'}[d.action]} ${d.reason || ''}`));
  }
  if (c.current) controls(c);
  window.scrollTo(0,0);
}
perform(async () => {
  try {await list();} catch(e) {signedOut(); if (e.message!=='unauthorized') throw e;}
});
