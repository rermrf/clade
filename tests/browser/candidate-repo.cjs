// Synthetic native baseline shared by independent, disposable test peers.
const fs=require('node:fs');
const {join}=require('node:path');
const {execFileSync}=require('node:child_process');
const paths=['src/catalog/search.cjs','src/catalog/search.test.cjs'];
const env=Object.fromEntries(Object.entries(process.env).filter(([k])=>/^(PATH|WINDIR|SYSTEMROOT|TEMP|TMP|PATHEXT)$/i.test(k)));
function repo(root,dir,native=process.env.CLADE_FIXTURE_FORMAT) {
  if(native!==undefined && native!=='sha1' && native!=='sha256')throw Error('invalid fixture format');
  const cwd=join(root,dir);fs.mkdirSync(cwd);
  const git=(args,input)=>execFileSync('git',['-c','core.hooksPath=/dev/null','-c','core.autocrlf=false',...args],{cwd,windowsHide:true,env:{...env,GIT_CONFIG_GLOBAL:join(root,'empty'),GIT_CONFIG_NOSYSTEM:'1',GIT_TERMINAL_PROMPT:'0'},timeout:8000,input}).toString().trim();
  const format=native||'sha256';
  git(['init','--object-format='+format,'--initial-branch=fixture','--template=']);
  if(native)fs.writeFileSync(join(cwd,'.gitignore'),'ignored\n');
  fs.mkdirSync(join(cwd,'src/catalog'),{recursive:true});
  fs.writeFileSync(join(cwd,'go.sum'),'go.sum');fs.writeFileSync(join(cwd,'private.md'),'UNREAD-CONTENT');
  fs.writeFileSync(join(cwd,paths[0]),'module.exports = () => false;\n');
  const tree=()=>{git(['add','--all']);return git(['write-tree']);};
  const initial=tree();
  const base=git(['hash-object','-t','commit','-w','--stdin'],`tree ${initial}\nauthor Fixture <fixture@example.invalid> 1000000000 +0000\ncommitter Fixture <fixture@example.invalid> 1000000000 +0000\n\nbase\n`);
  return {cwd,base,initial,tree,native};
}
module.exports={repo,paths};
