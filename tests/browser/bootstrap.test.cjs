'use strict'
// Oracle unit vectors only. No candidate, model response or grant.
const {test}=require('node:test')
const assert=require('node:assert/strict')
const {cases,baseline,judge,audit,marker,redacted,packageId,candidate}=require('../../fixtures/m5-5/bootstrap/observe.cjs')
const {protectedInspection}=require('../../infra/a6/checker.cjs')
const task=require('../../fixtures/m5-5/bootstrap/task.json')
const get=name=>cases().find(c=>c[0]===name)
const success={status:0,stdout:'{"schema":"clade.doctor.v1","status":"ok","checks":[{"id":"config","status":"pass","code":"ok"},{"id":"database","status":"not_checked","code":"offline"}]}\n',stderr:''}
const legacy={status:2,stdout:'',stderr:'{"error":"usage","schema":"clade.replay.v1"}\n'}
test('baseline requires one precise old shape, never substitutes for D1',()=>{
  assert.match(packageId(),/^[0-9a-f]{64}$/)
  assert.equal(cases().length,12)
  baseline(legacy)
  for(const wrong of [success,{...legacy,status:1},{...legacy,stderr:''},{...legacy,stdout:'other'}])
    assert.throws(()=>baseline(wrong))
  const c=get('D1-static')
  judge(c,success,1)
  for(const r of [legacy,{...success,stderr:'extra'},{...success,status:1},
    {...success,stdout:success.stdout.repeat(2)},{...success,stdout:success.stdout.replace('{','{"status":"ok",')}]){
    assert.throws(()=>judge(c,r,1))
  }
  assert.throws(()=>judge(get('D1-online'),success,1))
})
test('negative product exits are observations, not controller failures',()=>{
  const usage={...legacy,stderr:'{"schema":"clade.doctor.v1","error":"usage"}\n'}
  judge(get('D2-duplicate'),usage,1)
  assert.throws(()=>judge(get('D2-usage'),legacy,1))
  const wrongPort={status:1,stdout:'{"schema":"clade.doctor.v1","status":"failed","checks":[{"id":"config","status":"failed","code":"invalid_port"},{"id":"database","status":"not_checked","code":"offline"}]}\n',stderr:''}
  judge(get('D2-port'),wrongPort,1)
  assert.throws(()=>judge(get('D2-missing'),wrongPort,1))
  assert.throws(()=>judge(get('D2-port'),wrongPort,2))
  const hint={...wrongPort,stdout:wrongPort.stdout.replace('"invalid_port"','"invalid_port","hint_code":"check_port"')}
  judge(get('D2-port'),hint,2)
  assert.throws(()=>judge(get('D2-port'),hint,1))
  assert.throws(()=>judge(get('D3-delay'),wrongPort,1))
})
test('D4 requires read-only observations and rejects absent or extra network activity',()=>{
  for(const name of ['D1-static','D2-port','D2-missing']){
    audit(get(name),'',[0,0,0],1)
    assert.throws(()=>audit(get(name),'',[1,0,0],1))
    assert.throws(()=>audit(get(name),'',[0,0,1],1))
  }
  const un=get('D3-down')
  assert.throws(()=>audit(un,'',[0,0,0],1))
  audit(un,'',[1,1,0],1)
  assert.throws(()=>audit(un,'',[1,0,0],1))
  const good=get('D1-online')
  assert.notEqual(good[2].CLADE_WORKSPACE,good[2].CLADE_PG_USER)
  const trace=['connection authorized: user=probe database=probe','BEGIN READ ONLY',
    'SELECT * FROM clade.installation','SELECT owner_name FROM clade.workspaces','COMMIT'].map(l=>'21 probe@probe LOG: '+l).join('\n')
  audit(good,trace,[1,1,0],1)
  for(const wrong of [trace.replace('owner_name','unknown'),trace.replace('READ ONLY','READ WRITE'),
    trace.replace('SELECT owner','COMMIT; SELECT owner'),trace.replace('database=probe','database=obsolete'),
    trace.replace('21 probe@probe LOG: SELECT owner','22 probe@probe LOG: SELECT owner')])
    assert.throws(()=>audit(good,wrong,[1,1,0],1))
  for(const value of [marker,'postgresql://','CLADE_PG_PASSWORD'])assert.throws(()=>redacted([value]))
})
test('fixture evidence and partial observation summaries confer no eligibility',()=>{
  assert.deepEqual(protectedInspection({},{body:{}}),{})
  assert.deepEqual(protectedInspection({},{origin:'fixture'}),{})
  assert.throws(()=>protectedInspection({},{origin:'live'}))
  const pkg=packageId(),r={inspection_package:pkg,paths:task.iterations[0].write}
  const registry={origin:'fixture',body:{inspection_package:pkg,iterations:task.iterations.map(it=>it.write.map(path=>({path})))}}
  assert.throws(()=>protectedInspection(r,registry,{report:{}}))
  assert.throws(()=>protectedInspection(r,registry))
  assert.throws(()=>candidate('.',r,1))
})

test('only an explicit pre-spawn failure can resume the original verification once',async()=>{
  const {launchSlot,neverSpawned,startChecker}=require('../../infra/a6/checker.cjs')
  const {execFile}=require('node:child_process')
  const missing=require('node:path').resolve(__dirname,'absent-test-runner-'+require('node:crypto').randomUUID())
  const child=execFile(missing,[],{windowsHide:true,env:{}},()=>{})
  const err=await new Promise(resolve=>child.once('error',resolve))
  const failures=[]
  assert.throws(()=>startChecker(()=>{throw err},code=>failures.push(code)))
  assert.throws(()=>startChecker(()=>{throw Error('unknown')},code=>failures.push(code)))
  for(const syscall of ['spawn','spawnunknown','write']){
    const sync=Object.assign(Error('sync'),{code:'EAGAIN',syscall})
    assert.throws(()=>startChecker(()=>{throw sync},code=>failures.push(code)))
  }
  assert.deepEqual(failures,['ENOENT','EAGAIN'])
  assert.equal(neverSpawned(child,err),true)
  assert.equal(neverSpawned({pid:111},err),false)
  assert.equal(neverSpawned({},{code:'ETIMEDOUT',syscall:'spawn test'}),false)
  assert.equal(launchSlot(false,null,null,'x'),'started')
  const failure={outcome:'not_started',request:'x'}
  assert.equal(launchSlot(true,failure,'x','x'),'restart')
  for(const [proof,config] of [[failure,null],[failure,'y'],[null,'x'],[{...failure,request:'y'},'x'],[{...failure,outcome:'unknown'},'x']])
    assert.equal(launchSlot(true,proof,config,'x'),null)
})

test('delayed Parse observes the lock before cleanup, forbids an earlier commit',()=>{
  const c=get('D3-delay')
  const start='21 probe@probe LOG: connection authorized: user=probe database=probe\n21 probe@probe LOG: BEGIN READ ONLY\n'
  const wait='99 postgres@probe LOG:  observer metadata wait pid=21\n'
  const end='21 probe@probe LOG: ROLLBACK\n'
  audit(c,start+wait+end,[1,1,0],1)
  for(const trace of [start+end,start+end+wait,start+wait.replace('pid=21','pid=22'),start+wait+'21 probe@probe LOG: UPDATE'])
    assert.throws(()=>audit(c,trace,[1,1,0],1))
})
