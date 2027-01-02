'use strict';
// Optional third-party transports. A configuration selects exactly one wire
// protocol. No discovery, redirects, retries or model fallback.
const assert=(ok)=>{if(!ok)throw Object.assign(new Error('invalid_provider'),{code:'invalid_provider'});};
function endpoint(c,model) {
  assert(c && Object.keys(c).sort().join(',')===(c.probe===true?'base_url,id,probe,protocol':'base_url,id,protocol')
    && /^[a-z][a-z0-9-]{1,47}$/.test(c.id) && !['openai','synthetic','offline'].includes(c.id)
    && ['responses','chat'].includes(c.protocol)
    && typeof model==='string' && /^[A-Za-z0-9][A-Za-z0-9_.:/-]{0,95}$/.test(model)
    && typeof c.base_url==='string' && c.base_url.length<=256);
  const u=new URL(c.base_url);
  assert(u.protocol==='https:' && u.pathname==='/v1' && u.origin+'/v1'===c.base_url
    && u.hostname.includes('.') && u.hostname!=='openai.com' && !u.hostname.endsWith('.openai.com')
    && u.hostname.split('.').every(label=>/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(label))
    && /^[a-z]{2,63}$/.test(u.hostname.split('.').at(-1)) && (!u.port||Number(u.port)>=1));
  return c.base_url+(c.protocol==='chat'?'/chat/completions':'/responses');
}
function chatBody(r){
  const {name,strict,schema}=r.text.format;
  return {model:r.model,messages:r.input.map(i=>({role:i.role,content:i.content[0].text})),
    max_completion_tokens:r.max_output_tokens,stream:false,store:false,n:1,service_tier:r.service_tier,
    response_format:{type:'json_schema',json_schema:{name,strict,schema}}};
}
function knownUsage(u,chat){
  const allowed=(o,list)=>o&&Object.entries(o).every(([k,v])=>list.includes(k)||v===0);
  if(!(allowed(u,chat?['prompt_tokens','completion_tokens','prompt_tokens_details','completion_tokens_details','total_tokens']:
    ['input_tokens','output_tokens','input_tokens_details','output_tokens_details','total_tokens'])
    && allowed(chat?u.prompt_tokens_details:u.input_tokens_details,['cached_tokens'])
    && allowed(chat?u.completion_tokens_details:u.output_tokens_details,['reasoning_tokens'])))throw Object.assign(new Error('invalid_usage'),{code:'invalid_usage'});
}
function chatResult(r,x,ids,parse,decisionValid){
  const {positive,nat,id}=require('./policy.cjs');
  assert(x.compatible?.protocol==='chat' && r.object==='chat.completion' && id(r.id)
    && r.model===x.model && r.service_tier===x.tier);
  ids.response=r.id;
  const u=r.usage;
  knownUsage(u,true);
  const usage={input:u?.prompt_tokens,output:u?.completion_tokens,cached:u?.prompt_tokens_details?.cached_tokens,
    reasoning:u?.completion_tokens_details?.reasoning_tokens};
  assert(positive(usage.input) && nat(usage.output) && nat(usage.cached) && nat(usage.reasoning)
    && usage.input<=x.input && usage.output<=x.output && usage.cached<=usage.input && usage.reasoning<=usage.output
    && u.total_tokens===usage.input+usage.output && !u.prompt_tokens_details?.audio_tokens
    && !u.completion_tokens_details?.audio_tokens && !u.prompt_tokens_details?.cache_write_tokens);
  const choice=r.choices?.[0],msg=choice?.message;
  const valid=!r.error && (r.store===undefined||r.store===false) && Array.isArray(r.choices) && r.choices.length===1 && choice?.index===0 && choice.finish_reason==='stop'
    && msg?.role==='assistant' && !msg.tool_calls && !msg.function_call && !msg.refusal && !msg.audio
    && !msg.reasoning_content && !r.tools && !msg.annotations?.length && typeof msg.content==='string'
    && Buffer.byteLength(msg.content)<=4096 && usage.output>0;
  let usable=false;
  if(valid)try{
    const o=parse(msg.content);usable=Object.keys(o).length===1 && decisionValid(o.decision);
  }catch{}
  // A Chat choice has no Responses item id. Preserve the provider's actual
  // response id and use an explicitly local index only for the App Server.
  return {usage,usable,status:usable?'completed':'discarded',item:valid?'choice_0':'',text:valid?msg.content:''};
}
module.exports={endpoint,chatBody,chatResult,knownUsage};
