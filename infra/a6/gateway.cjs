'use strict';
const net=require('node:net'),fs=require('node:fs'),path=require('node:path');
const {timingSafeEqual,randomBytes}=require('node:crypto');
const {requireThat,hex,sha,canonical,tag,charge,approve}=require('./policy.cjs');
const {post,checkBody}=require('./responses.cjs');

function exportProof(dir,proof) {
  const dest=path.join(dir,'observed-'+proof.fact.body_sha256+'.json');
  try{fs.writeFileSync(dest,canonical(proof),{mode:0o600,flag:'wx',flush:true});}
  catch(e){if(e.code!=='EEXIST'||fs.readFileSync(dest,'utf8')!==canonical(proof))throw e;}
}
function exportUnsent(dir,key,row){
  requireThat(row.state==='not_sent' && row.cost===0 && row.input===0 && row.output===0,'possibly_sent');
  const d=JSON.parse(row.intent);
  requireThat(sha(key)===d.context.context.policy.proxy_key);
  const fact={status:'not_sent',call_id:row.id,body_sha256:d.body_sha256,binding:sha(canonical(d.context)),output_bytes:0};
  exportProof(dir,{fact,tag:tag(key,row.policy,d.body_sha256,fact)});
}
function header(a,h) {
  requireThat(h.permit===a.policy && hex(h.digest) && hex(h.tag) && /^[0-9a-f-]{36}$/.test(h.nonce)
    && timingSafeEqual(Buffer.from(tag(a.key,a.policy,h.digest,h.ticket)),Buffer.from(h.tag)),'invalid_ticket');
  return tag(a.key,a.policy,h.digest,{challenge:h.nonce});
}
function lines(socket){
  let s='',count=0;
  return (async function*(){
    socket.setEncoding('utf8');
    for await(const chunk of socket){
      count+=Buffer.byteLength(chunk);requireThat(count<=32768,'request_limit');
      s+=chunk;
      const split=s.indexOf('\n');
      if(split>=0){
        requireThat(split===s.length-1,'bad_frame');
        const line=s.slice(0,split);s='';yield line;
      }
    }
  })();
}
async function exchange(options,socket){
  const {contract,dir,policy,ledger,credential,localPort}=options;
  const live=!localPort;
  const current=()=>approve(dir,policy,contract,live);
  const a=current(),{x}=a;
  requireThat((x.purpose==='delivery')===(options.delivery===true),'wrong_purpose');
  const input=lines(socket);
  const h=JSON.parse((await input.next()).value);
  socket.write(header(a,h));
  const raw=(await input.next()).value;
  requireThat(typeof raw==='string' && sha(raw)===h.digest,'invalid_body');
  checkBody(raw,contract,a,h.ticket);
  const [call,physical_thread,physical_turn,process,b]=h.ticket;
  const binding=sha(canonical(b)),client='clade-'+call;
  const deadline=Math.min(b.stop_ms,Date.now()+20000);
  const active=()=>{
    requireThat(!socket.destroyed && !socket.readableEnded && !options.stopping && Date.now()<deadline
      && current().record.development===b.order,'cancelled');
  };
  active();
  let key;
  let intent;
  try{intent=ledger.reserve(a,call,{body_sha256:h.digest,context:b,physical_thread,physical_turn,process,
    input_bytes:Buffer.byteLength(raw),client_request:client});}
  catch(e){
    const denied=ledger.get(call);
    if(denied?.state==='not_sent' && denied.policy===policy)exportUnsent(dir,a.key,denied);
    throw e;
  }
  requireThat(intent,'already_reserved');
  // Challenge created after reservation, on this socket only. The controller
  // holds the workspace fence through the durable mark and POST initiation.
  const ready=randomBytes(32).toString('hex');
  let until,expires;
  const gate=()=>{active();requireThat(Date.now()<until && performance.now()<expires,'release_expired');};
  try {
    if(live){
      key=credential();
      requireThat(sha(key)===x.identity,'identity_mismatch');
    }
    socket.write(ready);
    const release=JSON.parse((await input.next()).value);
    until=release.until;
    requireThat(Number.isSafeInteger(until) && until<=Date.now()+350 && hex(release.ack)
      && timingSafeEqual(Buffer.from(release.ack),Buffer.from(tag(a.key,policy,h.digest,{ready,until}))),'no_send_right');
    expires=performance.now()+Math.min(350,until-Date.now());
    ledger.mark(call,intent,gate);
  }
  catch(e){
    if(ledger.get(call)?.state==='reserved'){
      ledger.stopUnsent(call);
      exportUnsent(dir,a.key,ledger.get(call));
    }
    throw e;
  }
  const ids={},cancel=new AbortController();
  const stop=()=>cancel.abort();
  socket.once('close',stop);
  const timer=setTimeout(stop,Math.max(1,deadline-Date.now()));
  const watch=setInterval(()=>{try{active();}catch{stop();}},150);
  try{
    gate();
    const pending=post(a,client,raw,cancel.signal,ids,key,localPort);
    socket.write(tag(a.key,policy,h.digest,{started:ready}));
    const r=await pending;
    const {text,usage,item}=r;
    const output_bytes=Buffer.byteLength(text);
    const fact={call_id:call,client_request:client,...ids,item,body_sha256:h.digest,reply_sha256:sha(text),
      input_bytes:Buffer.byteLength(raw),output_bytes,physical_thread,physical_turn,process,source:x.source,
      status:r.usable?'completed':'discarded',fee_micros:charge(x.price,usage),meter:'responses-usage/v1',binding,identity:x.identity,
      project:x.project,model:x.model,tier:x.tier,price:x.price.version,usage,observed_ms:Date.now()};
    const proof={fact,tag:tag(a.key,policy,h.digest,fact,output_bytes)};
    let valid=r.usable;
    try{active();}catch{valid=false;}
    ledger.settle(a,call,intent,proof,!valid);
    exportProof(dir,proof);
    requireThat(valid,'not_adoptable');
    socket.end(canonical({...proof,text}));
  }catch(e){
    const reason=typeof e.code==='string' && /^[a-zA-Z0-9_]{1,48}$/.test(e.code)?e.code:'invalid_response';
    ledger.unknown(call,reason,ids);
    throw e;
  }finally{clearTimeout(timer);clearInterval(watch);socket.off('close',stop);}
}
function serve(options,port,onError=()=>{}){
  const server=net.createServer(socket=>{
    socket.setTimeout(21000,()=>socket.destroy());
    socket.on('error',()=>socket.destroy());
    exchange(options,socket).catch(e=>{onError(e);socket.destroy();});
  });
  server.maxConnections=4;
  return server.listen(port,'127.0.0.1');
}
module.exports={serve,exportProof,exportUnsent};
