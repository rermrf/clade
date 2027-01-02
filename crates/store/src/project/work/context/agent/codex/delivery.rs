//! Recheck original, metered evidence on every new live effect. Read-only
//! reconciliation never enters this path or gains a second send right.
use super::*;
use std::collections::BTreeSet;

impl Context<'_, '_> {
    pub(in crate::project::work) fn delivery_provenance(
        &mut self,
        dev: &Value,
        change: &Value,
    ) -> Result<()> {
        let grant = key(&change["development_grant"])?;
        let p = &dev["scope"]["model_permit"];
        let policy = v2::experiment::Policy::parse(p).map_err(invalid)?;
        ensure(
            policy.purpose == "delivery"
                && policy.source == "real"
                && change["scope_ref"] == dev["scope_digest"]
                && change["consumed_context_ref"].as_str().is_some_and(sha256)
                && !self.unresolved_agent(grant)?,
            "ineligible",
        )?;
        // No inference enable switch, service key or device secret is needed
        // for verification. Revocation of either signer invalidates new uses.
        experiment::approval_current(&dev["scope"], grant, &dev["scope_digest"])?;
        let rows=self.tx.query("SELECT p.result,s.result,o.result,c.result
            FROM clade.context_requests p
            LEFT JOIN clade.context_requests s ON (p.workspace,p.digest,p.epoch,p.result->>'call_id')=(s.workspace,s.digest,s.epoch,s.result->>'call_id') AND s.result->>'kind'='codex_sent'
            LEFT JOIN clade.context_requests o ON (p.workspace,p.digest,p.epoch,p.result->>'call_id')=(o.workspace,o.digest,o.epoch,o.result->>'call_id') AND o.result->>'kind'='codex_observed'
            LEFT JOIN clade.context_requests c ON (p.workspace,p.digest,p.epoch,p.result->>'call_id')=(c.workspace,c.digest,c.epoch,c.result->>'call_id') AND c.result->>'kind' IN ('consumed','agent_aborted')
            WHERE p.workspace=$1 AND p.digest=$2 AND p.result->>'kind'='agent_requested' ORDER BY p.epoch,p.seq LIMIT 9",
            &[&self.workspace.as_str(),&grant])?;
        let mut calls = Vec::new();
        for row in rows {
            let get = |i: usize| row.get::<_, Option<Value>>(i).unwrap_or_default();
            calls.push([get(0), get(1), get(2), get(3)]);
        }
        replay(dev, change, &calls, &policy)
    }
}

fn replay(
    dev: &Value,
    change: &Value,
    rows: &[[Value; 4]],
    policy: &v2::experiment::Policy,
) -> Result<()> {
    let scope = &dev["scope"];
    let id = &scope["model_policy_ref"];
    let grant = &change["development_grant"];
    let mut ids = BTreeSet::new();
    let mut evidence = BTreeSet::new();
    let attestor = &policy
        .authority
        .as_ref()
        .ok_or_else(|| invalid("ineligible"))?
        .attestor;
    let mut cost = 0u64;
    let mut last = &dev["scope_digest"];
    let mut confirmed = false;
    ensure(
        (1..=8).contains(&rows.len()) && policy.purpose == "delivery" && policy.source == "real",
        "ineligible",
    )?;
    for [req, sent, obs, terminal] in rows {
        let call = key(&req["call_id"])?;
        ensure(
            !confirmed
                && req["development"] == *grant
                && req["permit"] == *id
                && terminal["fence"] == req["fence"]
                && terminal["call_id"] == call
                && terminal["development"] == *grant
                && ids.insert(("call", call)),
            "missing_history",
        )?;
        let aborted = terminal["kind"] == "agent_aborted";
        let termination = &terminal["termination"];
        if sent.is_null() {
            ensure(
                aborted
                    && termination["status"] == "not_sent"
                    && termination["wire_sha256"] == req["wire_sha256"],
                "unresolved_call",
            )?;
            continue;
        }
        let b = &sent["experiment"];
        ensure(
            sent["development"] == *grant
                && sent["permit"] == *id
                && sent["call_id"] == call
                && sent["fence"] == req["fence"]
                && sent["wire_sha256"] == req["wire_sha256"]
                && sent["proxy_key"] == policy.proxy_key
                && b["policy"] == scope["model_permit"]["delivery"]
                && b["scope"] == dev["scope_digest"]
                && b["thread"] == req["thread"]
                && b["draft"] == req["draft"]
                && b["round"] == req["round"]
                && b["previous"] == req["previous"]
                && b["parts"] == proof("delivery_parts", &req["inputs"])?
                && b["reservation"] == req["reserved"]
                && req["reserved"]
                    == json!({"input":policy.input,"output":policy.output,"fee_micros":policy.hold().map_err(invalid)?,"source":"real"}),
            "invalid_receipt",
        )?;
        let cert = if aborted { termination } else { obs };
        let witness = experiment::verify_witness(attestor, key(id)?, &cert["fact"])?;
        ensure(evidence.insert(witness), "invalid_provider_witness")?;
        if aborted && termination["status"] == "not_sent" {
            let f = json!({"status":"not_sent","call_id":call,"body_sha256":sent["body_sha256"],
                "binding":hash(experiment::binding(sent).to_string().as_bytes()),"output_bytes":0});
            ensure(obs.is_null() && termination["fact"] == f, "invalid_receipt")?;
            agent::verify(
                &secret(key(id)?, &sent["proxy_key"])?,
                key(id)?,
                key(&sent["body_sha256"])?,
                &f,
                0,
                key(&termination["tag"])?,
            )
            .map_err(invalid)?;
            continue;
        }
        let fact = validate_fact(sent, cert)?;
        ensure(
            fact["source"] == "real"
                && fact["call_id"] == call
                && ids.insert(("request", key(&cert["fact"]["request"])?))
                && ids.insert(("response", key(&cert["fact"]["response"])?)),
            "invalid_receipt",
        )?;
        cost = cost
            .checked_add(decode::<u64>(fact["fee_micros"].clone())?)
            .ok_or_else(|| invalid("over_budget"))?;
        if aborted {
            ensure(
                termination["status"] == "completed_discarded"
                    && (obs.is_null() || obs["fact"] == fact),
                "unresolved_call",
            )?;
            continue;
        }
        let m = &terminal["manifest"];
        ensure(
            terminal["kind"] == "consumed"
                && fact["status"] == "completed"
                && m["provider"] == fact
                && m["receipt"] == obs["tag"]
                && m["call_id"] == call
                && m["dispatch"] == proof("codex_sent", sent)?
                && m["request"] == proof("agent_request", req)?
                && terminal["consumed"] == proof("consumed", m)?,
            "invalid_receipt",
        )?;
        if req["fence"] == change["fence"] {
            ensure(m["previous"] == *last, "broken_chain")?;
            last = &terminal["consumed"];
            confirmed =
                m["state"]["phase"] == "frozen" && m["state"]["identity"] == change["confirmation"];
        }
    }
    ensure(
        confirmed && *last == change["consumed_context_ref"] && cost <= policy.total,
        "ineligible",
    )
}

