const encode=value=>{
  if(typeof value==='string')return '"'+value.replace(/["\\\x00-\x1f]/g,c=>c==='"'||c==='\\'?'\\'+c:'\\u'+c.charCodeAt(0).toString(16).padStart(4,'0'))+'"';
  if(Array.isArray(value))return '['+value.map(encode).join(',')+']';
  if(value&&typeof value==='object')return '{'+Object.keys(value).sort().map(k=>encode(k)+':'+encode(value[k])).join(',')+'}';
  if(typeof value==='boolean'||Number.isSafeInteger(value))return String(value);
  throw Error('invalid canonical value');
};
module.exports=encode;
