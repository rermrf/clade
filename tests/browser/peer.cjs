// Test-only peer. The coordinator cannot supply paths, executable names or shell code.
const {execFileSync, spawn} = require('node:child_process');
const {randomBytes, createHash} = require('node:crypto');
const fs = require('node:fs');
const http = require('node:http');
const os = require('node:os');
const path = require('node:path');
const {createInterface} = require('node:readline');
const {once} = require('node:events');
const assert = require('node:assert/strict');

const capability = require('../../fixtures/m4/formatter.json');
const guest=process.argv[2]==='--docker-guest';
const checkEngine=guest || process.argv[2]==='--docker-host';
const exe = process.platform === 'win32' ? 'clade-agentd.exe' : 'clade-agentd';
const agent = process.env.CLADE_TEST_AGENT || path.resolve(__dirname, '../../target/debug', exe);
const clean = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(CLADE_|GIT_)/i.test(k)));
const token = randomBytes(32).toString('hex'); // local relay only, never a coordinator credential
const send = frame => {
  if(process.stdout.writable) process.stdout.write(JSON.stringify(frame) + '\n');
};
const hash = text => createHash('sha256').update(text).digest('hex');
const options = {encoding:'utf8', windowsHide:true, timeout:15000, stdio:['ignore','pipe','pipe']};

function repository(dir) {
  const date = '2001-01-01T00:00:00Z';
  const config=path.join(dir,'empty.gitconfig');
  fs.writeFileSync(config,'',{flag:'wx'});
  const env = {...clean, GIT_CONFIG_NOSYSTEM:'1', GIT_CONFIG_GLOBAL:config,
    GIT_AUTHOR_DATE:date, GIT_COMMITTER_DATE:date, GIT_TERMINAL_PROMPT:'0'};
  const git = (cwd,...args) => execFileSync('git', ['-c','core.hooksPath=/dev/null',
    '-c','core.autocrlf=false','-c','user.name=Fixture','-c','user.email=m4@example.invalid',
    ...args], {...options,env,cwd}).trim();
  const source=path.join(dir,'origin');
  const repo=path.join(dir,'clone');
  const root=path.join(dir,'trees');
  fs.mkdirSync(root);
  git(dir,'init','--object-format=sha1','--initial-branch=fixture','origin');
  const file='src/tasks/sample.json';
  fs.mkdirSync(path.join(source,'src/tasks'),{recursive:true});
  function commit(text) {
    fs.writeFileSync(path.join(source,file),text);
    git(source,'add',file);
    git(source,'commit','-qm','fixture');
    return git(source,'rev-parse','HEAD');
  }
  const base=commit('{}');
  const head=commit('{"n":1}');
  git(dir,'clone','--no-local','origin','clone');
  assert.equal(git(repo,'rev-parse','HEAD'),head);
  return {base,head,repo,root,file};
}

