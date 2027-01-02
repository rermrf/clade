'use strict';
// Provider-specific HTTP and Responses objects end at this boundary.
const {isDeepStrictEqual}=require('node:util');
const http=require('node:http'), https=require('node:https');
const {encode,requireThat,id,nat,positive,sha,hex,canonical,equal}=require('./policy.cjs');
const {endpoint,chatBody,chatResult}=require('./compatible.cjs');
const microPaths=new Set(['src/lib.rs','src/types.rs','src/normalize.rs']);
function checkBody(raw,contract,a,ticket) {
  const {x,record,scope}=a;
  const delivery=x.purpose==='delivery';
  const validPaths=delivery?new Set([...scope.ranges.read,...scope.editor.writes.map(w=>w.path)]):microPaths;
  const [call,thread,turn,processId,b]=ticket;
  requireThat(ticket.length===5 && [call,thread,turn].every(id) && thread!==turn
    && /^[a-f0-9]{64}$/.test(processId) && b.order===record.development && b.context.scope===record.scope_digest
    && equal(b.context.policy,x) && b.stop_ms<=record.permit.expires_ms,'invalid_ticket');
  requireThat(Buffer.byteLength(raw)<=24576 && Buffer.byteLength(raw)+1024<=x.input,'input_limit');
  const body=JSON.parse(raw),chat=x.compatible?.protocol==='chat';
  const wire=chat?body.messages[2].content:body.input[2].content[0].text;
  const input=[...contract.developer,wire].map((text,i)=>({
    type:'message',role:i===2?'user':'developer',content:[{type:'input_text',text}]}));
  const expected={model:x.model,stream:true,input,tools:[],tool_choice:'none',parallel_tool_calls:false,
    store:false,service_tier:'default',max_output_tokens:x.output,
    text:{format:{name:'codex_output_schema',type:'json_schema',strict:true,schema:contract.schema}}};
  requireThat(raw===canonical(chat?chatBody(expected):expected) && sha(wire)===b.wire,'unsafe_request');
  const f=parse(wire);
  const only=(o,allowed)=>Object.keys(o).every(k=>allowed.includes(k));
  requireThat(only(f,['protocol','method','origin','test','inputs','available','files','diagnostic','review','patch',
    'instructions','thread','call_id','round','previous','draft','goal','seq','writes','issued','selected','remaining'])
    && f.method==='turn/start' && f.test===scope.editor.toolchain.processors.test.id && nat(f.seq)
    && only(f.diagnostic,['reason','truncated','location','untrusted','log_sha256','summary','invocation'])
    && (!f.diagnostic.location||only(f.diagnostic.location,['path','line','column','code']))
    && only(f.review,['identity','page','page_sha256','review'])
    && only(f.remaining,['turns','tests','output_bytes'])
    && f.inputs.every(i=>only(i,['reference','text']))
    && f.issued.every(i=>only(i,['path','range','slice','before','reference'])&&validPaths.has(i.path))
    && f.selected.every(i=>only(i,['index','offset','text']))
    && f.files.every(i=>only(i,['path','bytes','sha256'])&&hex(i.sha256)&&nat(i.bytes))
    && f.call_id===call && f.protocol==='clade.agent.v2' && f.thread===b.context.thread
    && f.draft===b.context.draft && f.previous===b.context.previous && f.round===b.context.round
    && f.origin===record.permit.origin && f.goal===(delivery?x.task:contract.task) && f.instructions===contract.developer[1]
    && f.files.every(file=>validPaths.has(file.path) && !('text' in file))
    && f.available.every(item=>!item.source.path||validPaths.has(item.source.path))
    && f.inputs.every(({reference:r})=>(!r.path||delivery&&r.source==='baseline'&&validPaths.has(r.path)) && (!r.source.path||validPaths.has(r.source.path)))
    && f.selected.every(s=>f.available[s.index].source.kind==='draft')
    && !wire.includes('PRIVATE-COMPILE'),'invalid_disclosure');
  const refs=f.inputs.map(v=>v.reference);
  const fixed=scope.mandatory.map(v=>({...v,class:'required'}));
  requireThat(sha((delivery?'clade/delivery_parts/v2\n':'clade/experiment_parts/v2\n')+encode(refs))===b.context.parts
    && equal(f.writes,scope.editor.writes) && equal(f.available.slice(0,scope.optional.length),scope.optional)
    && equal(refs.slice(0,fixed.length),fixed)
    && f.available.slice(scope.optional.length).every(v=>v.source.kind==='draft'&& v.source.draft_ref===f.draft
       && f.files.some(file=>file.path===v.source.path&&file.sha256===v.sha256))
    && f.inputs.every(({reference:r,text},i)=>r.sha256===sha(text) && Buffer.byteLength(text)===r.byte_range[1]-r.byte_range[0]
       && (i<fixed.length || scope.optional.some(s=>equal(r.source,s.source)
         && r.byte_range[0]>=s.byte_range[0] && r.byte_range[1]<=s.byte_range[1])))
    && f.selected.every(s=>f.issued.some(r=>r.path===f.available[s.index].source.path
        && r.before===f.available[s.index].sha256 && r.range[0]===s.offset && sha(s.text)===r.slice))
    && (f.patch?sha(f.patch)===f.review.page_sha256:!f.review.page_sha256)
    && !('witness' in f.diagnostic) && !('log' in f.diagnostic),'invalid_disclosure');
  return f;
}
// JSON.parse alone accepts duplicate keys. Walk validated tokens, including escaped keys.
function parse(s) {
  const obj=JSON.parse(s);
  const stack=[];
  for(const m of s.matchAll(/"(?:\\.|[^"\\])*"\s*:?|[{}]/g)){
    const token=m[0];
    if(token==='{'){requireThat(stack.length<64,'response_depth');stack.push(new Set());}
    else if(token==='}')stack.pop();
    else if(token.endsWith(':')){
      const key=JSON.parse(token.slice(0,-1)),keys=stack.at(-1);
      requireThat(!keys.has(key),'duplicate_key');keys.add(key);
    }
  }
  return obj;
}
const dataLines=lines=>lines.filter(l=>l.startsWith('data:')).map(l=>l.slice(5).trimStart()).join('\n');
// Capture correlation at the first complete event. Abort may reject the
// request before the response iterator unwinds. Only decode() accepts output.
function trackCreation(ids){
  const decoder=new TextDecoder('utf8',{fatal:true});
  let prefix='';
  return chunk=>{
    if(ids.response)return;
    const text=decoder.decode(chunk,{stream:true});
    let start=0;
    for(let i=0;i<text.length;i++){
      if(text[i]!=='\n')continue;
      prefix+=text.slice(start,i+1);
      start=i+1;
      if(!prefix.endsWith('\n\n')&&!prefix.endsWith('\n\r\n'))continue;
      const payload=dataLines(prefix.split(/\r?\n/));
      prefix='';
      if(!payload)continue;
      const event=parse(payload);
      requireThat(event.type==='response.created' && id(event.response?.id),'wrong_response');
      ids.response=event.response.id;
      return;
    }
    prefix+=text.slice(start);
  };
}
function decode(data,type,ids) {
  if(type==='application/json')return parse(data);
  requireThat(type==='text/event-stream','content_type');
  let last=-1,final,created,done,delta='',item,part,textDone=false,partDone=false,invalid=false;
  const snapshots=[];
  const check=ok=>{if(!ok)invalid=true;};
  for(const block of data.replaceAll('\r\n','\n').split(/\n\n+/)) {
    const lines=block.split('\n');
    const payload=dataLines(lines);
    if(!payload) continue;
    if(payload==='[DONE]'){requireThat(final,'truncated');continue;}
    const event=parse(payload), name=lines.find(l=>l.startsWith('event:'))?.slice(6).trim();
    requireThat(!final && (!name||event.type===name) && nat(event.sequence_number)
      && event.sequence_number>last,'stream_sequence');
    if(last>=0)check(event.sequence_number===last+1);
    last=event.sequence_number;
    if(['response.created','response.in_progress'].includes(event.type))snapshots.push(event.response);
    if(event.type==='response.created'){
      requireThat(!created && id(event.response.id) && (!ids.response||ids.response===event.response.id));
      check(event.response.status==='in_progress' && !event.response.error && !event.response.incomplete_details
        && event.response.output?.length===0 && !event.response.tools?.length);
      created=ids.response=event.response.id;continue;
    }
    requireThat(created && (!event.response || event.response.id===created),'wrong_response');
    const same=event.item_id===item && event.content_index===0 && event.output_index===0;
    switch(event.type){
      case 'response.in_progress':
        check(!item && event.response?.status==='in_progress' && !event.response.error && !event.response.incomplete_details
          && event.response.output?.length===0 && !event.response.tools?.length);break;
      case 'response.output_item.added':
        check(!item && event.output_index===0 && event.item.type==='message' && id(event.item.id)
          && event.item.role==='assistant' && event.item.status==='in_progress'
          && (!event.item.phase||event.item.phase==='final_answer') && event.item.content.length===0);
        item=event.item.id;break;
      case 'response.content_part.added':
        check(same && !part && event.part.type==='output_text' && event.part.text==='');
        part=true;break;
      case 'response.output_text.delta':
        check(same && part && !textDone && typeof event.delta==='string');
        delta+=event.delta;break;
      case 'response.output_text.done':
        check(same && part && !textDone && event.text===delta);
        textDone=true;break;
      case 'response.content_part.done':
        check(same && textDone && !partDone && event.part.type==='output_text' && event.part.text===delta);
        partDone=event.part;break;
      case 'response.output_item.done':
        check(!done && partDone && event.item.id===item && event.output_index===0 &&
          isDeepStrictEqual(event.item.content,[partDone]));
        done=event.item;break;
      case 'response.completed':case 'response.incomplete':case 'response.failed':
        final=event.response;
        check(event.type==='response.'+final.status && done && final.output.length===1
          && isDeepStrictEqual(done,final.output[0]));
        break;
      default:invalid=true;
    }
  }
  requireThat(final,'truncated');
  for(const v of snapshots){
    check(v.store===undefined||v.store===false);
    for(const k of ['model','object','service_tier','max_output_tokens','tool_choice','parallel_tool_calls']){
      check(!(k in v)||v[k]===final[k]);
    }
  }
  return invalid?{...final,status:'discarded'}:final;
}
function decisionValid(d){
  const keys=(o,s)=>o&&Object.keys(o).sort().join(',')===s;
  const items=(a,f)=>Array.isArray(a)&&a.length>0&&a.length<=16&&a.every(f);
  switch(d?.action){
    case 'apply':return keys(d,'action,changes')&&items(d.changes,v=>keys(v,'end,reference,start,text')&&
      typeof v.text==='string'&&typeof v.reference==='string'&&nat(v.start)&&nat(v.end)&&v.start<=v.end);
    case 'read':return keys(d,'action,ranges')&&items(d.ranges,v=>keys(v,'index,limit,offset')&&
      nat(v.index)&&nat(v.offset)&&positive(v.limit)&&v.limit<=4096);
    case 'diff':return keys(d,'action,page')&&nat(d.page);
    case 'confirm':return keys(d,'action,review')&&typeof d.review==='string';
    case 'stop':return keys(d,'action');
    default:return false;
  }
}
function result(r,x,ids){
  requireThat(r.object==='response' && id(r.id) && r.id.startsWith('resp_') &&
    r.model===x.model && r.service_tier===x.tier && r.max_output_tokens===x.output && (r.store===undefined||r.store===false),'wrong_model');
  ids.response=r.id;
  const u=r.usage;
  require('./compatible.cjs').knownUsage(u,false);
  const usage={input:u?.input_tokens,output:u?.output_tokens,cached:u?.input_tokens_details?.cached_tokens,
    reasoning:u?.output_tokens_details?.reasoning_tokens};
  requireThat(positive(usage.input) && nat(usage.output) && nat(usage.cached) && nat(usage.reasoning)
    && usage.input<=x.input && usage.output<=x.output && usage.cached<=usage.input && usage.reasoning<=usage.output
    && u.total_tokens===usage.input+usage.output && !(u.input_tokens_details.cache_write_tokens??0),'invalid_usage');
  const [m]=r.output||[], t=m?.content?.[0];
  const valid=r.status==='completed' && !r.error && !r.incomplete_details && r.output?.length===1
    && !r.previous_response_id && !r.conversation && !r.parallel_tool_calls && r.tool_choice==='none' && Array.isArray(r.tools) && !r.tools.length && m?.type==='message' && m.role==='assistant'
    && m.status==='completed' && (!m.phase||m.phase==='final_answer') && id(m.id) && m.id.startsWith('msg_')
    && m.content.length===1 && t?.type==='output_text' && typeof t.text==='string' && !t.annotations?.length
    && Buffer.byteLength(t.text)<=4096 && usage.output>0;
  let usable=false;
  if(valid)try{
    const obj=parse(t.text);
    usable=Object.keys(obj).length===1 && decisionValid(obj.decision);
  }catch{}
  return {usage,usable,status:r.status==='completed'?'completed':'incomplete',
    item:valid?m.id:'',text:valid?t.text:''};
}
function transport(x,client,raw,credential,localPort){
  const live=x.source==='real';
  const headers={'content-type':'application/json',accept:'text/event-stream, application/json',
    'content-length':Buffer.byteLength(raw),'x-client-request-id':client,connection:'close'};
  let target;
  if(live){
    const expected=x.compatible?endpoint(x.compatible,x.model):'https://api.openai.com/v1/responses';
    requireThat(localPort===undefined && credential && sha(credential)===x.identity
      && x.route===expected,'identity_mismatch');
    target=new URL(expected);
    headers.authorization='Bearer '+credential;
    if(!x.compatible)headers['OpenAI-Project']=x.project;
  }else requireThat(x.source==='synthetic' && !credential && Number.isInteger(localPort) && localPort>=1024);
  const options=live?{hostname:target.hostname,port:Number(target.port||443),servername:target.hostname,rejectUnauthorized:true,
    minVersion:'TLSv1.2'}:{hostname:'127.0.0.1',port:localPort};
  return {...options,agent:false,method:'POST',path:target?.pathname||(x.compatible?.protocol==='chat'?'/v1/chat/completions':'/v1/responses'),headers,maxHeaderSize:16384};
}
function post(a,client,raw,signal,ids,credential,localPort){
  const {x}=a;
  const options=transport(x,client,raw,credential,localPort);
  return new Promise((resolve,reject)=>{
    const req=(x.source==='real'?https:http).request({...options,signal},async res=>{
      try{
        const request=res.headers['x-request-id'];
        if(id(request))ids.request=request;
        requireThat(res.statusCode===200,'http_'+res.statusCode);
        requireThat(id(request) && (!res.headers['openai-project']||res.headers['openai-project']===x.project),'wrong_project');
        const chunks=[];let n=0;
        const type=res.headers['content-type']?.split(';')[0];
        const track=type==='text/event-stream'?trackCreation(ids):undefined;
        for await(const b of res){
          n+=b.length;
          requireThat(n<=262144,'response_limit');
          track?.(b);
          chunks.push(b);
        }
        requireThat(res.complete,'truncated');
        const data=new TextDecoder('utf8',{fatal:true}).decode(Buffer.concat(chunks));
        if(x.compatible?.protocol==='chat'){
          requireThat(type==='application/json','content_type');
          resolve(chatResult(parse(data),x,ids,parse,decisionValid));
        }else resolve(result(decode(data,type,ids),x,ids));
      }catch(e){res.destroy();reject(e);}
    });
    req.on('error',reject);
    req.end(raw);
  });
}
module.exports={checkBody,post,transport,decode,result};
