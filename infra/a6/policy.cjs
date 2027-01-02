'use strict';
// Gateway-side verification is independent of the device's credentials.
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
function requireThat(ok, code = 'invalid_binding') {
  if (!ok) throw Object.assign(new Error(code), {code});
}
const sha = data => crypto.createHash('sha256').update(data).digest('hex');
const hex = s => typeof s === 'string' && /^[0-9a-f]{64}$/.test(s);
const id = s => typeof s === 'string' && /^[a-zA-Z0-9_-]{1,128}$/.test(s);
const nat = n => Number.isSafeInteger(n) && n >= 0;
const positive = n => nat(n) && n > 0;
function canonical(value) {
  if (Array.isArray(value)) return '[' + value.map(canonical).join(',') + ']';
  if (value && typeof value === 'object') {
    return '{' + Object.keys(value).sort().map(k => JSON.stringify(k) + ':' + canonical(value[k])).join(',') + '}';
  }
  requireThat(typeof value === 'string' || typeof value === 'boolean' || nat(value));
  return JSON.stringify(value);
}
const equal = (a,b) => canonical(a) === canonical(b);
function encode(v) {
  if(typeof v==='string')return '"'+v.replace(/["\\\x00-\x1f]/g,c=>c==='"'||c==='\\'?'\\'+c:'\\u'+c.charCodeAt(0).toString(16).padStart(4,'0'))+'"';
  if(Array.isArray(v))return '['+v.map(encode).join(',')+']';
  if(v&&typeof v==='object')return '{'+Object.keys(v).sort().map(k=>encode(k)+':'+encode(v[k])).join(',')+'}';
  requireThat(typeof v==='boolean'||Number.isSafeInteger(v));
  return String(v);
}
const permitId = p => sha((p.delivery?'clade/codex_delivery/v2\n':'clade/codex_experiment/v2\n')+encode(p));
function read(file, limit = 16384) {
  const stat = fs.lstatSync(file);
  requireThat(stat.isFile() && stat.size > 0 && stat.size <= limit, 'invalid_file');
  return fs.readFileSync(file);
}
function privateFile(file,roots,limit){
  requireThat(typeof file==='string'&&path.isAbsolute(file),'invalid_identity_file');
  const resolved=fs.realpathSync(file);
  for(const root of [...roots,path.resolve(__dirname,'../..')]){
    const rel=path.relative(fs.realpathSync(root),resolved);
    requireThat(path.isAbsolute(rel)||rel.startsWith('..'+path.sep),'invalid_identity_file');
  }
  requireThat(fs.lstatSync(file).nlink===1,'invalid_identity_file');
  return read(file,limit);
}
const jsonFile = file => JSON.parse(read(file, 131072).toString('utf8').replace(/^\uFEFF/, ''));
function tag(key, permit, digest, fact, length = 0) {
  return crypto.createHmac('sha256', key).update('clade/agent-receipt/v1\n')
    .update(JSON.stringify([permit, digest, sha(canonical(fact)), length])).digest('hex');
}
function charge(price, usage) {
  const {input, cached, output, reasoning} = usage;
  requireThat([input,cached,output,reasoning,price.input,price.cached,price.output,price.fixed].every(nat)
    && cached <= input && reasoning <= output && price.cached <= price.input, 'invalid_usage');
  const raw = BigInt(input-cached)*BigInt(price.input) + BigInt(cached)*BigInt(price.cached)
    + BigInt(output)*BigInt(price.output);
  const amount = Number((raw+999999n)/1000000n) + price.fixed;
  requireThat(nat(amount), 'overflow');
  return amount;
}
const hold = x => charge(x.price, {input:x.input, output:x.output, cached:0, reasoning:0});
const {endpoint}=require('./compatible.cjs');
function checkPolicy(p, contract, live, now=Date.now()) {
  const delivery=Object.hasOwn(p,'delivery'),x=delivery?p.delivery:p.experiment;
  requireThat(delivery!==Object.hasOwn(p,'experiment'),'ambiguous_purpose');
  if(delivery){
    const k=x.authority,roles=[k?.attestor,k?.verifier,k?.b1,k?.b2,x.reviewer];
    requireThat(live && x.purpose==='delivery' && !x.compatible && roles.every(hex) && new Set(roles).size===5
      && Object.keys(k).sort().join(',')==='attestor,b1,b2,verifier' && typeof x.task==='string'
      && x.task.trim() && Buffer.byteLength(x.task)<=1024 && !x.task.includes('\0')
      && x.suite===p.processors,'invalid_delivery_policy');
  }else requireThat(x?.purpose==='experiment' && !('task' in x) && !('authority' in x));
  const custom=x?.compatible!==undefined;
  const route=custom?endpoint(x.compatible,x.model):'https://api.openai.com/v1/responses';
  requireThat(!custom || (live && x.purpose==='experiment' && x.total<=500000));
  requireThat(x?.schema===1 && p.adapter==='clade.agent.v2'
    && (live?hex(x.terms)&&hex(x.reviewer):!('terms' in x)&&!('reviewer' in x)) && p.model_image===contract.image && x.client===contract.client && p.model==='responses-v1'
    && p.meter==='responses-usage/v1' && !('offline' in p) && p.admission_only===false
    && p.max_calls===8 && p.outbound===live && p.origin===(live?'live':'fixture')
    && p.provider===(custom?x.compatible.id:live?'openai':'synthetic') && x.source===(live?'real':'synthetic')
    && p.destination===x.route && x.route===(live?route:'loopback')
    && (custom || (x.model==='gpt-4.1-mini-2025-04-14' && x.model===contract.model)) && x.tier==='default'
    && x.region===p.region && x.retention===p.retention && hex(x.suite) && hex(x.proxy_key)
    && hex(p.processors) && hex(p.receipt_key) && new Set([p.receipt_key,x.proxy_key,x.identity]).size===3
    && (x.base?.algorithm==='sha1' && /^[a-f0-9]{40}$/.test(x.base.value) || delivery && x.base?.algorithm==='sha256' && hex(x.base.value))
    && positive(x.port) && x.port>=1024 && x.port<=65535 && positive(x.generation)
    && [x.project,x.identity,x.region,x.retention,x.destruction,x.price.version].every(v=>
       typeof v==='string' && /^[a-zA-Z0-9_.:/-]{1,128}$/.test(v))
    && (live ? /^proj_[\w-]+$/.test(x.project) && hex(x.identity) && x.region!=='local' && x.retention!=='none'
      : x.project==='offline' && x.region==='local' && x.retention==='none'));
  requireThat(positive(p.expires_ms) && p.expires_ms>now && positive(x.price.until)
    && x.price.until>=p.expires_ms && x.price.currency==='USD' && positive(x.price.input)
    && positive(x.price.output) && x.input===25600 && x.output===4096
    && positive(x.total_input) && x.total_input===8*x.input
    && positive(x.total_output) && x.total_output===8*x.output
    && positive(x.single) && positive(x.total) && x.single>=hold(x) && x.total>=x.single && x.total>=8*hold(x)
    && p.fee_micros===(live?x.total:0) && positive(x.rpm) && positive(x.tpm)
    && x.rpm>=8 && x.tpm>=8*(x.input+x.output),'invalid_limits');
  return x;
}
function message(role, record) {
  requireThat(hex(record.development) && hex(record.scope_digest));
  return Buffer.from((record.permit.delivery?'clade/delivery/':'clade/a6/')+role+'/v1\n'+permitId(record.permit)+'\n'+record.development+'\n'+record.scope_digest);
}
function approve(dir, policy, contract, live) {
  requireThat(hex(policy));
  const record=jsonFile(path.join(dir,policy+'.json'));
  const p=record.permit;
  requireThat(permitId(p)===policy);
  const x=checkPolicy(p,contract,live);
  if(live){
    const raw=read(path.join(dir,'terms.json'));
    const terms=JSON.parse(raw);
    requireThat(sha(raw)===x.terms && terms.model===x.model && terms.tier===x.tier
      && terms.identity===x.identity && terms.project===x.project && equal(x.price,terms.price)
      && (!x.compatible || (equal(terms.compatible,x.compatible) && hex(terms.protocol_evidence)))
      && terms.endpoint===x.route && positive(terms.until) && terms.until>=p.expires_ms && terms.max_output_tokens===x.output
      && terms.envelope_bytes===24576 && terms.extra_tokens<=1024 && positive(terms.extra_tokens)
      && terms.tokens_per_byte===1 && terms.usage==='responses-usage/v1'
      && [terms.token_evidence,terms.price_evidence,terms.reconciliation,terms.retention_evidence].every(hex),'unverified_terms');
  }
  const delivery=x.purpose==='delivery';
  const current=jsonFile(path.join(dir,delivery?'active-'+policy+'.json':'active.json'));
  requireThat(equal(current,{policy,generation:x.generation,suite:x.suite}) &&
    (delivery || sha(read(path.join(dir,'black-box.rs')))===x.suite),'revoked');
  const scope=jsonFile(path.join(dir,'scope.json'));
  requireThat(sha('clade/scope/v2\n'+encode(scope))===record.scope_digest && equal(scope.model_permit,p)
    && scope.mode==='local' && equal(scope.base,x.base) && scope.model_policy_ref===policy
    && (delivery ? scope.processors_digest===x.suite && scope.editor.snapshot
      && scope.editor.snapshot.source_ref && scope.ranges.read.length>0
      && scope.data_policy?.inference_outbound===true && scope.data_policy.class===p.data_class
      && scope.editor.writes.every(w=>scope.ranges.read.includes(w.path)||equal(w.ops,['add']))
      && scope.optional.every(s=>s.source.kind!=='code'||scope.ranges.read.includes(s.source.path))
      : equal(scope.ranges.read,['src/lib.rs','src/normalize.rs','src/types.rs'])
    && equal(scope.ranges.compile,['Cargo.lock','Cargo.toml','src/lib.rs','src/normalize.rs','src/types.rs','tests/protected.rs'])
    && equal(scope.editor.writes,[{ops:['modify'],path:'src/lib.rs'},{ops:['add'],path:'src/normalize.rs'}])
    && scope.optional.filter(s=>s.source.kind==='section').length===1
    && scope.optional.every(s=>s.source.kind==='section'||s.source.kind==='code'&&['src/types.rs','src/lib.rs'].includes(s.source.path))
    ) && scope.mandatory.every(s=>['rules','document','contract'].includes(s.source)
       || delivery&&s.source==='baseline'&&scope.ranges.read.includes(s.path)),'invalid_disclosure');
  const roles=new Set();
  for (const role of ['B1','B2']) {
    const pub=read(path.join(dir,role+'.pub'),32);
    requireThat(pub.length===32 && (!delivery||pub.toString('hex')===x.authority[role.toLowerCase()]) && pub.toString('hex')!==x.reviewer && !roles.has(sha(pub)) && /^[0-9a-f]{128}$/.test(record[role]),'unauthorized');
    roles.add(sha(pub));
    const key=crypto.createPublicKey({format:'jwk',key:{kty:'OKP',crv:'Ed25519',x:pub.toString('base64url')}});
    requireThat(crypto.verify(null,message(role,record),key,Buffer.from(record[role],'hex')),'unauthorized');
  }
  const key=read(path.join(dir,'proxy-'+policy+'.key'),128);
  requireThat(key.length>=32 && sha(key)===x.proxy_key);
  return {record,x,key,policy,scope};
}
module.exports={encode,requireThat,sha,hex,id,nat,positive,canonical,equal,permitId,read,privateFile,jsonFile,tag,charge,hold,checkPolicy,message,approve};
