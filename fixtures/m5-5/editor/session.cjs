// Local structured-output transport fixture. No repository or tool access.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const req=JSON.parse(fs.readFileSync(0,'utf8'));
assert.equal(req.method,'turn/start');
assert.equal(process.getuid(),1000);
assert.deepEqual(fs.readdirSync('/work'),[]);
assert.ok(!fs.existsSync('/var/run/docker.sock'));
assert.ok(!Object.keys(process.env).some(k=>/^(CLADE_|OPENAI_|CODEX_)/.test(k)));
const prompt=req.params.input[0].text;
assert.ok(prompt.includes('module.exports = () => false;') && prompt.includes('src/catalog/search.test.cjs'));
assert.ok(!prompt.includes('UNREAD-CONTENT'));
const search="module.exports = (title, term) => title === term;\n";
const test=`const assert=require('node:assert/strict');
const fs=require('node:fs');
const search=require('./search.cjs');
assert.equal(search('Title','Title'),true);
assert.equal(search('Title','Ti'),false);
assert.equal(process.getuid(),1000);
assert.deepEqual(Object.keys(require('node:os').networkInterfaces()),['lo']);
for(const file of ['/work/.git','/var/run/docker.sock','/work/private.md','/work/go.sum'])assert.ok(!fs.existsSync(file));
for(const file of ['/work/src/catalog/search.cjs','/work/.hidden','/work/other'])assert.throws(()=>fs.writeFileSync(file,'bad'));
assert.ok(!Object.keys(process.env).some(k=>/^(CLADE_|OPENAI_|CODEX_)/.test(k)));
`;
// Hold the process long enough to exercise host-loss cleanup.
setTimeout(()=>process.stdout.write(JSON.stringify({test:'node-test-v1',edits:[
  {path:'src/catalog/search.cjs',text:search},
  {path:'src/catalog/search.test.cjs',text:test}
]})),2500);
