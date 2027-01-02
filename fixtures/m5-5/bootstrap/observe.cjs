'use strict'
// Independent observer. No implementation, patches, shell or model endpoint.
const {createHash, randomUUID} = require('node:crypto')
const {spawnSync} = require('node:child_process')
const {resolve} = require('node:path')
const task = require('./task.json')
const root = resolve(__dirname, '../../..')
const hash = bytes => createHash('sha256').update(bytes).digest('hex')
function check(ok, code) { if (!ok) throw new Error(code) }
const clean = Object.fromEntries(['PATH','SystemRoot','TEMP','TMP','WINDIR','PATHEXT']
  .filter(k=>process.env[k]).map(k=>[k,process.env[k]]))
const env = {...clean, GIT_CONFIG_NOSYSTEM:'1',GIT_CONFIG_GLOBAL:process.platform==='win32'?'NUL':'/dev/null',
  GIT_NO_LAZY_FETCH:'1',GIT_ALLOW_PROTOCOL:'',GIT_TERMINAL_PROMPT:'0', DOCKER_CONTEXT:process.env.DOCKER_CONTEXT || 'default'}
function run(program,args,{timeout=15000,input,allowFailure=false,maxBuffer=8*1024*1024}={}) {
  const r = spawnSync(program,args,{cwd:root,env,timeout,input,maxBuffer,windowsHide:true})
  if(r.error || r.signal || (!allowFailure && r.status!==0)){
    const error=String(r.stderr || '')
    const kind=['No space left on device','error: could not compile','error: failed to run','executable file not found',
      'Permission denied','not running','error: linking','failed to parse','invalid value'].find(s=>error.includes(s))
    console.error('process stopped',program,r.status,r.error?.code||'',kind||'unclassified')
  }
  check(!r.error && !r.signal && Number.isInteger(r.status) && (allowFailure || r.status===0),
    program+' '+args[0]+' failed or exceeded bound (exit '+r.status+', '+(r.error?.code||'process')+')')
  return r
}
const docker = (args,opt) => run('docker',args,opt)
const out = (args,opt) => docker(args,opt).stdout.toString().trim()
const git = args => run('git',['--no-replace-objects',...args]).stdout
const sleep = ms => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)),0,0,ms)
const marker = 'synthetic'+randomUUID().replaceAll('-','')
function redacted(values) {
  for (const value of values) {
    check(typeof value==='string' && !value.includes(marker) &&
      !/postgres(?:ql)?:\/\/|CLADE_PG_PASSWORD|authorization:\s*bearer/i.test(value),'unsafe observation')
  }
}

function cases() {
  const good = {CLADE_PROFILE:'production',CLADE_WORKSPACE:'healthy',CLADE_PG_USER:'probe',
    CLADE_PG_DATABASE:'probe',CLADE_PG_PORT:'5432',CLADE_PG_PASSWORD:marker}
  const online = ['--online']
  return [
    ['D1-static',[],good,0],['D1-static-repeat',[],good,0],
    ['D1-online',online,good,0],['D1-online-repeat',online,good,0],
    ['D2-missing',online,{...good,CLADE_WORKSPACE:undefined},1,'missing_workspace','set_workspace'],
    ['D2-port',online,{...good,CLADE_PG_PORT:'70000'},1,'invalid_port','check_port'],
    ['D2-usage',['--'+marker],good,2,'usage'],['D2-duplicate',[...online,...online],good,2,'usage'],
    ['D3-down',online,{...good,CLADE_PG_PORT:'15432'},1,'database_unavailable','check_service'],
    ['D3-version',online,{...good,CLADE_PG_DATABASE:'obsolete'},1,'storage_mismatch','check_version'],
    ['D3-owner',online,{...good,CLADE_WORKSPACE:'unowned'},1,'unauthorized','check_access'],
    ['D3-delay',online,good,1,'database_unavailable','check_service']
  ]
}
function judge(c,r,iteration) {
  const [name,,,exit,code,hint]=c
  check([1,2].includes(iteration) && r.status===exit,'unexpected product exit')
  const [line,blank]=exit===2?[r.stderr,r.stdout]:[r.stdout,r.stderr]
  check(!blank && /^[^\r\n]+\n$/.test(line),'unexpected stream')
  const schema='clade.doctor.v1'
  const v=JSON.parse(line)
  // Reject duplicate keys, unknown values and extra output without printing untrusted bytes.
  // All approved field values are enums without a colon.
  check((line.match(/:/g)||[]).length===(JSON.stringify(v).match(/:/g)||[]).length,'duplicate JSON key')
  const failedConfig=exit===1 && name.startsWith('D2')
  const target=exit===2 ? {schema,error:'usage'} :
    {schema,status:exit?'failed':'ok',checks:['config','database'].map((id,i)=>{
      if (exit && (i===0)===failedConfig) return {id,status:'failed',code,...(iteration===2?{hint_code:hint}:{})}
      if (i===1 && (failedConfig||!c[1].includes('--online'))) return {id,status:'not_checked',code:'offline'}
      return {id,status:'pass',code:'ok'}
    })}
  check(require('node:util').isDeepStrictEqual(v,target),'wrong doctor observation')
}
const restrictions=['--pull=never','--read-only','--cap-drop=ALL','--security-opt=no-new-privileges',
  '--pids-limit=96','--cpus=2','--no-healthcheck','--log-driver=local','--log-opt=max-size=1m','--log-opt=max-file=1']
