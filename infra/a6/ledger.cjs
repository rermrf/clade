'use strict';
const {DatabaseSync}=require('node:sqlite');
const fs=require('node:fs'),path=require('node:path');
const {tag,id:validId,equal}=require('./policy.cjs');
const orderId=p=>sha(canonical([p.workspace,p.repo_id,p.order]));
const {timingSafeEqual}=require('node:crypto');
// Only a dedicated append-only authority outside the recoverable DB directory
// may witness a real project. A stale snapshot cannot overwrite a later head.
function witness(file,account){
  if(account.source==='synthetic')return file+'.history';
  const dir=account.witness;
  const root=fs.realpathSync(path.dirname(file));
  const actual=path.join(fs.realpathSync(path.dirname(dir)),path.basename(dir));
  const rel=path.relative(root,actual);
  requireThat(path.isAbsolute(dir) && (path.isAbsolute(rel)||rel.startsWith('..'+path.sep)),'witness_required');
  return dir;
}
function fingerprint(db){
  const state=['account','calls','events'].map(table=>db.prepare('SELECT * FROM '+table+' ORDER BY rowid').all());
  return sha(JSON.stringify(state));
}
function verifyProof(a,row,proof){
  const f=proof.fact, d=JSON.parse(row.intent), x=a.x;
  const digest=sha(canonical([f.body_sha256,f.binding,f.physical_thread,f.physical_turn,f.process]));
  requireThat(hex(proof.tag) && timingSafeEqual(Buffer.from(proof.tag),
    Buffer.from(tag(a.key,a.policy,f.body_sha256,f,f.output_bytes))) &&
    digest===row.binding && f.call_id===row.id && f.input_bytes===d.input_bytes &&
    f.source===x.source && f.price===x.price.version && f.project===x.project && f.model===x.model &&
    f.identity===x.identity && f.tier===x.tier && f.meter==='responses-usage/v1' &&
    f.client_request==='clade-'+row.id && f.fee_micros===charge(x.price,f.usage) &&
    validId(f.request) && validId(f.response) && (x.compatible?.protocol==='chat'||f.response.startsWith('resp_')) &&
    hex(f.body_sha256) && hex(f.reply_sha256) && ['completed','discarded'].includes(f.status)
    && nat(f.output_bytes) && f.output_bytes<=4096 && f.observed_ms>=row.start,'invalid_proof');
}
const {requireThat,hold,canonical,charge,positive,nat,hex,sha}=require('./policy.cjs');

