#[path = "service/meter.rs"]
mod billing;
#[path = "service/release.rs"]
mod deployments;
#[path = "../../../tests/support/service_pair.rs"]
mod pair;
use billing::*;
use clade_engine::project::{
    GitAlgorithm, Origin,
    candidate::{hash, hex},
    service::{
        hosted::*,
        inference::*,
        release::{self, Action as Deploy},
        *,
    },
};
use clade_store::service::{
    gateway::*,
    local::*,
    meter::{Account, Active, Input, Meter, Observation, Phase},
    *,
};
use hmac::{Hmac, KeyInit, Mac};
use pair::*;
use sha2::Sha256;
use std::collections::BTreeMap;
type Result<T> = std::result::Result<T, &'static str>;

fn local(alg: GitAlgorithm) -> Local {
    let files = ["a.rs", "b.rs"]
        .into_iter()
        .map(|p| Entry {
            path: p.into(),
            mode: "100644".into(),
            op: "add".into(),
            before: None,
            after: Blob {
                blob_oid: alg.object("blob", p.as_bytes()),
                sha256: h(p),
                bytes: 4,
                mode: "100644".into(),
            },
        })
        .collect();
    let mut l = Local {
        order: "work".into(),
        source_ref: "source".into(),
        development: h("dev"),
        change: h("seal"),
        acceptance: h("suite"),
        policy: h("policy"),
        base: alg.object("commit", b"B"),
        base_tree: alg.object("tree", b"B"),
        head: alg.object("commit", b"H"),
        tree: alg.object("tree", b"T"),
        diff: String::new(),
        files,
        author: "author".into(),
        device: "device".into(),
        model: "model".into(),
        signer: "approver".into(),
    };
    l.diff = l.diff_digest("local-books").unwrap();
    l
}
fn mapping() -> Mapping {
    Mapping {
        source_ref: "source".into(),
        repository_id: 701,
        installation: 702,
        author: 703,
        check_app: 704,
        reviewer: 705,
        protection: h("protection"),
        build_policy: h("build"),
        preview: "stage".into(),
    }
}
fn attestation(p: &Pair, l: &Local, q: Option<&Proposal>) -> Signed<Attestation> {
    let subject = q
        .map(|x| x.q().unwrap())
        .unwrap_or(digest("local", l).unwrap());
    let until = p.now + 600000;
    let role = if q.is_some() { Role::Ci } else { Role::Verify };
    let statement = digest(
        "fixture_check",
        &(
            digest("local", l).unwrap(),
            &l.acceptance,
            &subject,
            h("exit:0"),
            until,
        ),
    )
    .unwrap();
    p.sign(
        role,
        Attestation {
            statement,
            invocation: h(&subject),
            subject,
            job_secrets: vec![],
            clean_tree: l.tree.clone(),
            diff: l.diff.clone(),
        },
    )
}
fn evidence(p: &Pair, l: &Local, q: Option<&Proposal>) -> Verified {
    let att = attestation(p, l, q);
    Verified::vector(&p.b, p.key(att.role), l, q, &att, b"exit:0", p.now + 600000).unwrap()
}
fn chain(p: &Pair, m: &Meter<'_>) -> (Chain, ModelPermit, Reviewed, Verified) {
    let l = local(p.b.format);
    let permit = permit_for(p, &l);
    let data = Data::new(p, permit.clone());
    data.start(p, m);
    let request = data.send(m);
    let consumption = accept(p, &data, m, &request).consumption.unwrap();
    let reviewed = reviewed(p, &l);
    let verified = evidence(p, &l, None);
    let chain = fixture_chain(p, l, &permit, &reviewed, verified.proof(), consumption);
    (chain, permit, reviewed, verified)
}
fn reviewed(p: &Pair, l: &Local) -> Reviewed {
    let logs = l
        .files
        .iter()
        .map(|e| (e.path.clone(), e.path.as_bytes().to_vec()))
        .collect();
    let review = Review {
        session: h("fresh"),
        subject: digest("local", l).unwrap(),
        observations: l
            .files
            .iter()
            .map(|e| Finding {
                path: e.path.clone(),
                offset: 1,
                sha256: e.after.sha256.clone(),
                blocking: false,
                log_sha256: h(&e.path),
            })
            .collect(),
    };
    p.sign(Role::Review, review)
        .inspect(&p.b, p.key(Role::Review), l, &h("fresh"), &logs)
        .unwrap()
}
fn fixture_chain(
    p: &Pair,
    l: Local,
    permit: &ModelPermit,
    reviewed: &Reviewed,
    verified: &str,
    consumption: String,
) -> Chain {
    Chain {
        local: l,
        permit_ref: digest("model_permit", &permit).unwrap(),
        calls: vec![consumption],
        review: reviewed.proof().into(),
        verification: verified.into(),
        local_intents: vec![h("mat"), h("review"), h("verify")],
        stages: vec!["candidate".into(), "pr".into()],
        trust_root: p.b.reference().unwrap(),
        until: p.now + 600000,
    }
}
fn metered<'a>(p: &'a Pair, meter: &'a Meter<'a>, permit: &'a ModelPermit) -> Calls<'a> {
    Calls::Metered {
        meter,
        permit,
        proxy: p.key(Role::Proxy),
        provider: p.key(Role::Provider),
    }
}
fn published(p: &Pair) -> (Submission, Proposal) {
    let bank = Bank::new(p);
    let m = bank.meter(p);
    let (f, permit, review, verified) = chain(p, &m);
    let s = p.submit(
        &f,
        metered(p, &m, &permit),
        &review,
        &verified,
        mapping(),
        h("signed"),
    );
    let nonce = h("nonce");
    let pages = p.gateway().pages(&nonce, 1).unwrap();
    let q = proposal(&p.b, &s, 1, &nonce, &pages, p.key(Role::Read), p.now).unwrap();
    (s, q)
}
#[test]
fn a1_a2_submission_is_append_only_pages_and_separate_review() {
    for alg in [GitAlgorithm::Sha1, GitAlgorithm::Sha256] {
        let p = Pair::new(alg, h("policy"));
        let bank = Bank::new(&p);
        let meter = bank.meter(&p);
        let (f, permit, reviewed, verified) = chain(&p, &meter);
        let l = &f.local;
        let m = p.sign(Role::Admin, mapping());
        let consent = p.sign(
            Role::Submit,
            f.consent(&p.b, &m.body, h("signed"), p.now + 60000)
                .unwrap(),
        );
        let guard = |current: &Chain, grant: &ModelPermit, c: &Signed<Consent>| {
            Continuation {
                binding: &p.b,
                frozen: &f,
                current,
                calls: metered(&p, &meter, grant),
                reviewed: &reviewed,
                verified: &verified,
                mapping: &m,
                consent: c,
                admin: p.key(Role::Admin),
                signer: p.key(Role::Submit),
            }
            .fixture(clock().unwrap())
        };
        guard(&f, &permit, &consent).unwrap();
        for i in 0..5 {
            let mut wrong = f.clone();
            match i {
                0 => wrong.local.head = alg.object("commit", b"X"),
                1 => wrong.stages.clear(),
                2 => wrong.calls.clear(),
                3 => wrong.local.author = "other".into(),
                _ => wrong.until = p.now,
            }
            assert!(guard(&wrong, &permit, &consent).is_err());
        }
        let mut other = consent.body.clone();
        other.submission.mapping.installation += 1;
        assert!(guard(&f, &permit, &p.sign(Role::Submit, other)).is_err());
        let mut altered = permit.clone();
        altered.purpose = Purpose::Delivery;
        assert!(guard(&f, &altered, &consent).is_err());
        assert_eq!(p.gateway().counts().unwrap(), (0, 0));
        let s = p.submit(
            &f,
            metered(&p, &meter, &permit),
            &reviewed,
            &verified,
            mapping(),
            h("signed"),
        );
        let nonce = h("n");
        let pages = p.gateway().pages(&nonce, 1).unwrap();
        let parse =
            |rows: &[Signed<Page>]| proposal(&p.b, &s, 1, &nonce, rows, p.key(Role::Read), p.now);
        assert!(parse(&pages[..1]).is_err());
        for fault in 0..10 {
            let mut bad = pages.clone();
            let mut x = bad[1].body.clone();
            match fault {
                0 => x.snapshot = h("other"),
                1 => x.cursor = 1,
                2 => x.pulls[0].head = l.base.clone(),
                3 => x.pulls[0].base = l.head.clone(),
                4 => x.mapping.installation += 1,
                5 => x.protected = false,
                6 => x.files[0].mode = "100755".into(),
                7 => x.pulls[0].open = false,
                8 => x.pulls.push(x.pulls[0].clone()),
                _ => x.files[0].after.sha256 = h("other"),
            }
            bad[1] = p.sign(Role::Read, x);
            assert!(parse(&bad).is_err());
        }
        assert_eq!(parse(&pages).unwrap().number, 42);
        let logs = l
            .files
            .iter()
            .map(|e| (e.path.clone(), e.path.as_bytes().to_vec()))
            .collect();
        let review = Review {
            session: h("fresh"),
            subject: digest("local", l).unwrap(),
            observations: l
                .files
                .iter()
                .map(|e| Finding {
                    path: e.path.clone(),
                    offset: 1,
                    sha256: e.after.sha256.clone(),
                    blocking: false,
                    log_sha256: h(&e.path),
                })
                .collect(),
        };
        let inspect =
            |r: Signed<Review>| r.inspect(&p.b, p.key(Role::Review), l, &h("fresh"), &logs);
        assert!(inspect(p.sign(Role::Review, review.clone())).is_ok());
        assert!(inspect(p.sign(Role::Proxy, review.clone())).is_err());
        for fault in 0..4 {
            let mut r = review.clone();
            match fault {
                0 => r.observations[0].blocking = true,
                1 => r.session = h("old"),
                2 => r.observations.clear(),
                _ => r.observations[0].offset = 4,
            }
            assert!(inspect(p.sign(Role::Review, r)).is_err())
        }
        let mut mixed = p.b.clone();
        mixed.roles.get_mut(&Role::Review).unwrap().id = l.author.clone();
        assert!(l.validate(&mixed).is_err());
        let req = Request::prepare(
            &p.b,
            Target::Verify(l.clone()),
            h("material"),
            h("state"),
            vec![h("a.rs")],
            p.now..p.now + 1000,
        )
        .unwrap();
        let read = Materials::issue(
            &p.b,
            &p.sign(Role::Controller, req.clone()),
            p.key(Role::Controller),
            req.expires_at,
            p.now,
        )
        .unwrap();
        let mut b = p.b.clone();
        b.instance = "different".into();
        let mut wrong = req.clone();
        wrong.service_binding_ref = b.reference().unwrap();
        wrong.check(&b, p.now).unwrap();
        let pool = BTreeMap::from([(h("a.rs"), b"a.rs".to_vec())]);
        assert!(read.read(p.key(Role::Verify), &req, p.now, &pool).is_ok());
        assert!(
            read.read(p.key(Role::Verify), &wrong, p.now, &pool)
                .is_err()
        );
        assert!(read.read(p.key(Role::Proxy), &req, p.now, &pool).is_err());
        assert!(
            read.read(p.key(Role::Verify), &req, req.expires_at, &pool)
                .is_err()
        );
        assert!(
            read.read(p.key(Role::Verify), &req, p.now, &BTreeMap::new())
                .is_err()
        );
    }
}
#[test]
fn a1_webhook_signature_is_only_a_hint() {
    let mut p = Pair::new(GitAlgorithm::Sha1, h("policy"));
    let k = Key::new([77; 32]);
    p.b.roles.get_mut(&Role::Hook).unwrap().fingerprint = k.fingerprint();
    let (s, q) = published(&p);
    let raw = encode(&Hint {
        installation: 702,
        repository_id: 701,
        number: 42,
        head: q.local.head.clone(),
    })
    .unwrap();
    let mut mac = Hmac::<Sha256>::new_from_slice(&[77; 32]).unwrap();
    mac.update(&raw);
    let tag = format!("sha256={}", hex(&mac.finalize().into_bytes()));
    let delivery = uuid::Uuid::new_v4().to_string();
    let call = |signature: &str| p.client().notification(&delivery, &raw, signature, &k, &q);
    assert!(call("invalid").is_err());
    assert_eq!(call(&tag), Ok(true));
    assert_eq!(call(&tag), Ok(false));
    assert_eq!(p.gateway().counts().unwrap(), (2, 2));
    let mut different = q.clone();
    different.number = 43;
    let x = encode(&Hint {
        installation: 702,
        repository_id: 701,
        number: 43,
        head: q.local.head.clone(),
    })
    .unwrap();
    let mut mac = Hmac::<Sha256>::new_from_slice(&[77; 32]).unwrap();
    mac.update(&x);
    let tag = format!("sha256={}", hex(&mac.finalize().into_bytes()));
    assert_eq!(
        p.client().notification(&delivery, &x, &tag, &k, &different),
        Err("conflict")
    );
    let n = h("active-read");
    proposal(
        &p.b,
        &s,
        1,
        &n,
        &p.gateway().pages(&n, 1).unwrap(),
        p.key(Role::Read),
        p.now,
    )
    .unwrap();
}
struct Approved {
    q: Proposal,
    decision: Signed<Decision>,
    run: Signed<CheckRun>,
    proof: String,
}
fn checked(p: &Pair) -> Approved {
    let (_, q) = published(p);
    let ci = evidence(p, &q.local, Some(&q));
    let run = p.sign(
        Role::Check,
        CheckRun {
            id: 18,
            app: 704,
            name: "clade/verify-v2".into(),
            head: q.local.head.clone(),
            q: q.q().unwrap(),
            proof: ci.proof().into(),
            passed: true,
        },
    );
    let decision = p.sign(
        Role::Read,
        Decision {
            check: run.body.clone(),
            review_id: 21,
            reviewer: 705,
            approved: true,
            dismissed: false,
            after_check: 18,
            review_head: q.local.head.clone(),
        },
    );
    for i in 0..6 {
        let mut d = decision.body.clone();
        match i {
            0 => d.dismissed = true,
            1 => d.reviewer = 703,
            2 => d.check.app = 707,
            3 => d.after_check = 17,
            4 => d.check.q = h("old"),
            _ => d.check.proof = h("other"),
        }
        let forged = p.sign(Role::Check, d.check.clone());
        assert!(
            p.gateway()
                .post_check(&q, &forged, &p.sign(Role::Read, d), &ci)
                .is_err()
        );
    }
    let proof = p.gateway().post_check(&q, &run, &decision, &ci).unwrap();
    Approved {
        q,
        decision,
        run,
        proof,
    }
}
fn permit(
    p: &Pair,
    a: &Approved,
    generation: u64,
    old: Option<String>,
) -> (Signed<Permit>, Request) {
    let expires_ms = p.now + 300000;
    let t = Permit {
        proposal: a.q.clone(),
        evidence: a.proof.clone(),
        generation,
        approval: h(&format!("approval{generation}")),
        digest: h(&format!("permit{generation}")),
        predecessor: old,
        expires_ms,
    };
    let r = Request::prepare(
        &p.b,
        Target::Merge(t.clone()),
        a.q.q().unwrap(),
        a.proof.clone(),
        vec![t.digest.clone()],
        p.now..expires_ms,
    )
    .unwrap();
    (p.sign(Role::Permit, t), r)
}
struct Lost<'a>(Gateway<'a>);
impl Transport for Lost<'_> {
    fn send(&self, b: &[u8]) -> Result<Vec<u8>> {
        self.0.send(b)?;
        Err("timeout")
    }
    fn check(&self, _: &[u8]) -> Result<Vec<u8>> {
        Err("404")
    }
}
fn merge(p: &Pair) -> (Request, Signed<Receipt>, release::Merged, Decision) {
    let a = checked(p);
    let g = p.gateway();
    let (first, r) = permit(p, &a, 1, None);
    let (second, next) = permit(p, &a, 2, Some(first.body.digest.clone()));
    g.arm(&first, &a.decision, &a.run, p.now).unwrap();
    assert!(g.arm(&second, &a.decision, &a.run, p.now).is_err());
    let key = p.key(Role::Merge);
    let mut unsafe_binding = p.b.clone();
    unsafe_binding.atomic_base_head = false;
    assert!(first.body.validate(&unsafe_binding, &r, p.now).is_err());
    let mut invalid = r.clone();
    invalid.expires_at += 1;
    assert!(invalid.check(&p.b, p.now).is_err());
    g.change_base(p.b.format.object("commit", b"moved"))
        .unwrap();
    let lost = Lost(p.gateway());
    assert_eq!(
        p.client().issue(&r, key, &lost, clock),
        Err("possibly_sent")
    );
    assert_eq!(
        p.client().issue(&r, key, &lost, clock),
        Err("possibly_sent")
    );
    assert_eq!(p.client().reconcile(&r, key, &lost), Err("possibly_sent"));
    let restart = Journal::open(
        &p.dir.path().join("provider"),
        &p.dir.path().join("provider-water"),
    )
    .unwrap();
    let g = Gateway {
        journal: &restart,
        ..p.gateway()
    };
    let closed = p.client().reconcile(&r, key, &g).unwrap();
    assert!(matches!(closed.body.result, Outcome::NotApplied { .. }));
    let mut fake = closed.body.clone();
    if let Outcome::NotApplied { permanent, .. } = &mut fake.result {
        *permanent = false
    }
    assert!(
        p.sign(Role::Merge, fake)
            .verify(&p.b, key, &r, p.now, clock().unwrap())
            .is_err()
    );
    assert!(
        closed
            .verify(&p.b, p.key(Role::Ref), &r, p.now, clock().unwrap())
            .is_err()
    );
    let send = |request: &Request| g.send(&encode(&p.sign(Role::Controller, request)).unwrap());
    assert_eq!(send(&invalid), Err("conflict"));
    g.change_base(a.q.local.base.clone()).unwrap();
    let mut reused = second.body.clone();
    reused.approval = first.body.approval;
    assert!(
        g.arm(&p.sign(Role::Permit, reused), &a.decision, &a.run, p.now)
            .is_err()
    );
    g.arm(&second, &a.decision, &a.run, p.now).unwrap();
    assert_eq!(
        decode::<Signed<Receipt>>(&send(&r).unwrap()).unwrap(),
        closed
    );
    let race = std::thread::scope(|s| {
        let f = || p.client().issue(&next, key, &Lost(p.gateway()), clock);
        let a = s.spawn(f);
        let b = s.spawn(f);
        [a.join().unwrap(), b.join().unwrap()]
    });
    assert!(
        race.iter()
            .all(|x| matches!(x, Err("busy" | "possibly_sent")))
    );
    let success = p.client().reconcile(&next, key, &g).unwrap();
    assert_eq!(p.client().issue(&next, key, &g, clock).unwrap(), success);
    let m = g.merged().unwrap();
    m.verify(&p.b, &a.q, &next.intent).unwrap();
    success.matches(&m, &[a.proof]).unwrap();
    assert_eq!(g.counts().unwrap(), (4, 4));
    (next, success, m, a.decision.body)
}
#[test]
fn a3_two_generations_one_effect() {
    for f in [GitAlgorithm::Sha1, GitAlgorithm::Sha256] {
        let p = Pair::new(f, h("policy"));
        merge(&p);
    }
}

