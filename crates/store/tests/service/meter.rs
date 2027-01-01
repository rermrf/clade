use super::*;
use clade_store::service::meter::first_call;
pub fn permit_for(p: &Pair, local: &Local) -> ModelPermit {
    ModelPermit {
        schema: 2,
        workspace: p.b.workspace.clone(),
        repo_id: p.b.repo_id.clone(),
        order: local.order.clone(),
        origin: p.b.origin,
        purpose: Purpose::Experiment,
        source: Source::Synthetic,
        base: local.base.clone(),
        client: "isolated".into(),
        binary: h("client"),
        protocol: h("protocol"),
        processors: h("processors"),
        adapter: h("adapter"),
        route: p.b.reference().unwrap(),
        provider: "fixture".into(),
        project: "test".into(),
        model: local.model.clone(),
        tier: "local".into(),
        allowed: BTreeMap::from([(h("rules"), "system".into()), (h("input"), "task".into())]),
        region: "local".into(),
        retention: "none".into(),
        destruction: "after-response".into(),
        meter: "byte-bound-v1".into(),
        price: Price {
            version: "jan".into(),
            currency: "USD".into(),
            until: p.b.expires_at,
            input: 1000,
            cached: 200,
            output: 5000,
            fixed: 1,
        },
        max_output: 256,
        single: 100,
        total: 200,
        calls: 10,
        epoch: 1,
        until: p.now + 600000,
    }
}

struct Lookup<'a> {
    p: &'a Pair,
    fact: Signed<Receipt>,
}
impl Transport for Lookup<'_> {
    fn send(&self, _: &[u8]) -> Result<Vec<u8>> {
        panic!("query cannot send")
    }
    fn check(&self, wire: &[u8]) -> Result<Vec<u8>> {
        let q: Signed<Check> = decode(wire)?;
        q.authenticate(&self.p.b, Role::Read, self.p.key(Role::Read))?;
        ensure(q.body == self.fact.body.check, "conflict")?;
        encode(&self.fact)
    }
}
#[test]
fn a5_behind_backup_only_authenticated_inquiry() {
    let (p, bank, d) = setup();
    let m = bank.meter(&p);
    d.start(&p, &m);
    let r = d.send(&m);
    let a = seen(&p, &d, &r, b"", "closed");
    let saved = p.sign(Role::Controller, r.clone());
    let lookup = Lookup {
        p: &p,
        fact: a.fact.clone(),
    };
    let root = p.dir.path();
    std::fs::rename(root.join("ledger/2"), root.join("ahead")).unwrap();
    assert!(matches!(m.reserve(&d.input()), Err("history_gap")));
    assert_eq!(
        m.dispatch(&d.input(), |_, _| -> Result<()> { panic!() }),
        Err("history_gap")
    );
    assert_eq!(
        p.client()
            .investigate(&saved, p.key(Role::Proxy), &lookup)
            .unwrap(),
        a.fact
    );
    assert!(matches!(
        m.settle(&r.intent, a, p.key(Role::Proxy), p.key(Role::Provider)),
        Err("history_gap")
    ));
}

