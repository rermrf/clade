// Synthetic Responses stream for the isolated acceptance network only.
// No upstream, logging of prompts, credentials, repository or Docker mounts.
const http = require('node:http');
http.createServer((req,res)=>{
  req.resume();
  if(req.url==='/health')return res.end('ok');
  if(req.url!=='/v1/responses' || req.method!=='POST') {
    res.writeHead(404);return res.end();
  }
  const response={id:'resp_clade',object:'response',status:'in_progress',output:[]};
  const item={id:'msg_clade',role:'assistant',type:'message',content:[]};
  res.writeHead(200,{'Content-Type':'text/event-stream'});
  let sequence_number=0;
  const send=(type,fields)=>res.write('data: '+JSON.stringify({type,sequence_number:sequence_number++,...fields})+'\n\n');
  send('response.created',{response});
  send('response.output_item.added',{output_index:0,item});
  const text='Fixture review: inspect the selected file.';
  send('response.output_text.delta',{item_id:item.id,output_index:0,content_index:0,delta:text});
  item.content=[{type:'output_text',text,annotations:[]}];
  send('response.output_item.done',{output_index:0,item});
  response.output=[item];response.status='completed';
  send('response.completed',{response});res.end();
}).listen(8080,'0.0.0.0');
