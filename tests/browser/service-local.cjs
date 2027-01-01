// Existing .6 signing preflight remains a read-only loopback route.
const {createServer}=require('node:http');
const {createHash}=require('node:crypto');
const {once}=require('node:events');
const assert=require('node:assert/strict');
const hash=s=>createHash('sha256').update(s).digest('hex');
module.exports=async({first,chair,open,get,clickSign,checkpoint})=>{
  const key=process.env.CLADE_PUBLICATION_READ;
  let reads=0;
  const server=createServer((req,res)=>{
    assert.equal(req.method,'GET');
    assert.match(req.url,/^\/v1\/installations\/702\/repositories\/701\/snapshot\/[a-f0-9]{64}\?state=all$/);
    assert.ok(req.headers.authorization==='Bearer '+key);
    reads++;
    res.writeHead(200,{'content-type':'application/json','connection':'close'}).end(JSON.stringify({
      repository_id:701,installation:702,base:first.bundle.base,protected:true,strict:true,
      protection:hash('policy'),base_guard:true,ref:false,pulls:[],total:0,complete:true
    }));
  });
  server.listen(0,'127.0.0.1');await once(server,'listening');
  try{
    await checkpoint('service-local '+JSON.stringify({port:server.address().port,fingerprint:hash(key)}));
    const card=get('submit_pr');
    assert.equal(card.approved,false);
    assert.equal(card.bundle.development_digest,first.digest);
    await open(chair,'submit_pr');await clickSign(chair,'submit_pr');
    assert.equal(get('submit_pr').approved,true);
    assert.ok(reads>=2);
  }finally{server.close();}
};