async function main() {
  const endpoint=process.env.CLADE_DOCKER_ENDPOINT || execFileSync('docker',['context','inspect','--format','{{.Endpoints.docker.Host}}'],{...options,env:clean}).trim();
  if(!/^(npipe:\/\/\/\/\.\/pipe\/|unix:\/\/\/)/.test(endpoint)) throw Error('not local');
  const docker=(...args)=>execFileSync('docker',['--host',endpoint,...args],{...options,env:clean}).trim();
  const engine=checkEngine ? docker('info','--format','{{.ID}}') : undefined;
  if(checkEngine && (!engine || engine==='<no value>')) throw Error('missing engine identity');
  const parent=fs.realpathSync(os.tmpdir());
  const dir=fs.mkdtempSync(path.join(parent,'clade-handoff-'));
  const owner=fs.statSync(dir);
  const replies=new Map();
  let serial=0, running, timer, instance, cleanupError, checkedImage, editor, pendingTree;
  const lines=createInterface({input:process.stdin,crlfDelay:Infinity});
  process.stdout.on('error',()=>lines.close());
  const server=http.createServer(async (req,res)=>{
    if(req.method!=='POST' || req.url!=='/device' || req.headers.authorization!==`Bearer ${token}`) {
      res.writeHead(403).end();return;
    }
    try {
      let body='';
      req.setEncoding('utf8');
      for await(const part of req){body+=part;if(body.length>(editor?.codex?32768:16384))throw Error('size');}
      const request=JSON.parse(body);
      const seq=++serial;
      replies.set(seq,res);
      // A slow control link can outlive one of agentd's HTTP attempts.
      // Retain the sequence until its reply arrives, not the dead socket.
      res.once('close',()=>{if(replies.has(seq))replies.set(seq,null);});
      let image;
      if(checkEngine && instance && request.command?.change?.kind==='heartbeat') {
        if(checkedImage?.instance!==instance) {
          const id=docker('ps','--quiet','--no-trunc','--filter',`label=clade.instance=${instance}`);
          assert.match(id,/^[a-f0-9]{64}$/);
          const digest=docker('inspect','--type','container','--format','{{.Image}}',id);
          assert.match(digest,/^sha256:[0-9a-f]{64}$/);
          checkedImage={instance,digest};
        }
        image=checkedImage.digest;
      }
      // The runner renews again after starting each isolated candidate container.
      let live;
      if(checkEngine && editor && instance && request.command?.op==='heartbeat'){
        const id=docker('ps','--quiet','--no-trunc','--filter','label=clade.instance='+instance);
        if(id){
          assert.match(id,/^[0-9a-f]{64}$/);
          const [item]=JSON.parse(docker('inspect','--type','container',id));
          assert.equal(item.Id,id);assert.equal(item.State.Running,true);
          assert.equal(item.Config.Labels['clade.instance'],instance);
          assert.equal(item.Config.Labels['clade.owner'],'candidate-v1');
          assert.equal(item.HostConfig.NetworkMode,'none');
          assert.equal(item.HostConfig.Privileged,false);
          assert.equal(item.HostConfig.ReadonlyRootfs,true);
          assert.equal(item.Config.User,'1000:1000');
          assert.ok(item.HostConfig.CapDrop.some(cap=>cap.toUpperCase()==='ALL'));
          assert.ok(item.Mounts.every(m=>(m.Type==='bind' && m.Destination==='/work' && !m.RW) ||
            (m.Type==='tmpfs' && m.Destination==='/tmp')));
          live={instance,id,image:item.Image};
          if(editor.codex)live.checkout=item.Mounts.some(m=>m.Type==='bind');
        }
      }
      send({kind:'request',seq,request,image,live});
    }catch{res.writeHead(400).end();}
  });
  try {
    const {base,head,repo,root,file}=repository(dir);
    server.listen(0,'127.0.0.1');
    await once(server,'listening');
    const cap=path.join(dir,'capability.json');
    fs.writeFileSync(cap,JSON.stringify(capability));
    send({kind:'ready',version:1,base,head,host:hash(os.hostname().toLowerCase()),copy:hash(repo),
      engine:checkEngine?hash(engine):undefined,platform:process.platform});
    timer=setTimeout(()=>lines.close(),150000);
    const commands=lines[Symbol.asyncIterator]();
    for await(const line of commands) {
      const msg=JSON.parse(line);
      if(msg.kind==='reply') {
        if(!replies.has(msg.seq))throw Error('orphan reply');
        const res=replies.get(msg.seq);
        replies.delete(msg.seq);
        if(msg.confirmDrop){
          if(!msg.drop || !res || res.destroyed || !res.socket || res.socket.destroyed || res.writableEnded)throw Error('response already lost');
          res.destroy();
          assert.ok(res.destroyed);
          send({kind:'dropped',seq:msg.seq});
          continue;
        }
        if(!res)continue;
        const id=msg.body?.result?.fence?.instance;
        if(typeof id==='string' && /^[0-9a-f-]{36}$/.test(id))instance=id;
        if(editor && msg.body?.result?.kind==='leased')pendingTree=instance;
        if(msg.drop)res.destroy();
        else res.writeHead(msg.status,{'content-type':'application/json'}).end(JSON.stringify(msg.body));
      }else if((msg.kind==='once'||(['context','edit'].includes(msg.kind) && checkEngine)) && !running) {
        if(msg.kind==='once')docker('image','inspect','--format','{{.Id}}','clade-executor:0.180.0');
        const childEnv=msg.kind==='edit'?Object.fromEntries(Object.entries(clean).filter(([key])=>
          /^(PATH|WINDIR|SYSTEMROOT|TEMP|TMP|PATHEXT)$/i.test(key))):clean;
        const env={...childEnv,CLADE_DEVICE_PORT:String(server.address().port),CLADE_DEVICE_TOKEN:token,
          CLADE_DEVICE_REPO:repo,CLADE_DEVICE_ROOT:root,CLADE_DOCKER_ENDPOINT:endpoint};
        const context=msg.kind==='context';
        const args=context ? ['context',guest?'/app/reader-cap.json':'fixtures/m5-5/reader-cap.json'] : ['once',cap];
        if(msg.kind==='edit') {
          // Only a fixed native format may opt this peer into device.v3.
          const native=msg.native;
          if(native!==undefined)assert.ok(native==='sha1'||native==='sha256');
          const processed=msg.processors!==undefined;
          if(processed)assert.match(msg.processors,/^[a-f0-9]{64}$/);
          editor ??= require('./candidate-repo.cjs').repo(dir,'editor',native,processed);
          assert.equal(!!editor.processed,processed);
          assert.equal(editor.native,native);
          if(native)args[0]='native-once';
          env.CLADE_DEVICE_REPO=editor.cwd;
          for (const key of ['model_image','test_image']) {
            assert.match(msg[key],/^[a-f0-9]{64}$/);
            const id='sha256:'+msg[key];
            assert.equal(docker('image','inspect',id,'--format','{{.Id}}'),id);
          }
          env.CLADE_MODEL_IMAGE=msg.model_image;env.CLADE_TEST_IMAGE=msg.test_image;
          args[1]=guest?'/app/editor-cap.json':'fixtures/m5-5/editor-cap.json';
          if(processed){
            args[0]='processed-once';
            if(msg.agent){
              assert.equal(native,'sha1');
              assert.match(msg.agent.permit,/^[a-f0-9]{64}$/);
              assert.match(msg.agent.key,/^[a-f0-9]{64}$/);
              if(msg.agent.adapter){
                assert.equal(msg.agent.adapter,'clade.agent.v2');
                env.CLADE_AGENT_ADAPTER=msg.agent.adapter;
                editor.codex=true;
              }
              env.CLADE_MODEL_PERMIT=msg.agent.permit;
              env.CLADE_MODEL_RECEIPT_KEY=msg.agent.key;
              args[0]='agent-once';
            }
            args[1]=guest?'/app/processor-cap.json':'fixtures/m5-5/processors/cap.json';
            env.CLADE_PROCESSORS_DIGEST=msg.processors;
            env.CLADE_SOURCE_REQUESTS=JSON.stringify([{index:0,offset:0,limit:7}]);
          }
        }
        // Hold both fully prepared test peers before starting their HTTP clocks.
        if(msg.kind==='edit'&&editor.codex&&msg.barrier===true){
          send({kind:'prepared'});
          const start=await commands.next();
          assert.ok(!start.done);
          assert.deepEqual(JSON.parse(start.value),{kind:'start-codex'});
        }
        const child=running=spawn(agent,args,{env:context?{...clean,CLADE_DEVICE_PORT:env.CLADE_DEVICE_PORT,CLADE_DEVICE_TOKEN:token}:env,windowsHide:true,stdio:['ignore','pipe','pipe']});
        let stdout='',stderr='';
        child.stdout.on('data',buf=>{stdout+=buf;});
        child.stderr.on('data',buf=>{stderr+=buf;});
        child.on('error',()=>lines.close());
        child.once('close',code=>{
          running=undefined;
          let result;
          try{result=JSON.parse(code===0?stdout:stderr.trim().split('\n').at(-1));}
          catch{result={error:'agent_failed'};}
          if(code!==0 && result.error!=='transport_error') {
            cleanupError ??= ['docker_failed','docker_timeout','docker_unavailable'].includes(result.error)
              ? result.error : 'agent_failed';
          }
          send({kind:'exit',code,result});
        });
      }else if(msg.kind==='candidate-tree' && editor && !running) {
        assert.equal(pendingTree,instance);
        const {repo:baseline,paths,rustPaths}=require('./candidate-repo.cjs');
        const listing=fs.readdirSync(root);
        const snap=path.join(root,instance);
        let proof,testContainer;
        if(editor.processed){
          const log=listing.find(f=>/^test-[a-f0-9]{64}\.log$/.test(f));
          assert.ok(log);assert.deepEqual(listing.sort(),[instance,log].sort());
          const raw=fs.readFileSync(path.join(root,log)),data=raw.toString('utf8');
          proof={log_ref:log.slice(5,-4),log_sha256:hash(raw)};
          const header=JSON.parse(data.split('\n')[0]);
          testContainer=header.container;
          assert.equal(header.instance,instance);assert.equal(header.exit,0);
          assert.equal(header.processor.recipe,'rust_workspace');assert.ok(data.includes('suite::test_entry'));
          assert.deepEqual(fs.readdirSync(snap).sort(),['Cargo.lock','Cargo.toml','src']);
        }else{
          assert.deepEqual(listing,[instance]);assert.deepEqual(fs.readdirSync(snap),['src']);
        }
        assert.deepEqual(fs.readdirSync(path.join(snap,'src')),['catalog']);
        const edits=editor.processed?rustPaths:paths;
        const contents=editor.processed?['lib.rs','search.rs','suite.rs','test.rs']:paths.map(p=>path.basename(p));
        assert.deepEqual(fs.readdirSync(path.join(snap,'src/catalog')).sort(),contents);
        const copy=baseline(dir,'independent',editor.native,editor.processed);
        assert.equal(copy.base,editor.base);
        assert.equal(copy.initial,editor.initial);
        for(const file of edits)fs.copyFileSync(path.join(snap,file),path.join(copy.cwd,file));
        assert.equal(editor.tree(),editor.initial);
        assert.equal(docker('ps','-aq','--filter','label=clade.instance='+instance),'');
        const tree=copy.tree();
        send({kind:'candidate-tree',base:editor.base,initial:editor.initial,tree,instance,format:editor.native,proof,testContainer});
      }else if(msg.kind==='verified' && editor && !running && pendingTree && msg.instance===pendingTree) {
        pendingTree=undefined;
        send({kind:'verified',instance});
      }else if(msg.kind==='inspect' && !running) {
        const [id,...rest]=fs.readdirSync(root);
        if(rest.length || !/^[0-9a-f-]{36}$/.test(id))throw Error('unexpected worktrees');
        const original=fs.readFileSync(path.join(repo,file),'utf8');
        const edited=fs.readFileSync(path.join(root,id,file),'utf8');
        send({kind:'tree',id,original:hash(original),edited:hash(edited)});
      }else if(msg.kind==='stop') {
        return;
      }else throw Error('protocol');
    }
    throw Error('peer disconnected');
  }finally{
    clearTimeout(timer);
    lines.close();server.close();server.closeAllConnections();
    // Disconnect the relay first so agentd can catch lease loss and close
    // its own immutable Docker ID. Never infer a removal target from a PID.
    const interrupted=!!running;
    if(running) {
      const child=running;
      const stop=setTimeout(()=>{
        if(running===child) {
          cleanupError='shutdown_timeout';
          child.kill();
        }
      },35000);
      try {await new Promise(resolve=>child.once('close',resolve));} finally {clearTimeout(stop);}
    }
    if(pendingTree)cleanupError ??= 'candidate_unverified';
    if(interrupted || cleanupError) {
      const location=guest?'disposable=compose-peer':`retained=${path.basename(dir)}`;
      console.error(`M4 cleanup unconfirmed: instance=${instance || 'unassigned'}, ${location}, reason=${cleanupError || 'disconnected'}`);
      process.exitCode=1;
    } else {
      const resolved=fs.realpathSync(dir);
      const actual=fs.lstatSync(dir);
      if(resolved!==dir || path.dirname(resolved)!==parent || actual.isSymbolicLink() ||
         actual.ino!==owner.ino || actual.dev!==owner.dev) throw Error('test directory changed');
      fs.rmSync(resolved,{recursive:true,maxRetries:3});
    }
  }
}
main().catch(error=>{
  const location=error.stack?.match(/peer\.cjs:\d+:\d+/)?.[0] || 'startup';
  console.error(`M4 peer failed at ${location} (${error.code || error.name}, ${error.status ?? 'no exit code'})`);
  process.exitCode=1;
});