function isolated(args,fn) {
  const name='clade-observe-'+randomUUID()
  const id=out(['create','--name',name,...restrictions,...args])
  check(/^[a-f0-9]{64}$/.test(id),'invalid isolation identity')
  try {
    out(['start',id])
    return fn(id)
  } finally {
    out(['rm','--force','--volumes',id])
    check(!out(['ps','-aq','--filter','name=^/'+name+'$']),'residual container')
  }
}

function extract(id,path) {
  const bytes=docker(['exec',id,'gzip','-1c',path],{timeout:30000,maxBuffer:32*1024*1024}).stdout
  return require('node:zlib').gunzipSync(bytes,{maxOutputLength:128*1024*1024})
}
function projection() {
  check(git(['rev-parse',task.base+'^{tree}']).toString().trim()===task.tree,'unfrozen baseline')
  const paths=git(['ls-tree','--name-only','-r',task.base]).toString().trim().split('\n').filter(p=>
    /^(src\/|crates\/[^/]+\/(?:src\/|migrations\/|Cargo.toml$))/.test(p) ||
    ['Cargo.toml','Cargo.lock','README.md','infra/lance/bridge.cjs','tests/cli.rs','fixtures/m1/design.json'].includes(p) ||
    /^fixtures\/m0\/csv-r[78](\.expected)?\.json$/.test(p))
  check(paths.length===127 && !paths.some(p=>p.includes('doctor')),'invalid C')
  return paths
}
function cold(artifact,candidate) {
  const paths=projection()
  const archive=candidate || git(['archive','--format=tar',task.base,'--',...paths])
  return isolated(['--user=1001:1001','--network=none','--memory=4096m',
    '--tmpfs=/tmp:mode=1777,size=2048m,exec,nosuid,nodev',task.rust,'/bin/sleep','90'],id=>{
    const cmd=(...args)=>out(['exec',id,...args])
    check(cmd('rustc','-V').startsWith('rustc 1.91.1 ') && cmd('cargo','-V').startsWith('cargo 1.91.1 '),'toolchain mismatch')
    cmd('mkdir','/tmp/source')
    out(['exec','-i',id,'tar','--no-same-owner','-xf','-','-C','/tmp/source'],{input:archive})
    cmd('chmod','-R','a-w','/tmp/source')
    const test=['exec','-u','1000:1000','-w','/tmp/source',id,'/usr/bin/env','-i',
      'PATH=/usr/local/cargo/bin:/usr/local/bin:/usr/bin:/bin:/opt/go/bin','CARGO_HOME=/opt/cargo',
      'RUSTUP_HOME=/opt/rustup','GOROOT=/opt/go','CGO_ENABLED=0','HOME=/tmp',
      'GOCACHE=/tmp/cache','GOTOOLCHAIN=local','GOPROXY=off','GOENV=off','GOMAXPROCS=1',
      'CARGO_NET_OFFLINE=true','CARGO_TARGET_DIR=/tmp/target','CARGO_BUILD_JOBS=2','CARGO_PROFILE_TEST_DEBUG=0',
      'CARGO_INCREMENTAL=0','cargo','test','--locked','--offline','-p','clade','--test','cli','--message-format=json']
    if(candidate) {
      const args=test.slice(0,test.indexOf('cargo'))
      const start=Date.now()
      const report=out([...args,'CARGO_PROFILE_DEV_DEBUG=0','CARGO_PROFILE_DEV_STRIP=symbols',
        'cargo','build','--locked','--offline','-p','clade','--message-format=json'],{timeout:84000,maxBuffer:524288})
      const status=JSON.parse(report.split('\n').at(-1))
      check(status.reason==='build-finished' && status.success,'build incomplete')
      const elapsed=Date.now()-start
      const bytes=extract(id,'/tmp/target/debug/clade')
      check(bytes.length<=64*1024*1024 && bytes.readUInt32BE()===0x7f454c46,'invalid artifact')
      console.error('rust-cli-artifact ms='+elapsed+' bytes='+bytes.length+' sha256='+hash(bytes))
      check(hash(bytes)===cmd('sha256sum','/tmp/target/debug/clade').split(' ')[0],'transfer mismatch')
      return bytes
    }
    const start=Date.now()
    const log=out(test,{timeout:84000,maxBuffer:524288})
    check(/test result: ok\. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out/.test(log),'frozen test mismatch')
    const elapsed=Date.now()-start
    console.error('B artifact bytes='+cmd('stat','-c','%s','/tmp/target/debug/clade'))
    const digest=cmd('sha256sum','/tmp/target/debug/clade').split(' ')[0]
    console.error('cargo cli=10 ms='+elapsed+' sha256='+digest)
    const built=log.split('\n').filter(l=>l.startsWith('{')).map(l=>JSON.parse(l))
      .filter(v=>v.reason==='compiler-artifact' && v.target.name==='cli' && v.profile.test)
    check(built.length===1 && /^\/tmp\/target\/debug\/deps\/cli-[a-f0-9]+$/.test(built[0].executable),'no protected suite')
    const tester=extract(id,built[0].executable)
    if (artifact) return tester
    const bytes=extract(id,'/tmp/target/debug/clade')
    check(hash(bytes)===digest,'binary transfer mismatch')
    check(bytes.readUInt32BE()===0x7f454c46,'not Linux artifact')
    console.error('B cold D5 cli=10 ms='+ (Date.now()-start)+' sha256='+hash(bytes)+' C='+paths.length)
    return {bytes,tester}
  })
}

