// Prepare a disposable, offline Docker peer. The executor image is streamed
// as bytes: Windows PowerShell 5 pipelines are not binary safe.
const assert = require('node:assert/strict');
const {execFileSync,spawn} = require('node:child_process');
const {pipeline} = require('node:stream/promises');
const {once} = require('node:events');
const {resolve} = require('node:path');

const [project,id,agent,check,...processors]=process.argv.slice(2);
assert.ok(processors.length===0 || processors.length===2);
for(const key of processors)assert.match(key,/^sha256:[a-f0-9]{64}$/);
const endpoint=process.env.CLADE_DOCKER_ENDPOINT;
assert.match(endpoint,/^(npipe:\/\/\/\/\.\/pipe\/|unix:\/\/\/)/);
assert.match(project,/^clade-pg-[0-9a-f]{32}$/);
assert.match(id,/^[0-9a-f]{64}$/);
const env=Object.fromEntries(Object.entries(process.env).filter(([k])=>!/^CLADE_/i.test(k)));
const options={env,windowsHide:true,timeout:90000};
const host=['--host',endpoint];
const docker=(...args)=>execFileSync('docker',[...host,...args],{...options,encoding:'utf8'}).trim();
const user=['--user','1000:2375','--env','HOME=/tmp'];
const image='clade-executor:0.180.0';

async function importImage(source) {
  const save=spawn('docker',[...host,'image','save',source],{...options,stdio:['ignore','pipe','inherit']});
  const load=spawn('docker',[...host,'exec','-i',...user,id,'docker','load'],{...options,stdio:['pipe','inherit','inherit']});
  try {
    const [saved,loaded]=await Promise.all([once(save,'close'),once(load,'close'),pipeline(save.stdout,load.stdin)]);
    assert.equal(saved[0],0);
    assert.equal(loaded[0],0);
  }finally {
    if(save.exitCode===null)save.kill();
    if(load.exitCode===null)load.kill();
  }
}

async function prepare() {
  const [container]=JSON.parse(docker('inspect','--type','container',id));
  const labels=container.Config.Labels;
  assert.equal(labels['com.docker.compose.project'],project);
  assert.equal(labels['com.docker.compose.service'],'peer');
  assert.equal(container.Image,docker('image','inspect',`clade-m4-peer:${project}`,'--format','{{.Id}}'));
  assert.equal(container.HostConfig.NetworkMode,'none');
  assert.equal(Object.keys(container.NetworkSettings.Ports||{}).length,0);
  // Kiri can omit CgroupnsMode from inspect. Check the actual namespace
  // root as well: PID 1 must see only its root or dind's init subgroup.
  const mode=container.HostConfig.CgroupnsMode;
  if(mode!==undefined)assert.equal(mode,'private');
  const group=docker('exec',id,'cat','/proc/1/cgroup');
  console.log('Peer boundary',JSON.stringify({mode,group:group.replace(/[a-f0-9]{12,}/g,'<id>')}));
  assert.match(group,/^0::\/(?:init)?$/);
  assert.equal(container.HostConfig.Privileged,true);
  assert.equal(container.Mounts.length,1);
  assert.ok(container.Config.Entrypoint.includes('--host=unix:///var/run/docker.sock'));
  assert.ok(!container.Config.Entrypoint.some(s=>s.includes('tcp://')));
  for(const mount of container.Mounts) {
    assert.equal(mount.Name,project+'_peer-data');
    assert.equal(mount.Type,'volume');
    assert.equal(mount.Destination,'/var/lib/docker');
  }
  const agentPath='/app/target/debug/clade-agentd';
  for(const [source,target] of [[agent,agentPath],[check,'/app/check'],
    ['fixtures/m5-5/reader-cap.json','/app/reader-cap.json'],
    ['fixtures/m5-5/editor-cap.json','/app/editor-cap.json'],
    ['tests/browser/candidate-repo.cjs','/app/tests/browser/candidate-repo.cjs'],
    ['tests/browser/peer.cjs','/app/tests/browser/peer.cjs'],
    ['fixtures/m4/formatter.json','/app/fixtures/m4/formatter.json']]) {
    docker('cp',resolve(source),`${id}:${target}`);
  }
  docker('exec',id,'chmod','755',agentPath,'/app/check');
  await importImage(image);
  if(processors.length){
    docker('cp',resolve('fixtures/m5-5/processors/cap.json'),id+':/app/processor-cap.json');
    docker('exec',id,'mkdir','-p','/app/fixtures/m5-5/processors');
    docker('cp',resolve('fixtures/m5-5/processors/catalog.json'),id+':/app/fixtures/m5-5/processors/catalog.json');
  }
  for(const digest of [process.env.CLADE_MODEL_IMAGE, process.env.CLADE_TEST_IMAGE,...processors.map(k=>k.slice(7))]) {
    assert.match(digest,/^[a-f0-9]{64}$/);
    const key='sha256:'+digest;
    await importImage(key);
    assert.equal(docker('exec',...user,id,'docker','image','inspect',key,'--format','{{.Id}}'),key);
  }
  const key=['image','inspect',image,'--format','{{.Id}}'];
  assert.equal(docker('exec',...user,id,'docker',...key),process.env.CLADE_M4_EXECUTOR_ID);
  assert.equal(docker(...key),process.env.CLADE_M4_EXECUTOR_ID);
  const report=docker('exec',...user,'--env','CLADE_DOCKER_ENDPOINT=unix:///var/run/docker.sock',id,
    '/app/check','--exact','container::tests::read_only_and_late_cleanup','--ignored','--nocapture');
  assert.match(report,/test result: ok\. 1 passed; 0 failed;/);
  console.log('PASS: isolated Linux peer, executor image identity, T07/T16 on inner engine');
}
prepare().catch(error=>{console.error(`M4 Docker peer setup failed: ${error.code||error.name} at ${error.stack?.match(/docker-peer\.cjs:\d+/)?.[0]}`);process.exitCode=1;});