#[test]
#[ignore = "temporary keys from CLADE_DELIVERY_VECTOR in a6.test.cjs"]
fn signed_delivery_interop() {
    let v = publication::interop_vector();
    let scope = &v["scope"];
    let record = &v["record"];
    let p = &record["permit"];
    let x = v2::experiment::Policy::parse(p).unwrap();
    let id = proof(v2::experiment::domain(p), p).unwrap();
    assert_eq!(scope["model_policy_ref"], id);
    assert_eq!(proof("scope", scope).unwrap(), record["scope_digest"]);
    experiment::approval_current(
        scope,
        key(&record["development"]).unwrap(),
        &record["scope_digest"],
    )
    .unwrap();
    let intent = &v["intent"];
    let ticket = &intent["context"];
    let req = json!({"call_id":"formal","permit":id,"fence":ticket["fence"],"development":ticket["order"],
        "inputs":[],"round":1,"thread":"logical","previous":record["scope_digest"],"draft":ticket["context"]["draft"],
        "reserved":ticket["context"]["reservation"],"wire_sha256":ticket["wire"]});
    let mark = json!({"development":ticket["order"],"fence":ticket["fence"],"experiment":ticket["context"],
        "wire_sha256":ticket["wire"],"stop_ms":ticket["stop_ms"],"call_id":"formal","body_sha256":intent["body_sha256"],
        "physical_thread":intent["physical_thread"],"physical_turn":intent["physical_turn"],"process":intent["process"],
        "input_bytes":intent["input_bytes"],"proxy_key":x.proxy_key,"permit":id,"marked_ms":1});
    let receipt = &v["receipt"];
    validate_fact(&mark, receipt).unwrap();
    let mut bad = receipt["fact"].clone();
    bad["fee_micros"] = json!(0);
    let signer = &x.authority.as_ref().unwrap().attestor;
    assert!(experiment::verify_witness(signer, &id, &bad).is_err());
    assert!(
        experiment::verify_witness(
            &x.authority.as_ref().unwrap().verifier,
            &id,
            &receipt["fact"]
        )
        .is_err()
    );
    let development = json!({"scope":scope,"scope_digest":record["scope_digest"]});
    let confirmation = json!({"draft":req["draft"]});
    let manifest = json!({"call_id":"formal","provider":receipt["fact"],"receipt":receipt["tag"],"dispatch":proof("codex_sent",&mark).unwrap(),
        "request":proof("agent_request",&req).unwrap(),"previous":record["scope_digest"],"state":{"phase":"frozen","identity":confirmation}});
    let consumed = proof("consumed", &manifest).unwrap();
    let terminal = json!({"manifest":manifest,"consumed":consumed,"kind":"consumed","development":ticket["order"],"fence":req["fence"],"call_id":"formal"});
    let change = json!({"fence":req["fence"],"development_grant":ticket["order"],"consumed_context_ref":consumed,"confirmation":confirmation});
    let row = [req, mark, receipt.clone(), terminal];
    let check = |rows: &[[Value; 4]]| replay(&development, &change, rows, &x);
    check(std::slice::from_ref(&row)).unwrap();
    assert!(check(&[row.clone(), row.clone()]).is_err());
    for i in 0..4 {
        let mut altered = row.clone();
        altered[i] = Value::Null;
        assert!(check(&[altered]).is_err());
    }
}