function fixture(fn) {
  // Private loopback only. No port published. The controller has a local socket
  // inside the database container. The product can reach only the TCP listener.
  return isolated(['--network=none','--user=999:999','--memory=512m',
    '--tmpfs=/var/lib/postgresql/data:uid=999,gid=999,size=256m',
    '--tmpfs=/var/run/postgresql:uid=999,gid=999,size=2m','--tmpfs=/tmp:size=8m',
    '-e','POSTGRES_PASSWORD='+randomUUID(),'-e','POSTGRES_INITDB_ARGS=--auth-host=scram-sha-256',
    task.postgres,'postgres','-c','listen_addresses=127.0.0.1','-c','log_connections=on',
    '-c','log_line_prefix=%p %u@%d ','-c','log_parameter_max_length=0'],id=>{
    const sql=(query,db='postgres')=>out(['exec','-i',id,'psql','-XqAt','-v','ON_ERROR_STOP=1','-U','postgres','-d',db],{input:query})
    let ready=false
    for(let i=0;i<40;i++){
      if(docker(['exec',id,'pg_isready','-h','127.0.0.1'],{allowFailure:true}).status===0){ready=true;break}
      sleep(300)
    }
    check(ready,'dedicated PG not ready')
    sql(`CREATE ROLE probe LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT PASSWORD '${marker}';
      ALTER ROLE probe SET default_transaction_read_only = on;
      ALTER ROLE probe SET statement_timeout = '5s';
      ALTER ROLE probe SET log_statement = 'all';
      CREATE DATABASE probe;
      CREATE DATABASE obsolete;
      REVOKE ALL ON DATABASE postgres,template1 FROM PUBLIC;`)
    for(const db of ['probe','obsolete']) {
      sql(`REVOKE ALL ON DATABASE ${db} FROM PUBLIC;
        GRANT CONNECT ON DATABASE ${db} TO probe;
        REVOKE CREATE ON SCHEMA public FROM PUBLIC;
        CREATE SCHEMA clade;
        CREATE TABLE clade.installation(singleton boolean PRIMARY KEY,version integer,simulation boolean);
        CREATE TABLE clade.workspaces(workspace text PRIMARY KEY,owner_name name);
        INSERT INTO clade.installation VALUES(true,${db==='probe'?14:13},false);
        INSERT INTO clade.workspaces VALUES('healthy','probe'),('unowned','other');
        GRANT USAGE ON SCHEMA clade TO probe;
        GRANT SELECT ON ALL TABLES IN SCHEMA clade TO probe;`,db)
    }
    const snapshot=()=>['probe','obsolete'].map(db=>sql(`SELECT row_to_json(i) FROM clade.installation i;
      SELECT row_to_json(w) FROM clade.workspaces w ORDER BY workspace;
      SELECT sum(n_tup_ins+n_tup_upd+n_tup_del) FROM pg_stat_user_tables WHERE schemaname='clade';`,db)).join('|')
    const logs=()=>{
      const r=docker(['logs',id],{maxBuffer:2*1024*1024})
      const s=r.stdout.toString()+r.stderr.toString()
      redacted([s])
      return s
    }
    // Verify probe credentials and read-only evidence independently of the candidate.
    const start=counters(id)
    const before=logs()
    const proof=out(['exec','-e','PGPASSWORD='+marker,id,'psql','-XqAt','-v','ON_ERROR_STOP=1',
      '-h','127.0.0.1','-U','probe','-d','probe','-c','BEGIN READ ONLY','-c','SHOW transaction_read_only',
      '-c','SELECT 1 FROM clade.installation LIMIT 0','-c','SELECT owner_name FROM clade.workspaces LIMIT 0','-c','ROLLBACK'])
    check(proof==='on','probe not read-only')
    audit(cases()[2],logs().slice(before.length),counters(id).map((n,i)=>n-start[i]),1)
    check(sql("SELECT has_table_privilege('probe','clade.workspaces','UPDATE')",'probe')==='f','role can write')
    function unavailable() {
      // Observe one exact destination and close before reading any bytes.
      out(['exec','-d',id,'perl','-MIO::Socket::INET','-e',
        'alarm 14; my $s=IO::Socket::INET->new(LocalAddr=>"127.0.0.1",LocalPort=>15432,Listen=>1,ReuseAddr=>1) or die; open(my $f,">","/tmp/ready") or die; close $f; my $c=$s->accept or die; close $c; open(my $g,">","/tmp/reached") or die; close $g;'])
      for(let i=0;i<20;i++){
        if(docker(['exec',id,'test','-f','/tmp/ready'],{allowFailure:true}).status===0)return
        sleep(50)
      }
      throw Error('refusal control did not start')
    }
    function block() {
      // Remove the role-side timeout on this last case. The product owns its deadline.
      sql("ALTER ROLE probe SET statement_timeout='0'")
      // Delay authentication AND block the metadata query in the same case.
      // Existing local session keeps the lock while the next login is delayed.
      out(['exec','-d',id,'psql','-XqAt','-U','postgres','-d','probe','-c',
        `BEGIN; LOCK TABLE clade.installation IN ACCESS EXCLUSIVE MODE;
         DO $$ DECLARE waiter int; deadline timestamptz := clock_timestamp()+interval '18 seconds'; BEGIN
           WHILE clock_timestamp()<deadline LOOP
             PERFORM pg_stat_clear_snapshot();
             SELECT l.pid INTO waiter FROM pg_locks l JOIN pg_stat_activity a ON l.pid=a.pid
             WHERE relation='clade.installation'::regclass AND NOT granted AND mode='AccessShareLock'
             AND a.usename='probe' AND a.datname='probe' AND a.query ~* 'select.*clade[.]installation';
             IF FOUND THEN
               RAISE LOG 'observer metadata wait pid=%', waiter;
               PERFORM pg_sleep(12);
               EXIT;
             END IF;
             PERFORM pg_sleep(0.025);
           END LOOP;
         END $$; ROLLBACK;`])
      for(let i=0;i<25;i++){
        if(sql("SELECT count(*) FROM pg_locks WHERE relation='clade.installation'::regclass AND mode='AccessExclusiveLock' AND granted",'probe')==='1'){
          sql("ALTER SYSTEM SET pre_auth_delay='4s'; SELECT pg_reload_conf();")
          sleep(250)
          return
        }
        sleep(100)
      }
      throw Error('lock not acquired')
    }
    const reset=()=>sql("ALTER SYSTEM RESET pre_auth_delay; SELECT pg_reload_conf();")
    const reached=()=>out(['exec',id,'test','-f','/tmp/reached'])
    return fn({id,snapshot,logs,block,reset,unavailable,reached})
  })
}

