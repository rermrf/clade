'use strict';
const $ = id => document.getElementById(id);
const roles = { release:'生产审批人', safety: '安全与并发', simplicity: '简化设计', source: '源码核对', approver: '审批人' };
const labels = { debate: '独立评审', manual: '待人工裁定', human: '待批准', approved: '已批准', rejected: '已拒绝', stale: '已失效' };
const errors = {
  permission_denied:'未获得本次动作权限。', not_independent:'本次决定需要独立人员。',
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
let user, selected, workDeadline, busy = false;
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
    if (typeof selected==='object' && selected) $('content').replaceChildren();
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
  clearTimeout(workDeadline);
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
$('back').onclick = () => perform(() => selected?.order ? workList() : list());
$('refresh').onclick = () => perform(() => selected?.order ? openWork(selected) : selected?.queue ? workList() : selected ? openCard(selected) : list());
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
  if (user.role==='release') { releaseList(after); return workLink(); }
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
  workLink();
  window.scrollTo(0,0);
}
function workLink() {
  $('content').prepend(button('工作单审批','git-branch',()=>perform(()=>workList())));
}
function releaseList(after) {
  $('heading').textContent='生产审批';
  const root=$('content');
  root.replaceChildren();
  if (!user.cards.length) root.append(el('p','暂无待审批的发布','empty'));
  for (const {bundle:b,digest,current,display} of user.cards) {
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
      ['旧版推断',display?.inferred ?? '无法核对'],
      ['预演',e.preview.changes.join('、')||'无变更'],['预发布验证记录',display?.checks ?? '无法核对'],
      ['日志',e.preview.log+' · '+e.acceptance.log],['证据 SHA-256',op.evidence],['审批包 SHA-256',digest]]) {
      const cell=el('div');cell.append(el('dt',name),el('dd',value,name==='受影响路径'?'path':''));details.append(cell);
    }
    panel.append(details);
    if (current && display) {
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
    const label=data[previous ? 'old_design_label' : 'design_label'];
    const text = version.draft ? [label,version.draft.paths.join(', ')].filter(Boolean).join(' · ')+'\n'+version.draft.body : version.body;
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
const purposes = {
  develop:'批准本地开发', submit_pr:'推送此候选并创建 PR（不合并）',
  merge:'合并 PR', promote:'提升至隔离发布目标', rollback:'回退至直接前驱'
};
function workLabel(action,target,bundle) {
  if(bundle?.post_merge)return '复核已合并提交（不再合并）';
  if(bundle?.restricted)return '仅续签已封存候选的取证';
  if(bundle?.confirmed_ref)return '仅创建 PR（不推送、不合并）';
  return purposes[action] + (action==='merge' && target ? ' #'+target.pr : '');
}
async function workList(after) {
  clearTimeout(workDeadline);
  const page=await api({op:'work_list',after});
  selected={queue:true};
  $('heading').textContent='工作单审批';
  $('back').hidden=false;
  const root=$('content');
  root.replaceChildren();
  if (!page.cards.length) root.append(el('p','暂无工作单','empty'));
  for (const key of page.cards) {
    const row=button(key.order,'git-branch',()=>perform(()=>openWork(key)),'row');
    row.append(el('small',workLabel(key.action,undefined,key)||'未知动作'));
    root.append(row);
  }
  if (after) root.append(button('首页','arrow-left',()=>perform(()=>workList())));
  if (page.more) root.append(button('下一页','git-branch',()=>perform(()=>workList(page.last))));
  window.scrollTo(0,0);
}
// Canonical v1, including UTF-8 key order and literal control characters.
function canonical(v) {
  if (typeof v==='string') return '"'+v.replace(/["\\\x00-\x1f]/g, c =>
    c==='"'||c==='\\' ? '\\'+c : '\\u'+c.charCodeAt(0).toString(16).padStart(4,'0'))+'"';
  if (Array.isArray(v)) return '['+v.map(canonical).join(',')+']';
  // All object keys in these closed schemas are ASCII.
  if (v && typeof v==='object') return '{'+Object.keys(v).sort().map(k=>canonical(k)+':'+canonical(v[k])).join(',')+'}';
  if (typeof v==='boolean'||Number.isSafeInteger(v)) return String(v);
  throw new Error('target_mismatch');
}
async function checksum(kind,v,version=1) {
  const bytes=new TextEncoder().encode('clade/'+kind+'/v'+version+'\n'+canonical(v));
  const digest=await crypto.subtle.digest('SHA-256',bytes);
  return Array.from(new Uint8Array(digest),n=>n.toString(16).padStart(2,'0')).join('');
}
async function matchingWork(c,key) {
  const b=c.bundle;
  if (!['clade.work.v1','clade.work.v2'].includes(b?.schema) || b.workspace!==user.workspace || b.order!==key.order || b.action!==key.action ||
      !Object.hasOwn(purposes,b.action) || !b.scope?.mandatory?.length || !b.paths?.length ||
      (b.action!=='develop' && ((!b.publication && b.origin!=='fixture') || b.target?.action!==b.action)) ||
      !c.profile || !c.acceptance || !c.design || !c.plan || !c.sources?.length) return false;
  const docs=b.scope.mandatory.filter(m=>['policy','requirement'].includes(m.reason));
  if (docs.length!==c.sources.length) return false;
  for (const [i,d] of docs.entries()) {
    if (canonical(d.revision.doc)!==canonical(c.sources[i].document) ||
        await checksum('revision',c.sources[i].content)!==d.revision.content_digest) return false;
  }
  for (const key of ['design','plan']) {
    const revision=b.scope[key];
    if (!revision || canonical(b.binding[key])!==canonical(revision.doc) ||
        await checksum('revision',c[key])!==revision.content_digest) return false;
  }
  const version=b.schema==='clade.work.v2'?2:1;
  if ((version===2)!==(b.scope.editor?.snapshot?.schema===2)) return false;
  return await checksum('approval',b,version)===c.digest && await checksum('scope',b.scope,version)===b.scope_digest &&
    await checksum('profile',c.profile)===b.profile.digest && await checksum('acceptance',c.acceptance)===b.acceptance.digest;
}
function workNotice(b) {
  if (b.restricted) return '仅续签本地取证，不授予编辑、模型调用、推送或合并权限。';
  if (b.action!=='develop') return b.publication?b.risk:'试验快照，仅记录决定，不执行外部写入。';
  if (b.scope.model_permit?.outbound) return '本地开发实验。独立授权 B1、B2 生效后，仅推理代理可向指定模型披露批准的材料并产生费用。封存后仅可本地取证，禁止托管写入。';
  return '仅授权本地开发。封存后，独立服务仅可对同一候选各执行一次提交生成、验证和只读复核。无外发权。';
}
function renewalDetails(r) {
  return [['封存摘要',r.reference],['可新执行的取证',r.remaining.join('、')||'无'],
    ['仅查证原结果',(r.check_only||[]).join('、')||'无']];
}
function modelHeading(b) {
  const m=b.scope.model_permit;
  if (b.restricted || b.action!=='develop') return m.outbound?
    '原开发许可 · 曾申请推理披露，本次不授予模型调用权':'原开发许可 · 仅本地';
  if (m.outbound) return '本地开发 · 仅批准的推理代理可出站';
  return m.admission_only?'本地多轮开发 · 禁止外发 · 仅能力预检':'本地多轮开发 · 禁止外发';
}
function expireWork() {
  const root=$('content');
  root.querySelector('form')?.remove();
  root.querySelector('.state')?.remove();
  root.querySelector('.queue-status')?.remove();
  root.prepend(el('p','此工作单已过期，请重新申请。','danger'));
}
async function openWork(key) {
  clearTimeout(workDeadline);
  selected=key;
  $('back').hidden=false;
  const root=$('content');
  root.replaceChildren();
  const c=await api({op:'work_detail',order:key.order,action:key.action});
  const b=c.bundle;
  $('heading').textContent=key.order+' · '+(workLabel(key.action,b?.target,b) || '未知动作');
  if (!await matchingWork(c,key).catch(()=>false)) {
    root.append(el('p','无法核对签署包，仅可查看。','danger'),el('pre',JSON.stringify(b,null,2)));
    return;
  }
  const a=b.action, t=b.target, d=t?.deployment;
  const summary=el('dl',undefined,'summary');
  const cells=[['动作',workLabel(a,t,b)],['来源',b.origin+' · '+b.repo_id],['仓库',b.repository],
    ['提案',b.order+' · #'+b.serial],['作者',b.author],['基线',b.base.value],['写入路径',b.paths.join('\n')],
    ['风险',b.risk],['成本',b.cost],['截止',new Date(b.expires_at).toISOString()],['范围 SHA-256',b.scope_digest],['审批包 SHA-256',c.digest]];
  if (b.schema==='clade.work.v2') cells.push(['Git 格式',b.base.algorithm],['完整清单 SHA-256',b.scope.editor.snapshot.manifest_sha256]);
  if (b.restricted) {
    root.append(el('p','仅为已封存候选续签未完成的本地取证，不重新授予设备权限。','danger'));
    cells.push(...renewalDetails(b.restricted));
  }
  if (b.publication) {
    cells.push(['托管仓库',b.destination.owner+'/'+b.destination.repo],['封存摘要',b.publication],['目标分支','main']);
    if (b.proposal) cells.push(['提案摘要',t.proposal],['检查 ID',String(b.evidence.check.id)],['复核 ID',String(b.evidence.review.id)]);
    if (b.post_merge) cells.push(['已合并提交',b.post_merge.commit.value],['独立复验',b.post_merge.invocation],['原许可签署',b.post_merge.original]);
    if (b.shipment) {
      const op=b.shipment.operation;
      cells.push(['合并提交',op.m.value],['构建键',op.k],['来源附录',op.source_appendix_ref],['冻结验收',op.spec_ref],
        ['预期前态',op.previous],['操作意图',op.intent],['实装检查',b.shipment.spec.body.criteria.filter(x=>x.required&&x.stages.includes(op.action)).map(x=>x.id).join('、')]);
    }
    if (b.merge_slot) cells.push(['申请许可代次',String(b.merge_slot.generation)],['前驱许可',b.merge_slot.predecessor||'首代']);
    if (c.permit) {
      const p=c.permit;
      const facts={unsent:'未发送',possibly_sent:'可能已发送，仅核对',confirmed:'已确认成功',not_applied:'已确认未执行'};
      const reasons={conflict:'冲突冻结',revoked:'已撤销',expired:'已到期',recheck_required:'发送前须重新核权'};
      cells.push(['合并事实',facts[p.state]||'需核对'],['许可',p.digest],['发送截止',new Date(p.expires_ms).toISOString()],
        ['许可状态',reasons[p.reason]||'不可再发送'],['后继许可',p.successor||'无']);
    }
  }
  if (d) cells.push(['当前制品',d.previous.state==='empty'?'首次部署':d.previous.artifact],['目标制品',d.artifact],['发布目标',d.environment]);
  if (t?.candidate) cells.push(['候选提交',t.candidate.head.value],['差异摘要',t.candidate.diff],['目标',t.branch || t.preview]);
  for (const [name,value] of cells) {
    const cell=el('div'); cell.append(el('dt',name),el('dd',value,'path')); summary.append(cell);
  }
  root.append(status(c),el('p',workNotice(b),'danger'),summary);
  if (c.reason) {
    const why={approval_expired:'工作单已过期',role_revoked:'人员权限已撤销',work_authorities:'授权范围已变更',
      workspaces:'工作区权限已变更',documents:'引用已修订',path_overlap:'与其他生效规则冲突',superseded:'已由新提案替代'};
    root.append(el('p','资格已停止：'+(Object.hasOwn(why,c.reason)?why[c.reason]:c.reason),'danger'));
  }
  if (b.scope.reader) {
    const reader=b.scope.reader;
    root.append(el('h2',b.scope.editor?'隔离编辑 · 仅封存候选':'只读上下文 · 本机录制'),el('p','设备：'+reader.devices.join('、')+'；最多 '+reader.turns+' 轮。仅必需资料是执行约束。'));
    if (b.scope.editor) {
      const e=b.scope.editor;
      if(e.toolchain.processors){
        const p=e.toolchain.processors;
        if(b.scope.mode==='local'){
          const m=b.scope.model_permit;
          const x=m.experiment;
          if(x) root.append(el('p',(b.restricted?'A6 原实验许可 · 不恢复推理':m.outbound?'A6 真实推理 · 须另行授权披露':'A6 离线联调 · 合成回复 · 零真实费用')+' · 无交付资格'),
            el('p',[m.provider,x.project,x.model,x.tier,x.route,x.region,x.retention,x.destruction].join(' · ')),
            el('p','每次输入 / 输出上限 '+x.input+' / '+x.output+' tokens，累计 '+x.total_input+' / '+x.total_output+'，最多 '+m.max_calls+' 次，单次 / 总额 '+x.single+' / '+x.total+' 微美元 · '+x.price.version));
          else if(m.adapter==='clade.agent.v2') root.append(el('p','Codex 离线实验 · 合成回复 · 仅本机回环 · 不保留正文 · 每次最多 '+m.offline.profile.output+' 输出字节 · 总费用上限 0 USD · 无交付资格'));
          if (b.disclosure) root.append(el('h3','本次申请披露的提交与文件'),el('pre',JSON.stringify(b.disclosure,null,2)));
          root.append(el('h3',modelHeading(b)),el('p',m.provider+' / '+m.model+' · '+b.origin+' · '+m.data_class+' · '+reader.turns+' 轮 · '+p.limits.tests+' 次自测 · 费用上限 '+m.fee_micros+' 微美元'));
          const detail=el('pre',JSON.stringify({permit:b.scope.model_policy_ref,policy:m,services:b.scope.local_services,budget:b.scope.context_budget},null,2));
          detail.tabIndex=0;root.append(detail);
        }
        root.append(el('h3','受控处理器 · '+p.test.id),el('p','只允许声明的执行入口。编译器读取权限不会授予模型。'));
        for(const [title,paths] of [['模型可读',b.scope.ranges.read],['编译输入',b.scope.ranges.compile]]){
          const pre=el('pre',paths.join('\n'));pre.tabIndex=0;
          root.append(el('h3',title+' · '+paths.length),pre);
        }
      }
      root.append(el('p','仅限结构化编辑和登记自测；自测不是独立验收。'),el('pre',JSON.stringify({model:e.model_image,toolchain:e.toolchain,writes:e.writes},null,2)));
    }
    for (const item of b.scope.optional) {
      const src=item.source;
      const label=src.kind==='code'?'源码 '+src.path:src.kind==='section'?src.document.id+'@'+src.document.revision+' / '+src.sid:'旧版附录 '+src.run;
      root.append(el('p',(item.class==='historical'?'历史 · ':'参考 · ')+label+' · 字节 ['+item.byte_range.join(', ')+')','path'));
    }
  }
  const progress={queued:'已排队，尚未投递',leased:'设备已领取',context_ready:b.scope.editor?'编辑输入已记录':'只读输入已记录',collecting:'正在收集候选',sealed:'候选已封存，未经独立验证',paused:'已暂停',expired:'租约已过期',cancelled:'已取消'};
  if (Object.hasOwn(progress,c.status)) root.append(el('p',progress[c.status],'queue-status'));
  if (t) {
    const diff=el('pre',b.difference);diff.tabIndex=0;
    root.append(el('h2','本次差异'),diff,el('p',b.publication?'托管步骤：'+(c.publication_steps.map(x=>x.action+' '+(x.confirmed?'已确认':'待核对')).join('、')||'未发送'):'试验消费记录：'+(c.consumed.join('、')||'无')));
  }
  for (const doc of c.sources) compare('source',doc.document.id,{source:doc.content},doc.document.revision);
  compare('design','设计 '+b.binding.design.id,c,b.binding.design.revision);
  compare('plan','计划 '+b.binding.plan.id,c,b.binding.plan.revision);
  for (const [name,value] of [['验收条件',c.acceptance],['项目配置',c.profile],['完整审批包',b]]) {
    const pre=el('pre',JSON.stringify(value,null,2));pre.tabIndex=0;root.append(el('h2',name),pre);
  }
  if (['develop','merge'].includes(a)) reviewHistory(c);
  if (c.current && c.step.kind!=='rejected') {
    if (Date.now()>=b.expires_at) expireWork();
    else {
      workDeadline=setTimeout(()=>{if (selected===key) expireWork();},b.expires_at-Date.now());
      if (c.step.kind!=='approved') {
        if (c.can_vote) controls(c,key);
        else root.append(el('p','本次决定需要独立人员或额外授权。','danger'));
      }
    }
  }
  window.scrollTo(0,0);
}
function controls(card,key) {
  const form = el('form');
  form.onsubmit = e => e.preventDefault();
  const actions = el('div', undefined, 'actions');
  const submit = decision => {
    if (!form.reportValidity()) return;
    if (key) {
      if (Date.now()>=card.bundle.expires_at) { clearTimeout(workDeadline); expireWork(); return; }
      const request={order:key.order,action:key.action,serial:card.bundle.serial,expires_at:card.bundle.expires_at,round:card.round,seq:card.seq,digest:card.digest,decision};
      perform(async()=>{form.remove();await verify({op:'work_decide',request});await openWork(key);},'正在核验工作单决定…');
      return;
    }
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
  } else if ((user.role==='approver' || (key && user.role==='release')) && ['manual','human'].includes(card.step.kind)) {
    const reason = field(form,'处置理由');
    const decide = action => {reason.required=action!=='approve'; submit(action==='approve'?{action}:{action,reason:reason.value});};
    actions.append(button('拒绝','x',()=>decide('reject'),'danger'));
    if (card.step.kind==='manual') {
      if (card.round<card.rounds) actions.append(button('重新评审','rotate-ccw',()=>decide('retry')));
      if (card.slots.length===3) actions.append(button('裁定争议','check',()=>decide('resolve'),'primary'));
    } else actions.append(button(key?workLabel(key.action,card.bundle.target,card.bundle):'批准此版本','shield-check',()=>decide('approve'),'primary'));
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
  reviewHistory(c);
  if (c.current) controls(c);
  window.scrollTo(0,0);
}
function reviewHistory(c) {
  const root=$('content');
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
}
perform(async () => {
  try {await list();} catch(e) {signedOut(); if (e.message!=='unauthorized') throw e;}
});
