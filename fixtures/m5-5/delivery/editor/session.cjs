// Two controlled candidate inputs. No credential, network or production use.
const assert=require('node:assert/strict'),fs=require('node:fs');
const prompt=JSON.parse(fs.readFileSync(0,'utf8')).params.input[0].text;
assert.equal(process.getuid(),1000);
assert.deepEqual(fs.readdirSync('/work'),[]);
assert.ok(!prompt.includes('UNREAD-CONTENT'));
const second=prompt.includes('title === term');
const code=second?'module.exports = (title, term) => typeof title === "string" && title === term;\n':'module.exports = (title, term) => title === term;\n';
const tests="const assert=require('node:assert/strict');const f=require('./search.cjs');assert.equal(f('x','x'),true);\n"+(second?"assert.equal(f(null,null),false);\n":"");
const sample=fs.readFileSync('/opt/clade/sample','utf8');
const content=[code,tests];
if(sample!=='none'){
  const parts=Object.entries(require('./sources.cjs')(sample));
  for(let i=0;i<2;i++)content[i]+='module.exports.inputs='+JSON.stringify(parts.filter((_,n)=>n%2===i))+';\n';
}
process.stdout.write(JSON.stringify({test:'node-test-v1',edits:[{path:'src/catalog/search.cjs',text:content[0]},{path:'src/catalog/search.test.cjs',text:content[1]}]}));
