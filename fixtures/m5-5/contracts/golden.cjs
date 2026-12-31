// Independent wire oracle for fixed test vectors. Not a runtime registry.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const {createHash} = require('node:crypto');
const hash = data => createHash('sha256').update(data).digest('hex');
function encode(v) {
  if (typeof v==='string') return '"'+v.replace(/["\\\x00-\x1f]/g, c =>
    c==='"'||c==='\\' ? '\\'+c : '\\u'+c.charCodeAt(0).toString(16).padStart(4,'0'))+'"';
  if (Array.isArray(v)) return '['+v.map(encode).join(',')+']';
  if (v && typeof v==='object') {
    const keys=Object.keys(v).sort((a,b)=>Buffer.compare(Buffer.from(a),Buffer.from(b)));
    return '{'+keys.map(k=>encode(k)+':'+encode(v[k])).join(',')+'}';
  }
  assert.ok(typeof v==='boolean'||(Number.isSafeInteger(v)&&!Object.is(v,-0)));
  return String(v);
}
const bytes=(kind,v)=>'clade/'+kind+'/v1\n'+encode(v);
function ref(record){const {body,origin,...identity}=record;return {...identity,digest:hash(bytes(identity.kind,record))};}
const desc=id=>({id,version:1,digest:hash(id)});
const doc=id=>({id,revision:1});
function revision(kind,id) {
  const {payload:{id:unused,...payload}}=require('../'+kind+'.json');
  return {doc:doc(id),generation:1,content_digest:hash(bytes('revision',{kind:'project_'+kind+'_v1',...payload}))};
}
function fixture(name,tool,file,lock,scope,rules) {
  const id='local-books',workspace='library';
  const record=(kind,body)=>({kind,schema:1,workspace,repo_id:id,id:kind,rev:1,origin:'fixture',body});
  const checks=rules.map(([key,kind,value,matcher='equal_v1'])=>({stages:['stage'],rule:{
    check:desc(key), inputs:[scope],expected:{kind,value},matcher_ref:matcher,result_schema_ref:kind+'_v1',
    verifier_policy_ref:'protected',log_policy:'retained',timeout_ms:1000,
  }}));
  const handler=desc('validate-'+tool);
  const selected={repository:'catalog',project_root:'.',target_branch:'main',targets:[{id:'linux',platform:'linux-amd64',output_kind:tool}],
    read_rules:['src/catalog/**'],write_rules:[{path:'src/catalog/'+file,ops:['modify']}],
    toolchain:{image_digest:hash('image-'+tool),tools:[desc(tool)],lock_inputs:[{path:lock,sha256:hash(lock)}]},
    handlers:[{stage:'stage',...handler,parameter_schema:'fixed',params:['offline']}],required_checks:checks.map(c=>c.rule.check.id),
    environments:[{logical:'preview',controlled_target:'sandbox',handler_ref:handler}],data_class:'internal',
    budgets:{seconds:60,attempts:2,files:4,bytes:65536}};
  const allowed=structuredClone(selected);allowed.budgets.seconds=120;allowed.write_rules[0].ops.unshift('add');
  const registry=record('registry',{enabled:true,allowed,checks,issuer:'isolated-checker',verifier_digest:hash('checker')});
  const profile=record('profile',{policy_ref:ref(registry),...selected});
  const tasks=[{id:'search',depends_on:[],source:doc('I')}];
  const criteria=checks.map(({rule,stages})=>({id:rule.check.id,task:'search',source:doc('D'),required:true,stages,...rule}));
  const acceptance=record('acceptance',{profile:ref(profile),requirement:revision('idea','I'),design:revision('design','D'),
    tasks,criteria,platform_gates:selected.required_checks,target_id:'linux'});
  return {name,registry,profile,acceptance,ref:ref(acceptance)};
}
const vectors=[
  ...['current_page','all_filtered'].map(range=>fixture('csv-'+range,'csv-v1','export.json','inputs.lock',range,
    [['A1','exit',0],['A2','exit',0],['SMOKE','exit',0]])),
  fixture('go','go','search.go','go.sum','http',[['fields','members',['author','title']],['status','count',200]]),
  fixture('typescript','typescript','search.ts','package-lock.json','static',[
    ['assets','count',2,'at_least_v1'],['route','text','目录\r\n"在线"\\😀'],['types','exit',0],['warnings','count',0,'at_most_v1']]),
];
const special={'😀':'\\\t\r\n"','\uE000':'e\u0301',a:1,order:[true,false,-3]};
const data={vectors,special,canonical:bytes('golden',special),digest:hash(bytes('golden',special))};
const file=path.join(__dirname,'vectors.json');
if(process.argv[2]==='--generate')fs.writeFileSync(file,JSON.stringify(data,null,2)+'\n',{flag:'wx'});
assert.deepEqual(JSON.parse(fs.readFileSync(file,'utf8')),data);
for(const v of [null,-0,0.5,Number.MAX_SAFE_INTEGER+1])assert.throws(()=>encode(v));
// Use the TypeScript vector to check actual wire bytes independently of Rust.
const v=vectors[3];
const statement={kind:'evidence',schema:1,workspace:'library',repo_id:'local-books',id:'run-1',rev:1,origin:'fixture',body:{
  subject:{order:'work',binding:{design:doc('D'),generation:1,plan:{id:'P',revision:2}},profile:ref(v.profile),spec:ref(v.acceptance),
    policy_rev:1,policy_digest:ref(v.registry).digest,access_epoch:0,base:{algorithm:'sha1',value:'a'.repeat(40)},repo_id:'local-books',plan_digest:'1'.repeat(64)},
  stage:'stage',change_ref:'2'.repeat(64),subject_facts:'3'.repeat(64),environment:'preview',invocation_id:'run-1',attempt:1,
  materials:['4'.repeat(64)],previous_evidence:['5'.repeat(64)],issuer:{principal:'isolated-checker',registry_rev:1,verifier_digest:hash('checker')},
  started_ms:1000,finished_ms:3000,valid_until_ms:5000,results:v.acceptance.body.criteria.map(c=>({
    criterion_id:c.id,check_ref:c.check,result_schema_ref:c.result_schema_ref,actual:c.expected,exit:0,verdict:'pass',
    log_ref:'run-log',log_sha256:'9'.repeat(64),elapsed_ms:500})),
}};
const signed=bytes('evidence',statement);
const sealed=bytes('evidence',{...statement,body:{...statement.body,attestation_ref:'attested'}});
const evidence={signed,sealed,statement_digest:hash(signed),record_digest:hash(sealed)};
const sample=path.join(__dirname,'evidence.json');
if(process.argv[2]==='--generate-evidence')fs.writeFileSync(sample,JSON.stringify(evidence,null,2)+'\n',{flag:'wx'});
assert.deepEqual(JSON.parse(fs.readFileSync(sample,'utf8')),evidence);
console.log('PASS: CSV x2, Go, TypeScript, canonical UTF-8, statement and record digests');
