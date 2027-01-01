use super::*;
use release::{
    Artifact, Build, Eligibility, Merged, Operation, Preview, Reason, Recheck, Source as Delivery,
};
fn issue(p: &Pair, r: &Request) -> Signed<Receipt> {
    let key = p.key(r.action.actor());
    let f = p.client().issue(r, key, &p.gateway(), clock).unwrap();
    assert_eq!(p.client().reconcile(r, key, &p.gateway()).unwrap(), f);
    f
}
fn direct(p: &Pair, r: &Request) -> Result<Vec<u8>> {
    p.gateway()
        .send(&encode(&p.sign(Role::Controller, r)).unwrap())
}
#[test]
fn a4_post_merge_independent_authority_and_limited_read() {
    let p = Pair::new(GitAlgorithm::Sha1, h("policy"));
    let (r, f, m, mut decision) = merge(&p);
    let g = p.gateway();
    let Target::Merge(t) = &r.action else {
        panic!()
    };
    let grant = Recheck {
        proposal: t.proposal.clone(),
        merged: m.clone(),
        receipt: digest("receipt", &f).unwrap(),
        invocation: h("new"),
        expires_at: p.now + 120000,
    };
    for i in 0..4 {
        let mut x = grant.clone();
        match i {
            0 => x.merged.parents.reverse(),
            1 => x.merged.tree = t.proposal.local.base_tree.clone(),
            2 => x.receipt = h("wrong"),
            _ => x.expires_at += 900000,
        }
        assert!(g.authorize_recheck(p.sign(Role::Admin, x)).is_err())
    }
    let late = p.now + 90000000;
    let mut future = grant.clone();
    future.expires_at = late + 30000;
    assert!(late > r.expires_at + 86400000);
    future
        .allowed(&p.b, (&r, &f), &m.commit, true, false, late)
        .unwrap();
    assert!(
        future
            .allowed(&p.b, (&r, &f), &m.commit, true, true, late)
            .is_err()
    );
    assert!(
        future
            .allowed(&p.b, (&r, &f), &m.commit, false, false, late)
            .is_err()
    );
    let q = grant.request(&p.b, p.now).unwrap();
    assert!(direct(&p, &q).is_err());
    assert!(
        g.authorize_recheck(p.sign(Role::Permit, grant.clone()))
            .is_err()
    );
    g.authorize_recheck(p.sign(Role::Admin, grant.clone()))
        .unwrap();
    let mut wrong = q.clone();
    wrong.inputs[0] = h("wrong");
    assert!(direct(&p, &wrong).is_err());
    let proof = issue(&p, &q);
    let (result, log) = g.reverified(&grant.invocation).unwrap();
    result
        .inspect(
            &p.b,
            p.key(Role::Verify),
            &q,
            &proof,
            &log,
            clock().unwrap(),
        )
        .unwrap();
    assert!(
        result
            .inspect(
                &p.b,
                p.key(Role::Verify),
                &q,
                &proof,
                b"fake",
                clock().unwrap()
            )
            .is_err()
    );
    assert!(
        g.authorize_recheck(p.sign(Role::Admin, grant.clone()))
            .is_err()
    );
    let mut next = grant;
    next.invocation = h("newer");
    g.authorize_recheck(p.sign(Role::Admin, next.clone()))
        .unwrap();
    g.change_base(t.proposal.local.head.clone()).unwrap();
    assert!(direct(&p, &next.request(&p.b, p.now).unwrap()).is_err());
    g.change_base(m.commit).unwrap();
    decision.dismissed = true;
    g.dismiss(&p.sign(Role::Read, decision)).unwrap();
    assert!(direct(&p, &next.request(&p.b, p.now).unwrap()).is_err());
    g.revoke().unwrap();
    assert!(direct(&p, &next.request(&p.b, p.now).unwrap()).is_err());
    assert_eq!(
        p.client().reconcile(&q, p.key(Role::Verify), &g).unwrap(),
        proof
    );
}
fn build(p: &Pair, m: &Merged, platform: &str) -> Artifact {
    let b = Build {
        merge: m.commit.clone(),
        tree: m.tree.clone(),
        build_policy: h("build"),
        platform: platform.into(),
        toolchain: h("toolchain"),
        lock: h("lock"),
        profile_ref: h(platform),
        spec_ref: h("suite"),
        inputs: vec![h("log")],
    };
    let request = |k: &Build| {
        Request::prepare(
            &p.b,
            Target::Build(k.clone()),
            k.key().unwrap(),
            digest("merged", m).unwrap(),
            k.inputs.clone(),
            p.now..p.now + 120000,
        )
        .unwrap()
    };
    let mut bad = b.clone();
    bad.tree = m.parents[0].clone();
    assert!(direct(p, &request(&bad)).is_err());
    let receipt = issue(p, &request(&b));
    let package = p.gateway().artifact(&b.key().unwrap()).unwrap();
    package
        .inspect(&p.b, p.key(Role::Artifact), p.key(Role::Build), &b, m)
        .unwrap();
    assert!(
        package
            .body
            .proof
            .fetch(&p.b, p.key(Role::Build), &b, b"different")
            .is_err()
    );
    let a = package.body.proof.body;
    receipt
        .matches(&a, std::slice::from_ref(&a.evidence))
        .unwrap();
    a
}
fn source(p: &Pair, name: &str, a: &Artifact) -> Delivery {
    let s = Delivery {
        delivery: name.into(),
        artifact: a.clone(),
        appendix: h(name),
        design: h("design"),
        epoch: 1,
        policy: p.b.policy.clone(),
        paths: h("paths"),
    };
    p.gateway()
        .allow_source(p.sign(Role::Admin, s.clone()))
        .unwrap();
    s
}
fn preview(p: &Pair, src: &Delivery, action: Deploy, previous: &str) -> Operation {
    let a = &src.artifact;
    let (environment, target_id) = if action == Deploy::Stage {
        ("preview", "stage")
    } else {
        ("release", "isolated")
    };
    let state = p.gateway().state_ref(environment, target_id).unwrap();
    let plan = Preview {
        state_ref: state.clone(),
        artifact: a.clone(),
        environment: environment.into(),
        target_id: target_id.into(),
        previous: previous.into(),
        resources: vec!["app".into()],
    };
    let mut changes = BTreeMap::from([("app".into(), "delete".into())]);
    assert!(plan.inspect(&changes).is_err());
    changes.insert("app".into(), "update".into());
    let proof = plan.inspect(&changes).unwrap();
    let r = Request::prepare(
        &p.b,
        Target::Preview(plan),
        a.key.clone(),
        state,
        vec![a.evidence.clone()],
        p.now..p.now + 120000,
    )
    .unwrap();
    issue(p, &r)
        .matches(&changes, std::slice::from_ref(&proof))
        .unwrap();
    Operation {
        schema: "operation.v2".into(),
        workspace: p.b.workspace.clone(),
        repo_id: p.b.repo_id.clone(),
        intent: digest("intent", &(&r.intent, action)).unwrap(),
        action,
        environment: environment.into(),
        target_id: target_id.into(),
        previous: previous.into(),
        delivery_id: src.delivery.clone(),
        m: a.build.merge.clone(),
        k: a.key.clone(),
        artifact: a.sha256.clone(),
        profile_ref: a.build.profile_ref.clone(),
        spec_ref: a.build.spec_ref.clone(),
        input_evidence_refs: vec![a.evidence.clone(), proof],
        source_appendix_ref: (action != Deploy::Stage).then(|| src.appendix.clone()),
        policy_digest: p.b.policy.clone(),
        expires_ms: r.expires_at,
    }
}
fn install(p: &Pair, op: &Operation, passed: bool) {
    let g = p.gateway();
    let r = op.request(&p.b, p.now).unwrap();
    g.preflight(op).unwrap();
    assert!(
        serde_json::from_value::<clade_engine::delivery::Operation>(
            serde_json::to_value(op).unwrap()
        )
        .is_err()
    );
    assert!(direct(p, &r).is_err());
    g.approve(p.sign(Role::Permit, op.clone())).unwrap();
    let fact = issue(p, &r);
    let (i, results) = g.installation(&op.intent).unwrap();
    fact.matches(&i.body, std::slice::from_ref(&i.body.result_evidence_ref))
        .unwrap();
    let (pointer, bytes) = g.readback(&op.environment, &op.target_id).unwrap();
    let check = |a: &Operation, tests: &[String]| {
        i.inspect(
            &p.b,
            p.key(a.role()),
            a,
            (&pointer, &bytes),
            (&results, tests),
            p.now..=clock().unwrap(),
        )
    };
    assert_eq!(check(op, &["smoke".into()]), Ok(passed));
    assert!(check(op, &["other".into()]).is_err());
    let mut other = op.clone();
    other.profile_ref = h("other");
    assert!(check(&other, &["smoke".into()]).is_err());
}
#[test]
fn a4_only_exact_build_and_accepted_predecessor() {
    for revoke in [false, true] {
        let p = Pair::new(GitAlgorithm::Sha256, h("policy"));
        let (_, _, m, _) = merge(&p);
        let g = p.gateway();
        let a = build(&p, &m, "linux");
        let b = build(&p, &m, "arm");
        assert_ne!(a.key, b.key);
        assert!(
            g.artifact(&b.key)
                .unwrap()
                .inspect(
                    &p.b,
                    p.key(Role::Artifact),
                    p.key(Role::Build),
                    &a.build,
                    &m
                )
                .is_err()
        );
        assert_eq!(g.artifact(&a.key).unwrap().body.proof.body, a);
        let old = source(&p, "old", &a);
        let new = source(&p, "new", &b);
        let stage = preview(&p, &old, Deploy::Stage, "empty");
        for i in 0..5 {
            let mut x = stage.clone();
            match i {
                0 => x.input_evidence_refs[1] = h("publish-ref"),
                1 => x.previous = "other".into(),
                2 => x.environment = "release".into(),
                3 => x.artifact = b.sha256.clone(),
                _ => x.profile_ref = b.build.profile_ref.clone(),
            }
            assert!(g.approve(p.sign(Role::Permit, x)).is_err());
        }
        let promote = preview(&p, &old, Deploy::Promote, "empty");
        assert!(g.preflight(&promote).is_err());
        install(&p, &stage, true);
        install(&p, &promote, true);
        let drift = preview(&p, &new, Deploy::Stage, "old");
        install(&p, &drift, true);
        assert!(g.preflight(&stage).is_err());
        let event = |seq, reason| {
            p.sign(
                Role::Admin,
                Eligibility {
                    delivery: "old".into(),
                    reason,
                    actor: "Admin".into(),
                    epoch: 1,
                    time: clock().unwrap(),
                    seq,
                },
            )
        };
        assert!(g.event(event(2, Reason::BaselineAdvanced)).is_err());
        g.event(event(1, Reason::BaselineAdvanced)).unwrap();
        g.observe_smoke(1).unwrap();
        let promote_new = preview(&p, &new, Deploy::Promote, "old");
        let mut duplicate = promote_new.clone();
        duplicate.intent = h("second");
        g.approve(p.sign(Role::Permit, duplicate.clone())).unwrap();
        install(&p, &promote_new, false);
        let back = preview(&p, &old, Deploy::Rollback, "new");
        g.preflight(&back).unwrap();
        for i in 0..4 {
            let mut bad = back.clone();
            match i {
                0 => bad.source_appendix_ref = Some(new.appendix.clone()),
                1 => bad.spec_ref = h("other"),
                2 => bad.k = b.key.clone(),
                _ => bad.profile_ref = b.build.profile_ref.clone(),
            }
            assert!(g.preflight(&bad).is_err())
        }
        g.observe_smoke(0).unwrap();
        if revoke {
            g.approve(p.sign(Role::Permit, back.clone())).unwrap();
            g.event(event(2, Reason::Revoked)).unwrap();
            assert!(direct(&p, &back.request(&p.b, p.now).unwrap()).is_err());
            assert_eq!(g.readback("release", "isolated").unwrap().0, "new");
        } else {
            install(&p, &back, true);
            assert!(direct(&p, &duplicate.request(&p.b, p.now).unwrap()).is_err());
            assert_eq!(g.readback("release", "isolated").unwrap().0, "old");
        }
    }
}
