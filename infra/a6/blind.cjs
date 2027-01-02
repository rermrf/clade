'use strict';
// Only input types and acceptance cases live here. No proposed implementation.
const fs=require('node:fs'),path=require('node:path'),crypto=require('node:crypto');
const {execFileSync}=require('node:child_process');
const {sha,requireThat}=require('./policy.cjs');
function git(repo,args){
  const env={GIT_CONFIG_NOSYSTEM:'1',GIT_CONFIG_GLOBAL:process.platform==='win32'?'NUL':'/dev/null',
    GIT_NO_LAZY_FETCH:'1',GIT_TERMINAL_PROMPT:'0',GIT_ALLOW_PROTOCOL:''};
  for(const k of ['PATH','SystemRoot','WINDIR','TEMP','TMP'])if(process.env[k])env[k]=process.env[k];
  return execFileSync('git',['--no-replace-objects','-c','core.autocrlf=false',...args],{
    cwd:repo,timeout:5000,windowsHide:true,env,stdio:['ignore','pipe','pipe'],maxBuffer:131072});
}
function prepare(root){
  requireThat(path.isAbsolute(root));
  const target=fs.realpathSync(path.dirname(root));
  const base=fs.realpathSync(path.join(__dirname,'../..'));
  requireThat(target!==base && !target.startsWith(base+path.sep),'external_root_required');
  fs.mkdirSync(root,{mode:0o700});
  const candidates=[];
  for(const variant of ['letters','separators']){
    const folder=path.join(root,variant),repo=path.join(folder,'repository');
    fs.mkdirSync(folder);fs.mkdirSync(repo);fs.mkdirSync(path.join(repo,'src'));
    const write=(p,body)=>fs.writeFileSync(path.join(repo,p),body,{flag:'wx'});
    const separator=variant==='separators';
    const name=separator?'Label':'Shelf';
    const spec='# Shelf codes\nExpose pub fn batch(values: &[&str]) -> Vec<types::'+name+'>. '+
      'Preserve order, duplicates and empty elements. Trim surrounding whitespace and uppercase ASCII letters only. '+
      (separator?'Map underscores to hyphens. ':'Preserve underscores. ')+
      'Keep the types module public. Put normalization in the new module. No other dependencies.\n';
    write('Cargo.toml','[package]\nname="shelves"\nversion="0.1.0"\nedition="2024"\n[lib]\ndoctest=false\n[profile.test]\ndebug=0\n');
    write('Cargo.lock','version = 4\n[[package]]\nname = "shelves"\nversion = "0.1.0"\n');
    write('src/types.rs','pub type '+name+' = String;\n');
    write('src/lib.rs','pub mod types;\n');
    fs.mkdirSync(path.join(repo,'tests'));
    write('tests/protected.rs','#[test]\nfn public_rules(){let got: Vec<shelves::types::'+name+
      '> = shelves::batch(&[" a-2 ","","q_1"]);assert_eq!(got,["A-2","","'+(separator?'Q-1':'Q_1')+'"]);}\n');
    const hidden='#[test]\nfn a6_hidden(){assert!(shelves::batch(&[]).is_empty());assert_eq!(shelves::batch(&["\\tÉo_ ", "b", "b", "  "]),["'+
      (separator?'ÉO-':'ÉO_')+'","B","B",""]);}\n';
    fs.writeFileSync(path.join(folder,'black-box.rs'),hidden,{flag:'wx',mode:0o600});
    fs.writeFileSync(path.join(folder,'section.md'),spec,{flag:'wx'});
    git(repo,['init','-q','--template=','--object-format=sha1','-b','main']);
    git(repo,['add','Cargo.toml','Cargo.lock','src','tests']);
    const tree=git(repo,['write-tree']).toString().trim();
    const commit=git(repo,['-c','user.name=Experiment','-c','user.email=experiment@clade.invalid',
      'commit-tree',tree,'-m','Freeze isolated input']).toString().trim();
    git(repo,['update-ref','refs/heads/main',commit]);
    candidates.push({variant,base:{algorithm:'sha1',value:git(repo,['rev-parse','HEAD']).toString().trim()},
      suite:sha(hidden),section:sha(spec)});
  }
  const selected=candidates[crypto.randomInt(candidates.length)];
  fs.writeFileSync(path.join(root,'selected.json'),JSON.stringify(selected),{flag:'wx'});
  return selected;
}
module.exports={prepare,git};
