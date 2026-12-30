// The application under test is a declarative CSV exporter. Never evaluate
// candidate code or inherit provider credentials in the checking process.
const fs=require('node:fs');
const assert=require('node:assert/strict');
const [file,what,scope]=process.argv.slice(2);
// Do not include candidate content or process paths in retained diagnostics.
process.on('uncaughtException',()=>{console.error(what+': check failed');process.exitCode=1;});
const cfg=JSON.parse(fs.readFileSync(file,'utf8'));
const input=[{page:1,title:'alpha',status:'open',note:'private'},
  {page:1,title:'hidden',status:'closed',note:'private'},
  {page:2,title:'beta',status:'open',note:'private'}];
const rows=input.filter(r=>r.status===cfg.filter && (cfg.all || r.page===1));
const csv=[cfg.columns,...rows.map(r=>cfg.columns.map(k=>r[k]))].map(r=>r.join(',')).join('\n');
if(what==='smoke') assert.ok(csv.length && fs.existsSync(file+'.ready'));
if(what==='a1' || what==='build') assert.equal(csv,'title,status\nalpha,open'+(scope==='all_filtered'?'\nbeta,open':''));
if(what==='a2' || what==='build') {
  assert.deepEqual(cfg.columns,['title','status']);
  assert.ok(!csv.includes('private'));
}
