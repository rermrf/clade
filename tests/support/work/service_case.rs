//! G3 handoff + actual Local verification and a separate browser signature.
//! The additional v2 mapping is confined to this isolated contract pair.
#[path = "../service_pair.rs"]
mod pair;
use super::Lab;
use clade_engine::project::{
    AcceptanceSpec, EvidenceSet, Inputs, ProjectProfile, Record, Registry, Stage, Verification,
    service::{hosted::*, *},
};
use clade_store::service::local::{Calls, Chain};
use pair::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub fn continue_signed(lab: &mut Lab, raw: Vec<u8>) {
    let row=lab.db.query_one("SELECT w.bundle,w.digest,d.bundle,d.digest,s.record,s.reference FROM clade.work_orders w
 JOIN clade.work_reviews v ON v.digest=w.digest JOIN clade.work_orders d ON d.digest=w.bundle->>'development_digest'
 JOIN clade.change_sets s ON s.digest=d.digest AND s.reference=w.bundle->>'publication'
 WHERE w.action='submit_pr' AND v.ceremony IS NOT NULL AND d.action='develop'",&[]).unwrap();
    let card: Value = row.get(0);
    let d: Value = row.get(2);
    let change: Value = row.get(4);
    let c = &change["body"];
    let candidate = &card["target"]["candidate"];
    let text = |v: &Value| v.as_str().unwrap().to_owned();
    let reg: Record<Registry> = serde_json::from_value(lab.registry.clone()).unwrap();
    let profile: Record<ProjectProfile> = serde_json::from_value(
        lab.query("profile.get", json!({"reference":lab.proposal["profile"]}))["record"].clone(),
    )
    .unwrap();
    let spec: Record<AcceptanceSpec> = serde_json::from_value(
        lab.query("acceptance.get", json!({"reference":lab.proposal["spec"]}))["record"].clone(),
    )
    .unwrap();
    assert_eq!(d["scope"]["mode"], "local");
    assert_eq!(card["disclosure"]["head"], candidate["head"]);
    let mut files = c["entries"].clone();
    for file in files.as_array_mut().unwrap() {
        for side in ["before", "after"] {
            if let Some(meta) = file.get_mut(side) {
                let locator = meta.as_object_mut().unwrap().remove("content").unwrap();
                assert_eq!(locator["sha256"], meta["sha256"]);
                assert_eq!(locator["bytes"], meta["bytes"]);
            }
        }
    }
    let local = Local {
        order: "work-1".into(),
        source_ref: text(&d["scope"]["editor"]["snapshot"]["source_ref"]),
        development: row.get(3),
        change: row.get(5),
        acceptance: spec.reference().unwrap().digest,
        policy: reg.reference().unwrap().digest,
        base: serde_json::from_value(d["base"].clone()).unwrap(),
        base_tree: serde_json::from_value(c["base_tree"].clone()).unwrap(),
        head: serde_json::from_value(candidate["head"].clone()).unwrap(),
        tree: serde_json::from_value(c["candidate_tree"].clone()).unwrap(),
        diff: text(&c["diff_digest"]),
        files: serde_json::from_value(files).unwrap(),
        author: text(&d["author"]),
        device: text(&c["device"]),
        model: "scripted".into(),
        signer: "merger".into(),
    };
    let pair = Pair::new(local.head.algorithm, local.policy.clone());
    assert!(pair.dir.path().is_dir());
    local.validate(&pair.b).unwrap();
    let history = |lab: &mut Lab| {
        lab.db.query_one("SELECT jsonb_agg(jsonb_build_array(i.action,i.intent,i.request,r.digest,r.result) ORDER BY i.action) FROM clade.publication_intents i JOIN clade.publication_receipts r USING(workspace,intent)",&[]).unwrap().get::<_,Value>(0)
    };
    let before = history(lab);
    let legs = before.as_array().unwrap();
    assert_eq!(legs.len(), 3);
    let verified = legs.iter().find(|f| f[0] == "verify").unwrap();
    let evidence: Record<EvidenceSet> =
        serde_json::from_value(verified[4]["record"].clone()).unwrap();
    let inputs: Inputs = serde_json::from_value(verified[2]["inputs"].clone()).unwrap();
    let logs = BTreeMap::from([(
        evidence.body.statement.results[0]
            .log_ref
            .as_str()
            .to_owned(),
        raw,
    )]);
    let excluded = vec![
        local.author.clone().try_into().unwrap(),
        local.device.clone().try_into().unwrap(),
    ];
    let verify = |record: &Record<EvidenceSet>, inputs: &Inputs, q: Option<&Proposal>| {
        let role = if q.is_some() { Role::Ci } else { Role::Verify };
        let att = pair.sign(
            role,
            Attestation {
                statement: record.statement_digest().unwrap(),
                invocation: inputs.invocation_id.as_str().into(),
                subject: inputs.subject_facts.clone(),
                job_secrets: vec![],
                clean_tree: local.tree.clone(),
                diff: local.diff.clone(),
            },
        );
        let verification = Verification {
            registry: &reg,
            profile: &profile,
            spec: &spec,
            expected: inputs,
            excluded_principals: &excluded,
            now_ms: pair.now,
            deadline_ms: verified[2]["expires_ms"].as_u64().unwrap(),
        };
        let check = |a: &Signed<Attestation>, l: &BTreeMap<String, Vec<u8>>| {
            Evidence {
                attestation: a,
                logs: l,
            }
            .verify(&pair.b, pair.key(role), &local, q, &verification, record)
        };
        assert!(check(&att, &BTreeMap::new()).is_err());
        let mut leak = att.body.clone();
        leak.job_secrets.push("proof-key".into());
        assert!(check(&pair.sign(role, leak), &logs).is_err());
        check(&att, &logs).unwrap()
    };
    let verification = verify(&evidence, &inputs, None);
    let review = legs.iter().find(|f| f[0] == "review").unwrap();
    assert_eq!(review[4]["blocking"], false);
    assert_eq!(
        candidate["review"],
        clade_engine::project::digest("review", &review[4]).unwrap()
    );
    let observations = review[4]["observations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| Finding {
            path: text(&x["path"]),
            sha256: text(&x["sha256"]),
            log_sha256: text(&x["log_sha256"]),
            offset: x["offset"].as_u64().unwrap(),
            blocking: x["decision"] != "clear",
        })
        .collect();
    let review_logs = local
        .files
        .iter()
        .map(|x| {
            (
                x.path.clone(),
                format!("synthetic review {}", x.after.sha256).into_bytes(),
            )
        })
        .collect();
    let reviewed = pair
        .sign(
            Role::Review,
            Review {
                subject: digest("local", &local).unwrap(),
                session: text(&review[4]["session"]),
                observations,
            },
        )
        .inspect(
            &pair.b,
            pair.key(Role::Review),
            &local,
            &text(&review[1]),
            &review_logs,
        )
        .unwrap();
    let manifests=lab.db.query("SELECT result->'manifest' FROM clade.context_requests WHERE digest=$1 AND epoch=$2 AND result->>'kind'='consumed' ORDER BY seq",&[&local.development,&c["fence"]["epoch"].as_i64().unwrap()]).unwrap().into_iter().map(|r|r.get::<_,Value>(0)).collect::<Vec<_>>();
    assert_eq!(manifests.len(), 4);
    let calls = Calls::Legacy {
        development: &d,
        change: c,
        manifests: &manifests,
    };
    let chain = Chain {
        permit_ref: text(&d["scope"]["model_policy_ref"]),
        calls: manifests
            .iter()
            .map(|m| digest("consumed", m).unwrap())
            .collect(),
        review: reviewed.proof().into(),
        verification: verification.proof().into(),
        local_intents: legs.iter().map(|f| text(&f[1])).collect(),
        stages: profile
            .body
            .selected
            .handlers
            .iter()
            .map(|h| text(&json!(h.stage)))
            .collect(),
        trust_root: pair.b.reference().unwrap(),
        until: evidence.body.statement.valid_until_ms,
        local: local.clone(),
    };
    let mapping = Mapping {
        source_ref: local.source_ref.clone(),
        repository_id: 701,
        installation: 702,
        author: 703,
        reviewer: 705,
        check_app: 704,
        protection: h("policy"),
        build_policy: h("build"),
        preview: "isolated-preview".into(),
    };
    let s = pair.submit(&chain, calls, &reviewed, &verification, mapping, row.get(1));
    let nonce = h("read-snapshot");
    let pages = pair.gateway().pages(&nonce, 1).unwrap();
    let p = proposal(
        &pair.b,
        &s,
        1,
        &nonce,
        &pages,
        pair.key(Role::Read),
        pair.now,
    )
    .unwrap();
    let q = p.q().unwrap();
    // Offline CI protocol vector over the protected execution log. It never
    // becomes an independent real CI execution or a product receipt.
    let mut ci = inputs.clone();
    ci.stage = Stage::Pr;
    ci.subject_facts = q.clone();
    ci.invocation_id = h("ci").try_into().unwrap();
    ci.previous_evidence = vec![chain.verification.clone()];
    let mut rec = evidence.clone();
    rec.id = ci.invocation_id.clone();
    rec.body.statement.inputs = ci.clone();
    rec.body.attestation_ref = rec.id.clone();
    let proof = verify(&rec, &ci, Some(&p));
    let run = pair.sign(
        Role::Check,
        CheckRun {
            id: 9,
            app: 704,
            name: "clade/verify-v2".into(),
            head: local.head.clone(),
            q: q.clone(),
            proof: proof.proof().into(),
            passed: true,
        },
    );
    let decision = pair.sign(
        Role::Read,
        Decision {
            check: run.body.clone(),
            review_id: 10,
            reviewer: 705,
            approved: true,
            dismissed: false,
            after_check: 9,
            review_head: local.head.clone(),
        },
    );
    pair.gateway()
        .post_check(&p, &run, &decision, &proof)
        .unwrap();
    assert_eq!(history(lab), before);
    assert_eq!(lab.count("change_sets"), 1);
    assert_eq!(lab.count("publication_intents"), 3);
    assert_eq!(
        lab.db
            .query_one(
                "SELECT bundle FROM clade.work_orders WHERE digest=$1",
                &[&chain.local.development]
            )
            .unwrap()
            .get::<_, Value>(0),
        d
    );
    println!(
        "PASS: G5 signed Local continuation H={} N={} Q={q}, immutable development + three local intents, cold verification and synthetic CI contract",
        local.head.value.as_str(),
        p.number
    );
}
