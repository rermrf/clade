'use strict';
// Only this fixture owns scripted actions. It cannot sign a live approval.
const fs=require('node:fs'), crypto=require('node:crypto'), http=require('node:http');
const assert=require('node:assert/strict');
const {decide}=require('./offline-codex.cjs');
const {serve}=require('../../infra/a6/gateway.cjs');
const {Ledger}=require('../../infra/a6/ledger.cjs');
const {sha,permitId,message,checkPolicy}=require('../../infra/a6/policy.cjs');
function response(body,text){
  return {object:'response',model:body.model,id:'resp_'+crypto.randomUUID(),tools:[],tool_choice:'none',parallel_tool_calls:false,service_tier:'default',
    max_output_tokens:body.max_output_tokens,store:false,status:'completed',output:[{id:'msg_'+crypto.randomUUID(),
    type:'message',role:'assistant',status:'completed',content:[{type:'output_text',text,annotations:[]}]}],
    usage:{input_tokens:3200,input_tokens_details:{cached_tokens:100},output_tokens:100,
      output_tokens_details:{reasoning_tokens:0},total_tokens:3300}};
}
function stream(r) {
  const item=r.output[0],text=item.content[0].text;
  const events=[
    {type:'response.created',response:{id:r.id,status:'in_progress',output:[],tools:[]}},
    {type:'response.in_progress',response:{id:r.id,status:'in_progress',output:[],tools:[]}},
    {type:'response.output_item.added',output_index:0,item:{id:item.id,type:'message',role:'assistant',status:'in_progress',content:[]}},
    {type:'response.content_part.added',item_id:item.id,output_index:0,content_index:0,part:{type:'output_text',text:''}},
    ...[text.slice(0,9),text.slice(9)].map(delta=>({type:'response.output_text.delta',item_id:item.id,output_index:0,content_index:0,delta})),
    {type:'response.output_text.done',item_id:item.id,output_index:0,content_index:0,text},
    {type:'response.content_part.done',item_id:item.id,output_index:0,content_index:0,part:item.content[0]},
    {type:'response.output_item.done',output_index:0,item},
    {type:'response.completed',response:r}];
  return events.map((e,sequence_number)=>'event: '+e.type+'\ndata: '+JSON.stringify({...e,sequence_number})+'\n\n').join('');
}
function sign(record,dir,contract){
  checkPolicy(record.permit,contract,false);
  for(const role of ['B1','B2']){
    const {privateKey,publicKey}=crypto.generateKeyPairSync('ed25519');
    fs.writeFileSync(require('node:path').join(dir,role+'.pub'),Buffer.from(publicKey.export({format:'jwk'}).x,'base64url'),{flag:'wx'});
    record[role]=crypto.sign(null,message(role,record),privateKey).toString('hex');
  }
  return record;
}
module.exports={response,stream,sign};
if(require.main!==module)return;
const contract=JSON.parse(require('node:child_process').execFileSync(process.argv[2],['experiment-contract'],{windowsHide:true}));
const proxy=crypto.randomBytes(32).toString('hex'),dir=process.cwd();
Ledger.init('account.db',{project:'offline',source:'synthetic',currency:'USD',input:204800,output:32768,
  limit:200000,rpm:8,tpm:300000});
const ledger=new Ledger('account.db');
const options={dir,contract,ledger};
const provider=http.createServer(async(req,res)=>{
  assert.equal(req.url,'/v1/responses');assert.equal(req.headers.authorization,undefined);
  let raw='';for await(const b of req)raw+=b;
  const body=JSON.parse(raw),frame=JSON.parse(body.input[2].content[0].text);
  assert.equal(req.headers['x-client-request-id'],'clade-'+frame.call_id);
  fs.writeFileSync('received-'+crypto.randomUUID()+'.flag',sha(raw),{flag:'wx'});
  const r=response(body,JSON.stringify({decision:decide(frame)}));
  const sse=frame.round%2===0;
  res.writeHead(200,{'content-type':sse?'text/event-stream':'application/json','x-request-id':'req_'+crypto.randomUUID()});
  res.end(sse?stream(r):JSON.stringify(r));
});
provider.listen(0,'127.0.0.1',()=>{
  options.localPort=provider.address().port;
  const server=serve(options,0,e=>{console.error('offline gateway',e.code,e.stack?.match(/\w+\.cjs:\d+/g)?.slice(0,3));process.exitCode=2;});
  server.once('listening',()=>console.log(JSON.stringify({port:server.address().port,proxy,client:contract.client})));
  const lines=require('node:readline').createInterface({input:process.stdin});
  lines.once('line',line=>{
    const record=sign(JSON.parse(line),dir,contract);
    options.policy=permitId(record.permit);
    fs.writeFileSync('active.json',JSON.stringify({policy:options.policy,generation:1,suite:record.permit.experiment.suite}),{flag:'wx'});
    fs.writeFileSync(options.policy+'.json',JSON.stringify(record),{flag:'wx'});
    console.log('ready');
  });
  lines.once('close',()=>{
    provider.close();server.close();
    const rows=ledger.facts();
    const report=require('../../infra/a6/audit.cjs').audit(ledger,options.policy,Buffer.from(proxy),JSON.parse(fs.readFileSync('audit.json')));
    assert.ok(!report.first_pass && report.passed_after_compile_failure && report.passed_after_test_failure && report.pages===1 && !report.autonomy_accepted);
    console.error('PASS A6 synthetic audit',report.requests,report.usage_micros,rows.map(r=>r.intent.input_bytes));
    ledger.close();
    assert.equal(rows.length,8);
    assert.ok(rows.every(r=>r.state==='settled' && r.detail.fact.source==='synthetic'));
  });
});
setTimeout(()=>process.exit(2),300000).unref();