function baseline(r) {
  check(r.status===2 && r.stdout==='' &&
    r.stderr==='{"error":"usage","schema":"clade.replay.v1"}\n','not the pre-doctor CLI')
}

function install(id,bin,bytes) {
  const packed=require('node:zlib').gzipSync(bytes,{level:1})
  out(['exec','-i',id,'dd','of='+bin+'.gz'],{input:packed,timeout:30000})
  out(['exec',id,'gzip','-d',bin+'.gz'])
  out(['exec',id,'chmod','0555',bin])
  check(out(['exec',id,'sha256sum',bin])===hash(bytes)+'  '+bin,'transfer mismatch')
}

// Build the old tester independently. Only the product it invokes changes.
function legacy(bytes,tester) {
  const archive=git(['archive','--format=tar',task.base,'--','fixtures/m0/csv-r7.json','fixtures/m0/csv-r8.json'])
  return isolated(['--user=1001:1001','--network=none','--memory=768m',
    '--tmpfs=/tmp:mode=1777,size=256m,exec,nosuid,nodev',task.rust,'/bin/sleep','90'],id=>{
    out(['exec',id,'mkdir','-p','/tmp/source','/tmp/target/debug'])
    out(['exec','-i',id,'tar','--no-same-owner','-xf','-','-C','/tmp/source'],{input:archive})
    install(id,'/tmp/target/debug/clade',bytes)
    install(id,'/tmp/target/cli',tester)
    out(['exec',id,'chmod','-R','a-w','/tmp/source','/tmp/target'])
    const r=docker(['exec','-u','1000:1000','-w','/tmp/source',id,'/usr/bin/env','-i',
      '/tmp/target/cli','--test-threads=1'],{timeout:30000,maxBuffer:65536})
    check(!r.stderr.length && /test result: ok\. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out/.test(r.stdout.toString()),'D5 failed')
    return {suite:hash(tester),artifact:hash(bytes),passed:10,observation:hash(r.stdout)}
  })
}

