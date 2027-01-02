'use strict';
// Offline comparison at the independent reconciliation seat. Never sign in
// the inference gateway or accept a provider ID alone as proof of execution.
const {requireThat,encode,hex,equal,sha,jsonFile}=require('./policy.cjs');
function challenge(permit,fact,independent){
  requireThat(hex(permit)&&hex(fact.body_sha256)&&hex(independent.evidence_sha256),'missing_evidence');
  const fields=fact.status==='not_sent'
    ? ['status','call_id','body_sha256','binding','output_bytes']
    : ['project','identity','model','tier','client_request','request','response','body_sha256','reply_sha256','usage','price','fee_micros'];
  requireThat(fact.status==='not_sent' || (fact.source==='real'&&['completed','discarded'].includes(fact.status)),'invalid_source');
  const expected=Object.fromEntries(fields.map(k=>[k,fact[k]]));
  requireThat(equal(independent.observation,expected),'record_mismatch');
  const provider_record=sha(encode(independent));
  const message=Buffer.from('clade/delivery_usage/v1\n'+encode({permit,fact,provider_record}));
  return {provider_record,message};
}
if(require.main===module){
  try{
    const [permit,receipt,record]=process.argv.slice(2);
    const {provider_record,message}=challenge(permit,jsonFile(receipt).fact,jsonFile(record));
    process.stdout.write(JSON.stringify({provider_record,challenge_base64:message.toString('base64')}));
  }catch{console.error('independent evidence rejected');process.exitCode=2;}
}
module.exports={challenge};
