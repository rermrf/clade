// Each isolated Linux client owns its token and HTTP request. Stdio is the
// only tunnel to the loopback-only coordinator, not a Docker socket mount.
const {createInterface}=require('node:readline');
const input=createInterface({input:process.stdin});
const guard=setTimeout(()=>process.exit(2),20000);
input.once('line',line=>{
  const {token,request}=JSON.parse(line);
  const body=JSON.stringify(request);
  const message=['POST /device HTTP/1.1','Host: localhost','Connection: close',
    'Content-Type: application/json','Authorization: Bearer '+token,
    'Content-Length: '+Buffer.byteLength(body),'',body].join('\r\n');
  process.stdout.write(JSON.stringify({host:require('node:os').hostname(),message})+'\n');
  input.once('line',reply=>{
    const http=JSON.parse(reply);
    if(!http.startsWith('HTTP/1.1 200 '))process.exit(3);
    const payload=JSON.parse(http.slice(http.indexOf('\r\n\r\n')+4));
    if(!payload.result)process.exit(4);
    clearTimeout(guard);
    process.stdout.write(JSON.stringify(payload.result)+'\n');
    input.close();
  });
});