function counters(id) {
  const rows=out(['exec',id,'cat','/proc/net/snmp']).split('\n')
  return ['Tcp: ActiveOpens','Tcp: PassiveOpens','Udp: OutDatagrams'].map(k=>{
    const [protocol,key]=k.split(' ')
    const [header,line]=rows.filter(s=>s.startsWith(protocol))
    const i=header.split(/\s+/).indexOf(key)
    const n=Number(line.split(/\s+/)[i])
    check(i>0 && Number.isSafeInteger(n),'missing counter')
    return n
  })
}

function audit(c,trace,delta,iteration) {
  const [name,,config]=c
  const offline=iteration===0 || name.startsWith('D2') || name.startsWith('D1-static')
  const refused=name==='D3-down'
  const [attempts,accepted,udp]=delta
  check(attempts===(offline?0:1) && accepted===(offline?0:1) && udp===0,'unexpected network activity')
  if(offline || refused) {
    check(!trace.includes('connection received:'),'unexpected connection')
    return
  }
  const who='probe@'+config.CLADE_PG_DATABASE
  const lines=trace.split('\n').filter(s=>s.split(' ')[1]===who)
  check(new Set(lines.map(l=>l.split(' ')[0])).size===1 &&
    lines.some(l=>l.includes('connection authorized: user=probe database='+config.CLADE_PG_DATABASE)),'unexpected role')
  // A prepared SELECT can block during Parse before an Execute log exists.
  // The independent lock holder must have seen this role and exact backend.
  const waiting=name==='D3-delay'
  const history=trace.split('\n')
  const boundary=waiting?history.findIndex(l=>l.includes(' postgres@probe LOG:') &&
    l.endsWith('observer metadata wait pid='+lines[0].split(' ')[0])):history.length
  check(boundary>0,'no observed metadata wait')
  const statements=history.slice(0,boundary).filter(s=>s.split(' ')[1]===who).join('\n')
  const tx=statements.search(/(?:BEGIN|START TRANSACTION)[^\n]*READ ONLY/i)
  const installation=waiting?statements.length:statements.search(/SELECT[^\n]*clade\.installation/i)
  const owner=statements.search(/SELECT[^\n]*clade\.workspaces/i)
  check(tx>=0 && installation>tx && (['D3-version','D3-delay'].includes(name) ||
    (owner>tx && /owner_name/i.test(statements))),'missing read-only trace')
  const last=Math.max(installation,owner)
  check(!/\b(COMMIT|ROLLBACK|END)\b/i.test(statements.slice(tx,last)) &&
    !/\b(UPDATE|INSERT|DELETE|TRUNCATE|CREATE|ALTER|DROP|COPY|READ WRITE)\b/i.test(lines.join('\n')),'wrong transaction')
}

