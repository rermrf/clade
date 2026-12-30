// Seed actual signed M3 cards in the temporary integration database.
const {chromium}=require('playwright-core');
const assert=require('node:assert/strict');
const {enroll,authorize,post,fixture,write,publish,source}=require('./review.cjs');
async function seed(url,base,head,names) {
  const env=Object.fromEntries(Object.entries(process.env).filter(([key])=>!key.startsWith('CLADE_')));
  const browser=await chromium.launch({channel:'chrome',headless:true,env});
  try {
    const roles=[];
    for(const role of ['safety','simplicity','source','approver'])roles.push(await enroll(browser,url,role,role));
    publish(0,source);
    write(fixture('m1/idea'));write(fixture('m1/design'));
    for(const name of names) {
      const plan=fixture('m1/plan');plan.request_id='plan-'+name;plan.command.id=name;
      write(plan);
      const card=fixture('m3/propose');card.request_id='card-'+name;card.command.plan.id=name;
      Object.assign(card.command.target,{base,head,path:'src/tasks/sample.json'});
      write(card);
      async function sign(p,action){const result=await post(p,await authorize(p,action,name));assert.ok(result.node,result.error);}
      await Promise.all(roles.slice(0,3).map(p=>sign(p,{action:'report',findings:[]})));
      await sign(roles[3],{action:'approve'});
      const start=fixture('m3/start');start.request_id='start-'+name;
      Object.assign(start.command,{run:name,base,path:card.command.target.path,plan:card.command.plan});
      start.command.approval.head=head;
      assert.equal(write(start).status,'ready');
    }
  } finally { await browser.close(); }
}
module.exports={seed};
if(require.main===module) {
  const [url,base,head]=process.argv.slice(2);
  seed(url,base,head,['race','format','codex','control','expiry','revoke','stall','revision'])
    .catch(err=>{console.error(err);process.exitCode=1;});
}