#[test]
fn a5_order_is_cross_account_and_denial_requires_no_reply() {
    let (p, bank, d) = setup();
    let m = bank.meter(&p);
    d.start(&p, &m);
    let r = d.send(&m);
    let mut next = d.permit.body.clone();
    next.project = "second".into();
    next.epoch = 2;
    let other = Data::new(&p, next);
    let secondary = Account {
        project: "second".into(),
        ..bank.account.clone()
    };
    let next = Meter {
        account: &secondary,
        ..bank.meter(&p)
    };
    let grant = other.active(&p, 2);
    assert_eq!(
        next.activate(&other.permit.body, &grant, p.key(Role::Controller)),
        Err("possibly_sent")
    );
    let j = Journal::create(&p.dir.path().join("other"), &p.dir.path().join("water")).unwrap();
    let fake = Meter {
        journal: &j,
        ..next
    };
    assert_eq!(
        fake.activate(&other.permit.body, &grant, p.key(Role::Controller)),
        Err("wrong_ledger")
    );
    let body = response();
    assert!(matches!(
        m.settle(
            &r.intent,
            seen(&p, &d, &r, &body, "contradiction"),
            p.key(Role::Proxy),
            p.key(Role::Provider)
        ),
        Err("billing_conflict")
    ));
    assert_eq!(m.lookup(&r.intent).unwrap().phase, Phase::Conflict);
}
#[test]
fn a5_real_shape_is_an_offline_policy_projection_only() {
    let (mut p, bank, _) = setup();
    // Local ephemeral test roots describe the shape of a live record.
    // No registration, ledger mutation, provider request or live capability.
    p.b.origin = Origin::Live;
    let mut permit = permit_for(&p, &local(p.b.format));
    permit.provider = "offline-vector".into();
    permit.source = Source::Real;
    permit.purpose = Purpose::Delivery;
    let d = Data::new(&p, permit.clone());
    let c = Call::bind(&permit, &d.grant.body, &d.frame, &d.parts, &d.wire).unwrap();
    let r = Request::prepare(
        &p.b,
        Target::Inference(c.clone()),
        c.grant.clone(),
        c.frame.draft.clone(),
        c.composition,
        p.now..c.frame.deadline,
    )
    .unwrap();
    let m = bank.meter(&p);
    let body = response();
    let malformed = seen(&p, &d, &r, b"bad output", "ok");
    let a = seen(&p, &d, &r, &body, "ok");
    let id = digest(
        "consumed_call",
        &(
            &d.frame.previous,
            &r.intent,
            &a.proxy,
            &a.provider,
            &a.proxy.body.action_digest,
        ),
    )
    .unwrap();
    let mut e = clade_store::service::meter::Entry {
        request: r,
        permit,
        authorization: d.grant,
        permission: d.permit,
        phase: Phase::Consumed,
        version: 1,
        held: a.provider.body.charged,
        sent: p.now,
        fact: Some(a.fact),
        bill: Some(a.provider),
        witness: Some(a.proxy),
        consumption: Some(id),
        action: Some(decode(&body).unwrap()),
    };
    let assess = |e: &clade_store::service::meter::Entry| {
        m.audit_call(
            e,
            p.key(Role::Proxy),
            p.key(Role::Provider),
            clock().unwrap(),
        )
    };
    assert_eq!(assess(&e).unwrap().0, Policy::RequiresLiveProof);
    assert!(m.lookup(&e.request.intent).is_err());
    assert!(p.gateway().counts().is_err());
    assert!(
        p.client()
            .issue(&e.request, p.key(Role::Proxy), &p.gateway(), clock)
            .is_err()
    );
    let l = local(p.b.format);
    let reviewed = reviewed(&p, &l);
    let att = attestation(&p, &l, None);
    let v = Verified::projected_digest(
        &p.b,
        p.key(Role::Verify),
        &l,
        &att,
        b"exit:0",
        p.now + 600000,
    )
    .unwrap();
    let mut frozen = fixture_chain(
        &p,
        l,
        &e.permit,
        &reviewed,
        &v,
        e.consumption.clone().unwrap(),
    );
    frozen.stages = ["candidate", "pr", "build", "staging", "promote", "rollback"]
        .map(str::to_owned)
        .to_vec();
    let map = p.sign(Role::Admin, mapping());
    let signed = p.sign(
        Role::Submit,
        frozen
            .consent(&p.b, &map.body, h("approval"), p.now + 60000)
            .unwrap(),
    );
    let snapshot = Projection {
        nonce: h("now"),
        checkpoint: 5,
        current: frozen.clone(),
        revoked: false,
        sealed: frozen.local.change.clone(),
        calls: vec![e.clone()],
    };
    let check = |v, proof: &Signed<Attestation>| {
        let snapshot = p.sign(Role::Controller, v);
        DeliveryVector {
            meter: &m,
            snapshot: &snapshot,
            consent: &signed,
            mapping: &map,
            frozen: &frozen,
            review: &reviewed,
            verification: proof,
            log: b"exit:0",
        }
        .assess(&p.keys, &h("now"), 5, clock().unwrap())
    };
    check(snapshot.clone(), &att).unwrap();
    assert!(check(snapshot.clone(), &p.sign(Role::Proxy, att.body.clone())).is_err());
    for i in 0..7 {
        let mut bad = snapshot.clone();
        match i {
            0 => bad.checkpoint = 4,
            1 => bad.revoked = true,
            2 => bad.calls[0].phase = Phase::Marked,
            3 => bad.sealed = h("other"),
            4 => bad.current.local.source_ref = "other".into(),
            5 => bad.calls.clear(),
            _ => bad.calls[0].permit.purpose = Purpose::Experiment,
        }
        assert!(check(bad, &att).is_err());
    }
    let mut forged = e.clone();
    forged.consumption = Some(
        digest(
            "consumed_call",
            &(
                &d.frame.previous,
                &e.request.intent,
                &malformed.proxy,
                &malformed.provider,
                &malformed.proxy.body.action_digest,
            ),
        )
        .unwrap(),
    );
    forged.action = Some(Action {
        schema_ref: h("other"),
        action_ref: h("invalid"),
    });
    forged.bill = Some(malformed.provider);
    forged.fact = Some(malformed.fact);
    forged.witness = Some(malformed.proxy);
    assert!(assess(&forged).is_err(), "malformed response accepted");
    e.bill = None;
    assert!(assess(&e).is_err());
}
#[test]
fn a5_permit_required_no_extra_payload_no_live_route() {
    let (p, bank, mut d) = setup();
    let m = bank.meter(&p);
    let base = &d.permit.body;
    let mut none = base.clone();
    none.source = Source::None;
    assert_eq!(none.policy(&p.b, p.now), Ok(Policy::LocalOnly));
    assert!(Call::bind(&none, &d.grant.body, &d.frame, &d.parts, &d.wire).is_err());
    let mut live = p.b.clone();
    live.origin = Origin::Live;
    let mut vector = base.clone();
    vector.origin = Origin::Live;
    vector.source = Source::Real;
    vector.route = live.reference().unwrap();
    assert_eq!(vector.policy(&live, p.now), Ok(Policy::LocalOnly));
    vector.purpose = Purpose::Delivery;
    assert_eq!(vector.policy(&live, p.now), Ok(Policy::RequiresLiveProof));
    assert!(vector.policy(&live, vector.until).is_err());
    assert!(vector.validate(&p.b, p.now).is_err());
    let real = Data::new(&p, vector);
    assert!(
        Meter {
            binding: &live,
            ..bank.meter(&p)
        }
        .reserve(&real.input())
        .is_err()
    );
    assert_eq!(base.policy(&p.b, p.now), Ok(Policy::FixtureOnly));
    for i in 0..7 {
        let mut x = base.clone();
        match i {
            0 => x.max_output = 0,
            1 => x.retention.clear(),
            2 => x.price.until = p.now,
            3 => x.source = Source::Real,
            4 => x.purpose = Purpose::Delivery,
            5 => x.route = h("redirect"),
            _ => x.meter = "approximate".into(),
        }
        assert!(x.validate(&p.b, p.now).is_err());
    }
    d.start(&p, &m);
    let payload = decode::<Payload>(&d.wire).unwrap();
    for i in 0..6 {
        let mut x = payload.clone();
        match i {
            0 => x.max_output_tokens += 1,
            1 => x.tools.push("shell".into()),
            2 => x.parts.reverse(),
            3 => x
                .metadata
                .insert("url".into(), "other".into())
                .map_or((), drop),
            4 => x.parts.push("history".into()),
            _ => x.store = true,
        }
        d.wire = encode(&x).unwrap();
        assert!(m.reserve(&d.input()).is_err());
    }
    d.wire = encode(&payload).unwrap();
    d.parts.insert(h("input"), "extra".into());
    assert!(m.reserve(&d.input()).is_err());
    assert!(
        m.dispatch(&d.input(), |_, _| -> Result<()> { panic!() })
            .is_err()
    );
}
#[test]
fn a5_marker_recovery_and_conflicting_facts() {
    // A separate process receives public identifiers only. No keys or cloned
    // in-memory state survive this restart.
    const CHILD: &str = "CLADE_G5_RECOVERY_PROBE";
    if let Ok(raw) = std::env::var(CHILD) {
        let (b, account, id): (ServiceBinding, Account, String) =
            serde_json::from_str(&raw).unwrap();
        let journal = Journal::open("ledger".as_ref(), "witness".as_ref()).unwrap();
        let probe = Meter {
            journal: &journal,
            account: &account,
            binding: &b,
            permit_key: &Key::new([0; 32]),
        };
        let e = probe.lookup(&id).unwrap();
        assert_eq!(e.phase, Phase::Marked);
        assert!(e.held > 0 && e.sent > 0 && e.consumption.is_none());
        return;
    }
    for fault in ["price", "provider", "real", "cost"] {
        let (p, bank, d) = setup();
        let m = bank.meter(&p);
        d.start(&p, &m);
        let entry = m.reserve(&d.input()).unwrap();
        let id = &entry.request.intent;
        let saved = p.sign(Role::Controller, entry.request.clone());
        assert_eq!(
            m.dispatch(&d.input(), |_, _| Err::<(), _>("timeout")),
            Err("timeout")
        );
        if fault == "price" {
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "billing::a5_marker_recovery_and_conflicting_facts",
                ])
                .current_dir(p.dir.path())
                .env_clear()
                .env(
                    CHILD,
                    serde_json::to_string(&(&p.b, &bank.account, id)).unwrap(),
                )
                .output()
                .unwrap();
            assert!(
                result.status.success()
                    && String::from_utf8_lossy(&result.stdout).contains("1 passed")
            );
        }
        let j = Journal::open(&p.dir.path().join("ledger"), &p.dir.path().join("witness")).unwrap();
        let m = Meter {
            journal: &j,
            ..bank.meter(&p)
        };
        assert!(
            m.dispatch(&d.input(), |_, _| -> Result<()> { panic!() })
                .is_err()
        );
        assert_eq!(m.lookup(id).unwrap().phase, Phase::Marked);
        let body = response();
        let r = &saved.body;
        let settle = |obs| m.settle(id, obs, p.key(Role::Proxy), p.key(Role::Provider));
        assert!(settle(seen(&p, &d, r, &body, "pending")).is_err());
        let mut fake = seen(&p, &d, r, &body, "ok");
        fake.provider = p.sign(Role::Controller, fake.provider.body);
        assert!(settle(fake).is_err());
        assert_eq!(m.lookup(id).unwrap().held, entry.held);
        let a = seen(&p, &d, r, &body, "ok");
        let replay = Observation {
            proxy: a.proxy.clone(),
            provider: a.provider.clone(),
            fact: a.fact.clone(),
            reply: &body,
        };
        let first = settle(a).unwrap();
        let second = settle(replay).unwrap();
        assert_eq!(first.consumption, second.consumption);
        assert_eq!(first.held, 2);
        assert!(settle(seen(&p, &d, r, &body, fault)).is_err());
        let frozen = m.lookup(id).unwrap();
        assert_eq!(frozen.phase, Phase::Conflict);
        assert_eq!(frozen.held, entry.held);
        assert!(
            m.trace(
                &d.permit.body,
                &h("dev"),
                p.key(Role::Proxy),
                p.key(Role::Provider),
                clock().unwrap()
            )
            .is_err()
        );
    }
}
#[test]
fn a5_cancel_takeover_late_and_draft_chain() {
    for case in [
        "cancel",
        "takeover",
        "revoked",
        "closed",
        "malformed",
        "replace",
        "chain",
    ] {
        let (p, bank, mut d) = setup();
        let m = bank.meter(&p);
        d.start(&p, &m);
        let ctl = p.key(Role::Controller);
        let entry = m.reserve(&d.input()).unwrap();
        let r = &entry.request;
        let cancel = p.sign(Role::Controller, r.lookup().unwrap());
        if case == "cancel" {
            let mut other = p.b.clone();
            other.workspace = "other".into();
            let wrong = ctl
                .sign(&other, Role::Controller, r.lookup().unwrap())
                .unwrap();
            assert!(
                Meter {
                    binding: &other,
                    ..bank.meter(&p)
                }
                .cancel(&r.intent, &wrong, ctl)
                .is_err()
            );
            m.cancel(&r.intent, &cancel, ctl).unwrap();
            assert_eq!(m.lookup(&r.intent).unwrap().held, 0);
            assert!(
                m.dispatch(&d.input(), |_, _| -> Result<()> { panic!() })
                    .is_err()
            );
            continue;
        }
        d.send(&m);
        assert!(m.cancel(&r.intent, &cancel, ctl).is_err());
        if matches!(case, "takeover" | "revoked") {
            let old = d.active(&p, 1);
            let mut next = old.body.clone();
            next.frame.fence = h("new");
            next.revoked = case == "revoked";
            assert!(
                m.activate(&d.permit.body, &p.sign(Role::Controller, next.clone()), ctl)
                    .is_err()
            );
            next.version += 1;
            m.activate(&d.permit.body, &p.sign(Role::Controller, next), ctl)
                .unwrap();
            assert!(m.activate(&d.permit.body, &old, ctl).is_err());
        }
        let body = if case == "closed" {
            vec![]
        } else if case == "malformed" {
            b"bad output".to_vec()
        } else {
            response()
        };
        let mut obs = seen(&p, &d, r, &body, case);
        if case == "replace" {
            obs.reply = b"different"
        }
        let result = m
            .settle(&r.intent, obs, p.key(Role::Proxy), p.key(Role::Provider))
            .unwrap();
        assert_eq!(result.held, 2);
        if case == "chain" {
            let last = result.consumption.unwrap();
            d.frame.round += 1;
            m.activate(&d.permit.body, &d.active(&p, 2), ctl).unwrap();
            assert!(matches!(m.reserve(&d.input()), Err("broken_chain")));
            d.frame.previous = last;
            d.frame.draft = h("edited");
            m.activate(&d.permit.body, &d.active(&p, 3), ctl).unwrap();
            let r = d.send(&m);
            accept(&p, &d, &m, &r);
            assert_eq!(
                m.trace(
                    &d.permit.body,
                    &h("dev"),
                    p.key(Role::Proxy),
                    p.key(Role::Provider),
                    clock().unwrap()
                )
                .unwrap()
                .len(),
                2
            );
        } else {
            assert_eq!(
                result.phase,
                if case == "closed" {
                    Phase::NotApplied
                } else {
                    Phase::Rejected
                }
            );
            assert!(result.consumption.is_none());
            assert!(
                m.dispatch(&d.input(), |_, _| -> Result<()> { panic!() })
                    .is_err()
            );
        }
    }
}
#[test]
fn a5_limit_race_and_dirty_account() {
    for mode in ["race", "conflict", "rate"] {
        let (p, mut bank, d) = setup();
        let mut permit = d.permit.body.clone();
        permit.order = "second".into();
        let other = Data::new(&p, permit);
        let held = Call::bind(&d.permit.body, &d.grant.body, &d.frame, &d.parts, &d.wire)
            .unwrap()
            .reserved;
        bank.account.ceiling = if mode == "race" { held } else { held + 2 };
        bank.account.per_minute = if mode == "rate" { 1 } else { 8 };
        let m = bank.meter(&p);
        d.start(&p, &m);
        other.start(&p, &m);
        if mode == "race" {
            let wins = std::thread::scope(|s| {
                let x = s.spawn(|| m.reserve(&d.input()));
                let y = s.spawn(|| m.reserve(&other.input()));
                [x.join().unwrap(), y.join().unwrap()]
                    .into_iter()
                    .filter(Result::is_ok)
                    .count()
            });
            assert_eq!(wins, 1);
            continue;
        }
        let r = d.send(&m);
        accept(&p, &d, &m, &r);
        m.reserve(&other.input()).unwrap();
        if mode == "conflict" {
            let body = response();
            assert!(
                m.settle(
                    &r.intent,
                    seen(&p, &d, &r, &body, "cost"),
                    p.key(Role::Proxy),
                    p.key(Role::Provider)
                )
                .is_err()
            );
        }
        assert_eq!(
            m.dispatch(&other.input(), |_, _| -> Result<()> { panic!() }),
            Err(if mode == "rate" {
                "rate_limit"
            } else {
                "account_frozen"
            })
        );
    }
}
pub struct Data {
    pub permit: Signed<ModelPermit>,
    grant: Signed<Grant>,
    frame: Frame,
    parts: BTreeMap<String, String>,
    wire: Vec<u8>,
}
pub struct Bank {
    journal: Journal,
    account: Account,
}
impl Bank {
    pub fn new(p: &Pair) -> Self {
        let d = p.dir.path();
        Self {
            journal: Journal::open(&d.join("ledger"), &d.join("witness")).unwrap(),
            account: Account {
                project: "test".into(),
                currency: "USD".into(),
                ceiling: 200,
                calls: 10,
                per_minute: 8,
            },
        }
    }
    pub fn meter<'a>(&'a self, p: &'a Pair) -> Meter<'a> {
        Meter {
            journal: &self.journal,
            binding: &p.b,
            account: &self.account,
            permit_key: p.key(Role::Permit),
        }
    }
}
impl Data {
    pub fn new(p: &Pair, permit: ModelPermit) -> Self {
        let grant = Grant {
            permit_ref: digest("model_permit", &permit).unwrap(),
            development: h("dev"),
            scope: h("scope"),
            epoch: permit.epoch,
        };
        let frame = Frame {
            fence: h("fence"),
            session: h("session"),
            previous: first_call(&permit).unwrap(),
            draft: h("draft"),
            round: 1,
            schema_ref: h("format"),
            required: vec![h("rules")],
            selected: vec![h("input")],
            budget: h("budget"),
            deadline: permit.until,
        };
        let texts = vec!["rules".to_owned(), "input".to_owned()];
        let parts = texts.iter().map(|s| (h(s), s.clone())).collect();
        let wire = encode(&ActionPayload {
            model: permit.model.clone(),
            tier: permit.tier.clone(),
            parts: texts,
            schema_ref: frame.schema_ref.clone(),
            max_output_tokens: permit.max_output,
            store: false,
            tools: vec![],
            metadata: BTreeMap::new(),
        })
        .unwrap();
        Self {
            permit: p.sign(Role::Permit, permit),
            grant: p.sign(Role::Permit, grant),
            frame,
            parts,
            wire,
        }
    }
    pub fn input(&self) -> Input<'_> {
        Input {
            permit: &self.permit,
            grant: &self.grant,
            frame: &self.frame,
            materials: &self.parts,
            wire: &self.wire,
        }
    }
    fn active(&self, p: &Pair, version: u64) -> Signed<Active> {
        p.sign(
            Role::Controller,
            Active {
                version,
                grant: self.grant.body.clone(),
                frame: self.frame.clone(),
                revoked: false,
            },
        )
    }
    pub fn start(&self, p: &Pair, m: &Meter<'_>) {
        m.activate(
            &self.permit.body,
            &self.active(p, 1),
            p.key(Role::Controller),
        )
        .unwrap()
    }
    pub fn send(&self, m: &Meter<'_>) -> Request {
        m.reserve(&self.input()).unwrap();
        m.dispatch(&self.input(), |r, bytes| {
            assert_eq!(bytes, self.wire);
            Ok(r.clone())
        })
        .unwrap()
    }
}
use inference::Payload as ActionPayload;
pub fn response() -> Vec<u8> {
    encode(&Action {
        schema_ref: h("format"),
        action_ref: h("edit"),
    })
    .unwrap()
}
pub fn seen<'a>(p: &Pair, d: &Data, r: &Request, body: &'a [u8], fault: &str) -> Observation<'a> {
    let Target::Inference(c) = &r.action else {
        panic!()
    };
    let m = &d.permit.body;
    let now = clock().unwrap();
    let usage = Usage {
        input: 20,
        cached: 7,
        output: 12,
        reasoning: 8,
    };
    let mut bill = Bill {
        check: r.lookup().unwrap(),
        body_sha256: c.body_sha256.clone(),
        provider: m.provider.clone(),
        project: m.project.clone(),
        source: m.source,
        model: c.model.clone(),
        tier: m.tier.clone(),
        provider_request: r.intent.clone(),
        response: h("reply"),
        reply_sha256: hash(body),
        price: digest("price", &m.price).unwrap(),
        charged: m.price.charge(&usage).unwrap(),
        usage,
        account_ref: h("account"),
    };
    match fault {
        "cost" => bill.charged += 1,
        "provider" => bill.provider = "other".into(),
        "real" => bill.source = Source::Real,
        "price" => bill.price = h("old"),
        _ => (),
    }
    if fault == "closed" {
        bill.usage.output = 0;
        bill.usage.reasoning = 0;
        bill.response = "none".into();
        bill.charged = m.price.charge(&bill.usage).unwrap();
    }
    let provider = p.sign(Role::Provider, bill);
    let proxy = p.sign(
        Role::Proxy,
        Witness {
            bill: digest("bill", &provider).unwrap(),
            process: "pid".into(),
            rpc: "rpc".into(),
            thread: "thread".into(),
            turn: "turn".into(),
            item: "item".into(),
            reply_sha256: hash(body),
            action_digest: if fault == "closed" {
                hash(b"")
            } else {
                digest(
                    "model_action",
                    &decode::<Action>(body).unwrap_or(Action {
                        schema_ref: h("other"),
                        action_ref: h("invalid"),
                    }),
                )
                .unwrap()
            },
            completed_at: now,
        },
    );
    let result = match fault {
        "closed" | "contradiction" => Outcome::NotApplied {
            closed_ms: now,
            watermark: 1,
            permanent: true,
            in_flight: false,
            downstream_closed: true,
        },
        "pending" => Outcome::Pending,
        _ => Outcome::Confirmed {
            applied_at: now,
            actual: digest("service_actual", &proxy.body).unwrap(),
            evidence_refs: vec![proxy.body.bill.clone()],
        },
    };
    let fact = p.sign(
        Role::Proxy,
        Receipt {
            origin: p.b.origin,
            check: r.lookup().unwrap(),
            observed_at: now,
            result,
        },
    );
    Observation {
        fact,
        proxy,
        provider,
        reply: body,
    }
}
pub fn accept(
    p: &Pair,
    d: &Data,
    m: &Meter<'_>,
    r: &Request,
) -> clade_store::service::meter::Entry {
    let body = response();
    m.settle(
        &r.intent,
        seen(p, d, r, &body, "ok"),
        p.key(Role::Proxy),
        p.key(Role::Provider),
    )
    .unwrap()
}
fn setup() -> (Pair, Bank, Data) {
    let p = Pair::new(GitAlgorithm::Sha1, h("policy"));
    let bank = Bank::new(&p);
    let d = Data::new(&p, permit_for(&p, &local(p.b.format)));
    (p, bank, d)
}