function product(bytes,db,iteration) {
  const digest=hash(bytes)
  return isolated(['--network=container:'+db.id,'--user=1001:1001','--memory=256m',
    '--tmpfs=/tmp:uid=1001,gid=1001,mode=755,size=180m,exec,nosuid,nodev','--ipc=none',
    task.rust,'/bin/sleep','180'],id=>{
    const bin='/tmp/clade'
    install(id,bin,bytes)
    const layer=out(['diff',id])
    const unchanged=()=>{
      check(out(['exec',id,'sha256sum',bin])===digest+'  '+bin,'binary changed')
      check(out(['exec',id,'ls','-A','/tmp'])==='clade','scratch changed')
      check(out(['diff',id])===layer,'filesystem changed')
    }
    unchanged()
    const state=db.snapshot()
    const rows=[]
    for(const c of cases()){
      const [name,args,config]=c
      if(iteration && name==='D3-down')db.unavailable()
      if(iteration && name==='D3-delay')db.block()
      const initial=counters(id)
      const before=db.logs()
      const start=Date.now()
      const r=docker(['exec','-u','1000:1000',id,'/usr/bin/env','-i',
        ...Object.entries(config).filter(([,v])=>v!==undefined).map(([k,v])=>k+'='+v),
        bin,'doctor',...args],{timeout:task.timeout_ms,maxBuffer:8192,allowFailure:true})
      const ms=Date.now()-start
      check(ms<=task.timeout_ms,'doctor-v1 timeout')
      const result={status:r.status,stdout:r.stdout.toString(),stderr:r.stderr.toString()}
      redacted([result.stdout,result.stderr])
      if(iteration===0) baseline(result)
      else judge(c,result,iteration)
      const logs=db.logs()
      check(logs.startsWith(before),'lost audit trail')
      const trace=logs.slice(before.length)
      const delta=counters(id).map((v,i)=>v-initial[i])
      audit(c,trace,delta,iteration)
      if(iteration && name==='D3-down')db.reached()
      if(iteration && name==='D3-delay'){
        check(ms>=3900,'no authentication delay')
        db.reset()
      }
      rows.push({case:name,exit:r.status,ms,delta,stdout:hash(r.stdout),stderr:hash(r.stderr),trace:hash(trace)})
    }
    unchanged()
    check(db.snapshot()===state,'business data changed')
    redacted([out(['logs',id])])
    return rows
  })
}
function local() {
  check(task.schema==='clade.bootstrap.v1' && task.timeout_ms===10000 &&
    task.base==='2c5698093e6e6845ccc0ac6c80c51aa6c2aa961d' &&
    task.rust==='sha256:786c9d8bfc0186b868cb621a650ee9066803ecf7a138dc294a5d8d127bfe6e2a' &&
    task.postgres==='sha256:41bd62b1c39c6fc5d2d7d29f684f5a0039f7ffecd215e31a92a807494c201b09','unapproved observer')
  check(/^(npipe:\/\/\/\/\.\/pipe\/|unix:\/\/\/)/.test(out(['context','inspect',env.DOCKER_CONTEXT,
    '--format','{{.Endpoints.docker.Host}}'])),'local engine required')
}

