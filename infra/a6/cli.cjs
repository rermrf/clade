'use strict';
// No fetch, credential lookup or ledger creation during preflight.
const path=require('node:path');
const {canonical,requireThat,sha,read,privateFile,jsonFile,hex,permitId,message,approve,checkPolicy,hold}=require('./policy.cjs');
const {Ledger,verifyProof}=require('./ledger.cjs');
const {serve,exportProof,exportUnsent}=require('./gateway.cjs');
const {prepare}=require('./blind.cjs');

function configuration(file) {
  const cfg=jsonFile(file);
  for (const k of ['contract','directory','ledger']) requireThat(path.isAbsolute(cfg[k]),'absolute_paths_required');
  const contract=jsonFile(cfg.contract);
  requireThat(contract.client==='caf637aea55742b9c677dcf10f4483acf8f367d6028b69fb28fd785126cb7aa2'
    && contract.endpoint==='https://api.openai.com/v1/responses'
    && sha(canonical(contract))==='ff2912b98a931eeaee77c922c73dc7639785023b54c2aedff49ea172f5032b42','unexpected_client');
  return {cfg,contract};
}
function select(call,file,arg) {
  if(call==='prepare')return prepare(file);
  if(call==='challenge'){
    const record=jsonFile(file);
    return {permit:permitId(record.permit),B1:message('B1',record).toString(),B2:message('B2',record).toString()};
  }
  const {cfg,contract}=configuration(file);
  if(call==='template'){
    const m=jsonFile(arg);
    const {account}=cfg;
    const x={schema:1,reviewer:m.reviewer,terms:m.terms,source:'real',project:account.project,identity:m.identity,model:contract.model,
      route:contract.endpoint,tier:'default',purpose:'experiment',base:m.base,suite:m.suite,client:contract.client,
      generation:m.generation,port:m.port,proxy_key:m.proxy_key,region:m.region,retention:m.retention,
      destruction:m.destruction,price:m.price,input:25600,output:4096,total_input:204800,total_output:32768,
      single:m.single,total:m.total,rpm:account.rpm,tpm:account.tpm};
    if(cfg.compatible!==undefined){
      x.compatible=cfg.compatible;x.model=cfg.model;
      x.route=require('./compatible.cjs').endpoint(x.compatible,x.model);
    }
    const p={workspace:m.workspace,repo_id:m.repo_id,order:m.order,origin:'live',model_image:contract.image,
      processors:m.processors,model:'responses-v1',provider:x.compatible?.id||'openai',data_class:m.data_class,adapter:'clade.agent.v2',
      destination:x.route,region:x.region,retention:x.retention,meter:'responses-usage/v1',outbound:true,
      fee_micros:x.total,expires_ms:m.expires_ms,receipt_key:m.receipt_key,max_calls:8,admission_only:false,experiment:x};
    if(cfg.purpose==='delivery'){
      requireThat(account.purpose==='delivery' && !cfg.compatible,'invalid_account');
      p.delivery={...x,purpose:'delivery',task:m.task,authority:m.authority,suite:p.processors};
      delete p.experiment;
    }else requireThat(!cfg.purpose||cfg.purpose==='experiment');
    checkPolicy(p,contract,true);
    return p;
  }
  if(call==='plan'){
    const p=jsonFile(arg),x=checkPolicy(p,contract,true);
    requireThat(x.input>=25600,'unproven_token_limit');
    return {id:permitId(p),single:hold(x),worst:hold(x)*p.max_calls,authorized:false};
  }
  if(call==='init'){
    requireThat(cfg.account.source==='real' && cfg.account.currency==='USD' && /^proj_[\w-]+$/.test(cfg.account.project));
    if(cfg.compatible){
      const endpoint=require('./compatible.cjs').endpoint(cfg.compatible,cfg.model);
      requireThat(cfg.account.provider===cfg.compatible.id && cfg.account.endpoint===endpoint
        && cfg.account.protocol===cfg.compatible.protocol && cfg.account.model===cfg.model && cfg.account.limit<=2000000,'account_mismatch');
    }
    Ledger.init(cfg.ledger,cfg.account);
    return {initialized:true};
  }
  if(['status','recover','close-unsent','audit'].includes(call)){
    const book=new Ledger(cfg.ledger,call!=='close-unsent');
    try{
      requireThat(canonical(book.account)===canonical(cfg.account),'account_mismatch');
      if(call==='audit'){
        requireThat(hex(cfg.policy));
        const key=read(path.join(cfg.directory,'proxy-'+cfg.policy+'.key'),128);
        return require('./audit.cjs').audit(book,cfg.policy,key,JSON.parse(read(arg,4194304)));
      }
      if(call==='status'){
        const calls=book.facts(),conflict=book.frozen();
        const pending=calls.filter(r=>['reserved','marked','unknown'].includes(r.state)).map(r=>r.id);
        return {frozen:conflict||pending.length>0,conflict,pending,calls};
      }
      let r=book.get(arg);requireThat(r && r.policy===cfg.policy && hex(r.policy),'unknown_call');
      if(call==='close-unsent'){book.stopUnsent(arg);r=book.get(arg);}
      if(r.state==='not_sent'){
        exportUnsent(cfg.directory,read(path.join(cfg.directory,'proxy-'+r.policy+'.key'),128),r);
        return {call:arg,action:'not_sent_closed'};
      }
      // Only export existing signed evidence. No inference, no refund, no
      // synthesis of a response from a provider ID or aggregate project bill.
      if(['settled','discarded'].includes(r.state)){
        const proof=JSON.parse(r.detail);
        const key=read(path.join(cfg.directory,'proxy-'+r.policy+'.key'),128);
        const x=JSON.parse(r.intent).context.context.policy;
        requireThat(sha(key)===x.proxy_key && r.policy===cfg.policy);
        verifyProof({policy:r.policy,key,x},r,proof);
        exportProof(cfg.directory,proof);
        return {call:arg,action:'exported_for_inquiry_only'};
      }
      return {call:arg,state:r.state,action:['unknown','marked'].includes(r.state)?
        'hold_for_manual_provider_reconciliation':'no_replay'};
    }finally{book.close();}
  }
  requireThat(['check','serve'].includes(call));
  const policy=cfg.policy,dir=cfg.directory;
  const delivery=cfg.purpose==='delivery';
  const enabled=delivery?process.env.CLADE_DELIVERY_MODEL_ENABLE:process.env.CLADE_A6_ENABLE;
  if(call==='serve')requireThat(arg===policy && enabled===policy,'disabled');
  const {x,record}=approve(dir,policy,contract,true);
  requireThat(delivery===(x.purpose==='delivery') && delivery===(cfg.account.purpose==='delivery'),'wrong_purpose');
  requireThat(canonical(cfg.compatible??false)===canonical(x.compatible??false)
    && (!x.compatible || (cfg.model===x.model && cfg.account.limit<=2000000
      && cfg.account.provider===x.compatible.id && cfg.account.endpoint===x.route
      && cfg.account.protocol===x.compatible.protocol && cfg.account.model===x.model)),'account_mismatch');
  requireThat(x.input===25600 && x.total_input===x.input*record.permit.max_calls
    && x.total_output===x.output*record.permit.max_calls && x.total>=hold(x)*record.permit.max_calls,'insufficient_headroom');
  const ledger=new Ledger(cfg.ledger,call==='check');
  try{
  const a=ledger.account;
  requireThat(!ledger.frozen() && canonical(a)===canonical(cfg.account) && a.project===x.project && a.source==='real' && a.currency===x.price.currency
    && a.limit>=x.total && a.input>=x.total_input && a.output>=x.total_output
    && a.rpm>=x.rpm && a.tpm>=x.tpm,'account_mismatch');
  if(call==='check'){
    ledger.capacity({x,record,policy});
    ledger.close();
    return {policy,model:x.model,price:x.price.version,single:hold(x),total:x.total,credential_checked:false,outbound:false};
  }
  requireThat(arg===policy && enabled===policy
    && process.execArgv.length===0 && !process.env.NODE_OPTIONS && !process.env.NODE_EXTRA_CA_CERTS
    && !process.env.NODE_USE_SYSTEM_CA && !process.env.NODE_USE_ENV_PROXY && !process.env.SSLKEYLOGFILE,'disabled');
  ledger.capacity({x,record,policy});
  }catch(e){ledger.close();throw e;}
  const credential=()=>{
    const file=delivery?process.env.CLADE_DELIVERY_PROJECT_KEY_FILE:x.compatible?cfg.credential_file:process.env.CLADE_A6_PROJECT_KEY_FILE;
    const key=privateFile(file,[dir,path.dirname(cfg.ledger),cfg.account.witness],512).toString('ascii').trim();
    requireThat((x.compatible?/^[A-Za-z0-9_.~+\/-]{16,512}$/.test(key)&&!key.startsWith('sk-proj-'):/^sk-proj-[a-zA-Z0-9_-]{32,}$/.test(key)) && sha(key)===x.identity,'wrong_project_identity');
    return key;
  };
  const options={contract,dir,policy,ledger,credential,delivery};
  const server=serve(options,x.port,()=>console.error('request refused; consult ledger'));
  server.on('listening',()=>console.log(JSON.stringify({listening:x.port,policy})));
  server.on('error',()=>{console.error('gateway unavailable');process.exitCode=2;});
  const shutdown=()=>{options.stopping=true;server.close(()=>ledger.close());};
  process.once('SIGINT',shutdown);process.once('SIGTERM',shutdown);
}
if(require.main===module){
  try{
    const result=select(...process.argv.slice(2));
    if(result!==undefined)console.log(JSON.stringify(result));
  }catch(e){
    console.error(JSON.stringify({error:/^[A-Za-z0-9_]{1,48}$/.test(e.code||'')?e.code:'invalid_configuration'}));
    process.exitCode=2;
  }
}
module.exports={select};