#[test]
fn a3_binding_dismissal_zero_send_and_restore() {
    let p = Pair::new(GitAlgorithm::Sha1, h("policy"));
    let g = p.gateway();
    let a = checked(&p);
    let mut wrong = p.b.clone();
    wrong.workspace = "other".into();
    let alien = Gateway {
        binding: &wrong,
        ..p.gateway()
    };
    assert!(alien.pages(&h("n"), 1).is_err());
    let (mut first, mut original) = permit(&p, &a, 1, None);
    let expires = clock().unwrap() + 400;
    first.body.expires_ms = expires;
    first = p.sign(Role::Permit, first.body);
    original.expires_at = expires;
    original.action = Target::Merge(first.body.clone());
    g.arm(&first, &a.decision, &a.run, p.now).unwrap();
    let close = |markers| {
        p.sign(
            Role::Controller,
            ZeroSend {
                permit: first.body.clone(),
                version: 1,
                complete: true,
                markers,
            },
        )
    };
    assert!(g.expire(&close(0), p.now).is_err());
    std::thread::sleep(std::time::Duration::from_millis(415));
    assert!(g.expire(&close(1), clock().unwrap()).is_err());
    g.expire(&close(0), clock().unwrap()).unwrap();
    assert!(
        g.send(&encode(&p.sign(Role::Controller, original)).unwrap())
            .is_err()
    );
    let (second, r) = permit(&p, &a, 2, Some(first.body.digest));
    g.arm(&second, &a.decision, &a.run, p.now).unwrap();
    let mut revoked = a.decision.body;
    revoked.dismissed = true;
    g.dismiss(&p.sign(Role::Read, revoked)).unwrap();
    assert!(
        g.send(&encode(&p.sign(Role::Controller, r)).unwrap())
            .is_err()
    );
    assert_eq!(g.counts().unwrap(), (2, 2));
    let p = Pair::new(GitAlgorithm::Sha256, h("policy"));
    let (r, f, _, _) = merge(&p);
    let d = p.dir.path();
    let j = Journal::open(&d.join("controller"), &d.join("controller-water")).unwrap();
    let latest = std::fs::metadata(d.join("controller-water")).unwrap().len() / 64 - 2;
    std::fs::rename(
        d.join("controller").join(latest.to_string()),
        d.join("newer"),
    )
    .unwrap();
    let client = Client {
        journal: &j,
        ..p.client()
    };
    let key = p.key(Role::Merge);
    assert_eq!(
        client.issue(&r, key, &p.gateway(), clock),
        Err("history_gap")
    );
    let saved = p.sign(Role::Controller, r);
    assert_eq!(client.investigate(&saved, key, &p.gateway()).unwrap(), f);
    assert_eq!(p.gateway().counts().unwrap(), (4, 5));
}