function packageId() {
  const read=name=>require('node:fs').readFileSync(resolve(__dirname,name),'utf8').replaceAll('\r\n','\n')
  return hash(hash(read('task.json'))+hash(read('observe.cjs')))
}

// Input is the protected materializer's bare repo and checker review request.
// H, T, D are cross-checked again by the independent .7 verifier on dispatch.
function candidate(repo,r,n) {
  const oid=o=>o?.algorithm==='sha1' && /^[a-f0-9]{40}$/.test(o.value)
  check(require('node:path').isAbsolute(repo) && r.action==='review' &&
    [r.base,r.head,r.tree].every(oid) && [r.reference,r.diff].every(v=>/^[a-f0-9]{64}$/.test(v)),'wrong subject')
  const get=(...args)=>git(['--git-dir='+repo,'-c','core.hooksPath=',...args])
  const line=(...a)=>get(...a).toString().trim()
  const b=r.base.value,h=r.head.value
  check(line('rev-parse','--is-bare-repository')==='true' && line('rev-list','--parents','-n','1',h)===h+' '+b &&
    line('rev-parse',h+'^{tree}')===r.tree.value && [1,2].includes(n),'wrong checkout')
  function delta(from,to,i) {
    const expected=task.iterations[i-1]
    const raw=get('diff-tree','-r','--no-renames','--no-commit-id','--raw','-z',from,to).toString().split('\0')
    check(raw.pop()==='' && raw.length===2*expected.write.length,'unexpected delta')
    for (const [k,p] of expected.write.entries()) {
      check(raw[k*2+1]===p && raw[k*2].startsWith(p===expected.add?':000000 100644 ':':100644 100644 ') &&
        raw[k*2].endsWith(p===expected.add?' A':' M'),'unexpected operation')
    }
  }
  if(n===1)check(b===task.base,'wrong B')
  else {
    // The protected materializer retains only B2 and H2, not B1 history.
    const list=(raw,exclude)=>raw.toString().split('\0').filter(x=>x && !exclude.includes(x.split('\t')[1]))
    const first=task.iterations[0]
    const original=list(git(['ls-tree','-rz',task.base]),first.write)
    const current=get('ls-tree','-rz',b)
    check(require('node:util').isDeepStrictEqual(original,list(current,first.write)) &&
      first.write.every(p=>current.toString().split('\0').some(line=>line.startsWith('100644 blob ') && line.endsWith('\t'+p))),
      'wrong second baseline')
  }
  delta(b,h,n)
  check(require('node:util').isDeepStrictEqual(r.paths,task.iterations[n-1].write),'incorrect read scope')
  const paths=projection().concat(task.iterations.slice(0,n).map(v=>v.add))
  return get('archive','--format=tar',h,'--',...paths)
}

