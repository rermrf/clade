// Trusted preparation only. No Cargo configuration, personal tokens or project
// source are part of the Docker build context. Reverify the cache on every run.
const fs=require('node:fs'), path=require('node:path'), crypto=require('node:crypto');
const {execFileSync,execFile}=require('node:child_process');
const exec=require('node:util').promisify(execFile);
const assert=require('node:assert/strict');
const sha=bytes=>crypto.createHash('sha256').update(bytes).digest('hex');
const root=path.resolve(__dirname,'../../..');
const [mode,output,...seeds]=process.argv.slice(2);
assert.ok(['--offline','--fetch'].includes(mode),'select --offline or --fetch');
const dir=fs.realpathSync(output);
assert.ok(path.relative(root,dir).startsWith('..'+path.sep) || path.isAbsolute(path.relative(root,dir)));
const cache=path.join(dir,'crates'), stage=path.join(dir,'rust-build');
const env=Object.fromEntries(Object.entries(process.env).filter(([k])=>/^(PATH|SYSTEMROOT|WINDIR|TEMP|TMP)$/i.test(k)));
const options={env,windowsHide:true,timeout:120000};
const lock=fs.readFileSync(path.join(root,'Cargo.lock'),'utf8').replaceAll('\r\n','\n');
const base='cc824f5ea5e5ce45c6f0eb452f2e2fae09114da0';
const baseline=execFileSync('git',['--no-replace-objects','cat-file','blob',base+':Cargo.lock'],
  {...options,cwd:root,env:{...env,GIT_CONFIG_NOSYSTEM:'1',GIT_CONFIG_GLOBAL:process.platform==='win32'?'NUL':'/dev/null',GIT_NO_LAZY_FETCH:'1'}}).toString();
const locked=text=>text.split('[[package]]\n').slice(1).filter(s=>/^source = /m.test(s)).map(s=>{
  const [,name,version,sum]=s.match(/^name = "([a-zA-Z0-9_-]+)"\nversion = "([a-zA-Z0-9_.+-]+)"\nsource = "registry\+https:\/\/github.com\/rust-lang\/crates.io-index"\nchecksum = "([a-f0-9]{64})"\n/)||[];
  assert.ok(sum,'unsupported or unpinned package');
  return {name,id:name+'-'+version,sum};
});
const packages=locked(baseline);
assert.deepEqual(locked(lock),packages,'working lock and checkout dependencies differ');
assert.ok(packages.length && new Set(packages.map(p=>p.id)).size===packages.length);
fs.mkdirSync(cache,{recursive:true});
const verified=(file,sum)=>fs.existsSync(file)&&fs.lstatSync(file).isFile()&&sha(fs.readFileSync(file))===sum;
async function fetchCrate({name,id,sum}){
  const file=id+'.crate',dest=path.join(cache,file);
  if(verified(dest,sum))return;
  assert.ok(!fs.existsSync(dest),'invalid existing archive '+file);
  const seed=seeds.map(d=>path.join(d,file)).find(f=>verified(f,sum));
  if(seed)fs.copyFileSync(seed,dest,fs.constants.COPYFILE_EXCL);
  else {
    assert.equal(mode,'--fetch','missing approved offline archive '+file);
    const tmp=path.join(cache,crypto.randomUUID()+'.part');
    try {
      await exec('curl',['-q','--proto','=https','--fail','--silent','--show-error','--max-time','35','--retry','2','--output',tmp,'https://static.crates.io/crates/'+name+'/'+file],options);
      assert.ok(verified(tmp,sum),'checksum mismatch '+file);
      fs.renameSync(tmp,dest);
    } finally {if(fs.existsSync(tmp))fs.unlinkSync(tmp);}
  }
  assert.ok(verified(dest,sum));
}
async function main(){
  const todo=packages.slice();
  await Promise.all(Array.from({length:4},async()=>{while(todo.length)await fetchCrate(todo.pop());}));
  const manifest=packages.map(p=>p.sum+'  '+p.id+'.crate\n').sort().join('');
  const provenance={base,baseline_lock:sha(baseline),working_lock:sha(lock),packages:packages.length,manifest:sha(manifest)};
  console.log(provenance);
  // Always start with a new stage. Do not copy arbitrary files from the seed.
  fs.mkdirSync(stage);
  const dockerfile=fs.readFileSync(path.join(__dirname,'rust.Dockerfile'),'utf8');
  const layers=[...dockerfile.matchAll(/^ADD ([a-f0-9]{64}) \/\r?$/gm)];
  assert.equal(layers.length,2);
  for(const [,digest] of layers){
    execFileSync('tar',['-xf',path.join(dir,'base.tar'),'-C',stage,'--strip-components=2','blobs/sha256/'+digest],options);
    assert.ok(verified(path.join(stage,digest),digest),'invalid base layer');
  }
  const vendor=path.join(stage,'vendor');
  fs.mkdirSync(vendor);
  for(const {id,sum} of packages){
    const file=path.join(cache,id+'.crate');
    assert.ok(verified(file,sum));
    const dest=path.join(vendor,id);
    fs.mkdirSync(dest);
    execFileSync('tar',['-xzf',file,'--strip-components=1','-C',dest],options);
    const files={};
    for(const name of fs.readdirSync(dest,{recursive:true}).sort()){
      const p=path.join(dest,name),meta=fs.lstatSync(p);
      if(meta.isDirectory())continue;
      assert.ok(meta.isFile()&&meta.nlink===1);
      files[name.split(path.sep).join('/')]=sha(fs.readFileSync(p));
    }
    assert.ok(files['Cargo.toml']);
    fs.writeFileSync(path.join(dest,'.cargo-checksum.json'),JSON.stringify({files,package:sum}),{flag:'wx'});
  }
  fs.writeFileSync(path.join(stage,'manifest'),manifest);
  fs.writeFileSync(path.join(stage,'locks.json'),JSON.stringify(provenance)+'\n');
  fs.copyFileSync(path.join(__dirname,'rust.Dockerfile'),path.join(stage,'Dockerfile'));
  fs.copyFileSync(path.join(__dirname,'guard.c'),path.join(stage,'guard.c'));
  console.log('verified offline build context',stage);
}
main().catch(e=>{console.error(e.message);process.exitCode=1;});