// The directory is a dedicated project authority. A missing or behind DB
// must never be created on a serve/recovery path.
class Ledger {
  static init(file,account) {
    requireThat(['synthetic','real'].includes(account.source) && positive(account.limit)
      && positive(account.rpm) && positive(account.tpm) && positive(account.input) && positive(account.output));
    if(account.provider)requireThat(account.limit<=2000000,'account_mismatch');
    const dir=witness(file,account);
    fs.closeSync(fs.openSync(file,'wx',0o600));
    const db=new DatabaseSync(file);
    try {
      db.exec('PRAGMA synchronous=FULL; BEGIN IMMEDIATE;'+
        'CREATE TABLE account(value TEXT NOT NULL);'+
        'CREATE TABLE calls(id TEXT PRIMARY KEY, request TEXT UNIQUE, response TEXT UNIQUE,'+
        'work TEXT NOT NULL,intent TEXT NOT NULL,binding TEXT NOT NULL, policy TEXT NOT NULL, development TEXT NOT NULL, state TEXT NOT NULL,'+
        'start INTEGER NOT NULL, cost INTEGER NOT NULL, input INTEGER NOT NULL, output INTEGER NOT NULL,'+
        'detail TEXT NOT NULL);'+
        'CREATE TABLE events(seq INTEGER PRIMARY KEY, id TEXT, kind TEXT, at INTEGER, evidence TEXT);');
      db.prepare('INSERT INTO account VALUES(?)').run(canonical(account));
      db.exec('COMMIT');
    } finally { db.close(); }
    fs.mkdirSync(dir,{mode:0o700});
    const initial=new DatabaseSync(file,{readOnly:true});
    try{fs.writeFileSync(path.join(dir,'0'),fingerprint(initial),{flag:'wx',mode:0o600,flush:true});}
    finally{initial.close();}
  }
  constructor(file,readonly=false) {
    requireThat(fs.lstatSync(file).isFile());
    this.db=new DatabaseSync(file,{readOnly:readonly});
    this.db.exec('PRAGMA busy_timeout=1500; PRAGMA synchronous=FULL');
    this.account=JSON.parse(this.db.prepare('SELECT value FROM account').get().value);
    this.dir=witness(file,this.account);
    try{this.check();}catch(e){this.db.close();throw e;}
  }
  check(){
    const seq=this.db.prepare('SELECT count(*) AS n FROM events').get().n;
    requireThat(fs.lstatSync(this.dir).isDirectory() && fs.readdirSync(this.dir).length===seq+1
      && fs.readFileSync(path.join(this.dir,String(seq)),'utf8')===fingerprint(this.db),'history_incomplete');
    return seq;
  }
  close(){ this.db.close(); }
  tx(fn) {
    const db=this.db;
    db.exec('BEGIN IMMEDIATE');
    try {
      const seq=this.check();
      const result=fn();
      const next=db.prepare('SELECT count(*) AS n FROM events').get().n;
      // A crash between the watermark and commit blocks all further sends.
      if (next!==seq) {
        requireThat(next===seq+1);
        fs.writeFileSync(path.join(this.dir,String(next)),fingerprint(db),{flag:'wx',mode:0o600,flush:true});
      }
      db.exec('COMMIT');
      return result;
    } catch(e) {db.exec('ROLLBACK');throw e;}
  }
  event(id,kind,evidence) {
    this.db.prepare('INSERT INTO events(id,kind,at,evidence) VALUES(?,?,?,?)')
      .run(id,kind,Date.now(),canonical(evidence));
  }
  get(id){return this.db.prepare('SELECT * FROM calls WHERE id=?').get(id);}
  facts(){this.check();return this.db.prepare('SELECT * FROM calls ORDER BY rowid').all().map(r=>({...r,intent:JSON.parse(r.intent),detail:JSON.parse(r.detail)}));}
  frozen(){return !!this.db.prepare("SELECT 1 FROM events WHERE kind='conflict'").get();}
  capacity({x,record,policy},now=Date.now()){
    const project=this.account,cost=hold(x);
    requireThat((x.purpose==='delivery')===(project.purpose==='delivery'),'account_mismatch');
    if(x.compatible||project.provider){
      requireThat(x.compatible && project.provider===x.compatible.id && project.model===x.model
        && project.endpoint===x.route && project.protocol===x.compatible.protocol
        && project.limit<=2000000 && x.total<=500000,'account_mismatch');
    }
    requireThat(!this.frozen(),'frozen');
    requireThat(now<record.permit.expires_ms,'revoked');
    // One flight in the entire project, including uncertain calls from older approvals.
    requireThat(!this.db.prepare("SELECT 1 FROM calls WHERE state NOT IN ('settled','not_sent','discarded')").get(),'pending');
    const sum=where=>this.db.prepare('SELECT count(*) n,coalesce(sum(cost),0) cost,coalesce(sum(input),0) input,'+
      'coalesce(sum(output),0) output,coalesce(max(start),0) last FROM calls '+where);
    const account=sum('').get(), own=sum("WHERE state<>'not_sent' AND (work=? OR policy=? OR development=?)").get(orderId(record.permit),policy,record.development);
    requireThat(!this.db.prepare('SELECT 1 FROM calls WHERE work=? AND state IN (\'marked\',\'unknown\',\'settled\',\'discarded\') AND (policy<>? OR development<>?)')
      .get(orderId(record.permit),policy,record.development),'order_already_bound');
    if(x.compatible?.probe)requireThat(own.n===0,'request_limit');
    const rate=sum("WHERE state<>'not_sent' AND start>?").get(now-60000);
    requireThat(now>=account.last && own.n<record.permit.max_calls && rate.n+record.permit.max_calls-own.n<=Math.min(x.rpm,project.rpm)
      && (rate.n+record.permit.max_calls-own.n)*(x.input+x.output)<=Math.min(x.tpm,project.tpm),'request_limit');
    const remaining=record.permit.max_calls-own.n;
    for (const [used,budget] of [[own,[x.total,x.total_input,x.total_output]],[account,[project.limit,project.input,project.output]]]) {
      requireThat(cost<=x.single && cost*remaining<=budget[0]-used.cost && x.input*remaining<=budget[1]-used.input
        && x.output*remaining<=budget[2]-used.output,'over_budget');
    }
  }
  reserve(a,call,intent,now=Date.now()) {
    const {record,policy,x}=a, project=this.account;
    const cost=hold(x);
    const {body_sha256,context,physical_thread,physical_turn,process}=intent;
    const binding=sha(canonical([body_sha256,sha(canonical(context)),physical_thread,physical_turn,process]));
    requireThat(context.order===record.development && context.context.scope===record.scope_digest
      && equal(context.context.policy,x) && hex(body_sha256) && intent.client_request==='clade-'+call);
    const reserved=this.tx(()=>{
      requireThat(x.project===project.project && x.source===project.source && project.currency===x.price.currency);
      requireThat(!this.db.prepare("SELECT 1 FROM events WHERE kind='conflict'").get(),'frozen');
      const prior=this.get(call);
      if(prior){
        requireThat(prior.policy===policy && prior.binding===binding,'call_conflict');
        return false;
      }
      let reason;
      try{this.capacity(a,now);}catch(e){
        if(!['pending','request_limit','over_budget','revoked','order_already_bound'].includes(e.code))throw e;
        reason=e.code;
      }
      const state=reason?'not_sent':'reserved';
      this.db.prepare('INSERT INTO calls VALUES(?,NULL,NULL,?,?,?,?,?, ?,?,?,?,?,?)')
        .run(call,orderId(record.permit),canonical(intent),binding,policy,record.development,state,now,
          reason?0:cost,reason?0:x.input,reason?0:x.output,canonical(reason?{reason}:{}));
      this.event(call,state,{binding,policy,input:x.input,output:x.output,cost,price:x.price.version});
      if(reason)return {reason};
      return binding;
    });
    requireThat(!reserved.reason,reserved.reason);
    return reserved;
  }
  mark(id,binding,revalidate) {
    this.tx(()=>{
      const row=this.get(id);
      requireThat(row?.state==='reserved' && row.binding===binding,'no_send_right');
      requireThat(!this.db.prepare("SELECT 1 FROM events WHERE kind='conflict'").get(),'frozen');
      revalidate();
      this.db.prepare("UPDATE calls SET state='marked' WHERE id=?").run(id);
      this.event(id,'marked',{binding,client_request:'clade-'+id});
    });
  }
  stopUnsent(id) {
    this.tx(()=>{
      requireThat(this.get(id)?.state==='reserved','possibly_sent');
      this.db.prepare("UPDATE calls SET state='not_sent',cost=0,input=0,output=0 WHERE id=?").run(id);
      this.event(id,'not_sent',{});
    });
  }
  unknown(id,reason,ids={}) {
    this.tx(()=>{
      if(this.get(id)?.state!=='marked')return;
      const detail={reason,...ids};
      this.db.prepare("UPDATE calls SET state='unknown',detail=? WHERE id=?").run(canonical(detail),id);
      this.event(id,'unknown',detail);
    });
  }
  settle(a,id,binding,proof,discard=false) {
    const result=this.tx(()=>{
      const row=this.get(id);
      requireThat(row && row.binding===binding && row.policy===a.policy,'call_conflict');
      try{
        verifyProof(a,row,proof);
        const {fact:f}=proof,u=f.usage;
        if(['settled','discarded'].includes(row.state)){
          requireThat(row.detail===canonical(proof),'settlement_conflict');
          return false;
        }
        requireThat(['marked','unknown'].includes(row.state) && f.fee_micros<=row.cost &&
          positive(u.input) && u.input<=row.input && u.output<=row.output,'usage_overrun');
        const previous=JSON.parse(row.detail);
        for(const k of ['request','response']) if(previous[k])requireThat(previous[k]===f[k],'settlement_conflict');
        const state=discard||f.status==='discarded'?'discarded':'settled';
        this.db.prepare('UPDATE calls SET state=?,cost=?,input=?,output=?,request=?,response=?,detail=? WHERE id=?')
          .run(state,f.fee_micros,u.input,u.output,f.request,f.response,canonical(proof),id);
        this.event(id,state,proof);
        return true;
      }catch{
        this.event(id,'conflict',{binding});
        return 'conflict';
      }
    });
    requireThat(result!=='conflict','settlement_conflict');
    return result;
  }
}
module.exports={Ledger,verifyProof};