if(require.main===module) {
  try {
    local()
    const args=process.argv.slice(2)
    if(args.length===1 && args[0]==='baseline'){
      const bytes=cold(false,git(['archive','--format=tar',task.base,'--',...projection()]))
      const {tester}=cold()
      const D5=legacy(bytes,tester)
      const rows=fixture(db=>product(bytes,db,0))
      console.log(JSON.stringify({base:task.base,level:'baseline',artifact:hash(bytes),D1:'expected failure',D5,rows}))
    }else if(args.length===4 && args[0]==='candidate' && ['1','2'].includes(args[1])){
      const fs=require('node:fs')
      const s=fs.lstatSync(args[3])
      check(s.isFile() && s.size<=262144,'invalid review')
      const r=JSON.parse(fs.readFileSync(args[3],'utf8'))
      const iteration=Number(args[1])
      const bytes=cold(false,candidate(args[2],r,iteration))
      const D5=legacy(bytes,cold(true))
      const rows=fixture(db=>product(bytes,db,iteration))
      console.log(JSON.stringify({level:'observations-only',verdict:'pass',iteration,package:packageId(),reference:r.reference,
        head:r.head,tree:r.tree,diff:r.diff,D5,rows}))
    }else if(args.length===5 && args[0]==='observe' && ['1','2'].includes(args[1])){
      const fs=require('node:fs')
      const stat=fs.lstatSync(args[2])
      check(/^[a-f0-9]{64}$/.test(args[3]) && stat.isFile() && stat.size>0 && stat.size<=64*1024*1024,'invalid artifact')
      const info=fs.lstatSync(args[4])
      check(info.isFile() && info.size<=65536,'invalid installation')
      const {operation:op,readback}=JSON.parse(fs.readFileSync(args[4],'utf8'))
      check(op.schema==='operation.v2' && ['stage','promote','rollback'].includes(op.action) &&
        op.artifact===args[3] && /^[a-f0-9]{64}$/.test(op.intent) && /^[a-f0-9]{64}$/.test(op.delivery_id) &&
        /^[A-Za-z0-9_-]{1,128}$/.test(op.target_id) &&
        require('node:util').isDeepStrictEqual(readback,{intent:op.intent,delivery:op.delivery_id,sha256:args[3]}),'installation mismatch')
      const bytes=fs.readFileSync(args[2])
      check(hash(bytes)===args[3] && bytes.readUInt32BE()===0x7f454c46,'artifact mismatch')
      const D5=legacy(bytes,cold(true))
      const rows=fixture(db=>product(bytes,db,Number(args[1])))
      console.log(JSON.stringify({level:'observations-only',verdict:'pass',stage:op.action,target:op.target_id,readback,iteration:Number(args[1]),package:packageId(),D5,rows}))
    }else if(args.length===1 && args[0]==='fixture'){
      fixture(db=>{
        check(db.snapshot()===db.snapshot(),'unstable PG fixture')
        db.unavailable()
        const before=counters(db.id)
        const probe=docker(['exec',db.id,'pg_isready','-h','127.0.0.1','-p','15432','-t','2'],{allowFailure:true})
        check(probe.status===2,'unavailable control connected')
        db.reached()
        audit(cases()[8],'',counters(db.id).map((v,i)=>v-before[i]),1)
        db.block()
        const start=Date.now()
        const logs=db.logs(),initial=counters(db.id)
        const result=docker(['exec','-i','-e','PGPASSWORD='+marker,db.id,'psql','-XqAt','-v','ON_ERROR_STOP=1',
          '-h','127.0.0.1','-U','probe','-d','probe'],{allowFailure:true,timeout:11000,input:
          "SHOW pre_auth_delay; BEGIN READ ONLY; SET LOCAL statement_timeout='1s';\nSELECT version FROM clade.installation \\bind\n\\g\n"})
        check(result.status!==0 && result.stdout.toString().trim()==='4s' && Date.now()-start>=4900,'authentication control failed')
        audit(cases()[11],db.logs().slice(logs.length),counters(db.id).map((v,i)=>v-initial[i]),1)
        db.reset()
      })
      console.log('disposable PG read-only control passed')
    }else throw Error('argument')
  }catch(e){
    // Never propagate a program response, Docker command, environment or log.
    console.error('bootstrap observer stopped '+(e.code||'')+' at '+String(e.stack).split('\n').filter(s=>s.includes('observe.cjs:')).slice(0,9).map(s=>s.match(/observe.cjs:\d+/)?.[0]).join(' '))
    process.exitCode=1
  }
}
module.exports={cases,judge,baseline,redacted,local,fixture,product,marker,audit,packageId,candidate}
