use clade_engine::project::{
    GitAlgorithm, Origin,
    candidate::hash,
    service::{hosted::*, *},
};
use clade_store::service::{gateway::*, local::*, *};
use std::collections::BTreeMap;

pub fn h(s: &str) -> String {
    hash(s.as_bytes())
}
pub struct Pair {
    pub b: ServiceBinding,
    pub keys: Keys,
    pub local: Journal,
    pub remote: Journal,
    pub dir: tempfile::TempDir,
    pub now: u64,
}
impl Pair {
    pub fn new(format: GitAlgorithm, policy: String) -> Self {
        let now = clock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let book =
            Journal::create(&dir.path().join("ledger"), &dir.path().join("witness")).unwrap();
        let mut b = ServiceBinding {
            accounting_root: book.root().to_owned(),
            schema: "clade.service.v2".into(),
            workspace: "library".into(),
            repo_id: "local-books".into(),
            origin: Origin::Fixture,
            service: "contracts".into(),
            instance: "isolated".into(),
            format,
            policy,
            roles: BTreeMap::new(),
            not_before: now - 600000,
            expires_at: now + 172800000,
            max_files: 32,
            atomic_base_head: true,
        };
        let keys = Keys::ephemeral(&mut b);

        let journal = |n: &str| {
            Journal::create(&dir.path().join(n), &dir.path().join(format!("{n}-water"))).unwrap()
        };
        Self {
            b,
            keys,
            local: journal("controller"),
            remote: journal("provider"),
            dir,
            now,
        }
    }
    pub fn key(&self, r: Role) -> &Key {
        self.keys.get(r)
    }
    pub fn sign<T: serde::Serialize>(&self, r: Role, v: T) -> Signed<T> {
        self.key(r).sign(&self.b, r, v).unwrap()
    }
    pub fn client(&self) -> Client<'_> {
        Client {
            journal: &self.local,
            binding: &self.b,
            controller: self.key(Role::Controller),
            reader: self.key(Role::Read),
        }
    }
    pub fn gateway(&self) -> Gateway<'_> {
        Gateway {
            journal: &self.remote,
            binding: &self.b,
            keys: &self.keys,
        }
    }
    pub fn submit(
        &self,
        f: &Chain,
        calls: Calls<'_>,
        reviewed: &Reviewed,
        verified: &Verified,
        mapping: Mapping,
        approval: String,
    ) -> Submission {
        let mapping = self.sign(Role::Admin, mapping);
        let consent = self.sign(
            Role::Submit,
            f.consent(&self.b, &mapping.body, approval, self.now + 60000)
                .unwrap(),
        );
        let continuation = Continuation {
            binding: &self.b,
            frozen: f,
            current: f,
            calls,
            reviewed,
            verified,
            mapping: &mapping,
            consent: &consent,
            admin: self.key(Role::Admin),
            signer: self.key(Role::Submit),
        };
        let c = self
            .gateway()
            .register(&continuation, clock().unwrap())
            .unwrap();
        for action in [Target::PublishRef(c.clone()), Target::CreatePr(c.clone())] {
            let r = Request::prepare(
                &self.b,
                action,
                digest("local", &c.local).unwrap(),
                digest("mapping", &c.mapping).unwrap(),
                vec![c.approval.clone(), c.disclosure.clone()],
                self.now..c.expires_at,
            )
            .unwrap();
            assert!(consent.body.intents.contains(&r.intent));
            let result = self
                .client()
                .issue(&r, self.key(r.action.actor()), &self.gateway(), || {
                    let now = clock()?;
                    ensure(continuation.fixture(now)? == c, "stale")?;
                    Ok(now)
                })
                .unwrap();
            let read = self
                .client()
                .reconcile(&r, self.key(r.action.actor()), &self.gateway())
                .unwrap();
            assert_eq!(result, read);
            if matches!(r.action, Target::PublishRef(_)) {
                result
                    .matches(&c.local.head, std::slice::from_ref(&c.disclosure))
                    .unwrap()
            } else {
                let p = self.gateway().pages(&h("readback"), 1).unwrap();
                result
                    .matches(&p[0].body.pulls[0], std::slice::from_ref(&c.disclosure))
                    .unwrap()
            }
        }
        assert_eq!(self.gateway().counts().unwrap(), (2, 2));
        c
    }
}
