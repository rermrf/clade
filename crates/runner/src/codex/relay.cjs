// A single request bridge inside a network=none container. No upstream socket.
const http=require('node:http'),lines=require('node:readline').createInterface({input:process.stdin});
let used=false;
const server=http.createServer(async(req,res)=>{
  if(used||req.method!=='POST'||req.url!=='/v1/responses'||req.headers.authorization||
     req.headers.cookie||req.headers.host!=='127.0.0.1:18081'||req.headers['content-type']!=='application/json'){
    process.exit(2);
  }
  used=true;
  const chunks=[];let n=0;
  for await(const b of req){n+=b.length;if(n>24576)process.exit(2);chunks.push(b);}
  const raw=new TextDecoder('utf8',{fatal:true}).decode(Buffer.concat(chunks));
  if(/[\r\n]/.test(raw))process.exit(2);
  lines.once('line',line=>{
    const {text,fact}=JSON.parse(line);
    const message={type:'message',id:fact.item,role:'assistant',phase:'final_answer',content:[{type:'output_text',text}]};
    const id=fact.response;
    res.writeHead(200,{'Content-Type':'text/event-stream','Connection':'close'});
    for(const event of [
      {type:'response.created',response:{id}},
      {type:'response.output_item.done',item:message},
      {type:'response.completed',response:{id,status:'completed',output:[message]}}
    ])res.write('event: '+event.type+'\ndata: '+JSON.stringify(event)+'\n\n');
    res.end();
  });
  process.stdout.write(raw+'\n');
});
server.listen(18081,'127.0.0.1',()=>console.log('ready'));
