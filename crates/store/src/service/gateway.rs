//! State-bearing fixture transport. There is no network or Git write path.
//! Requests cross the canonical byte boundary even in an in-process test.
use super::*;
use clade_engine::project::GitOid;
use hosted::*;
use release::{Artifact, Installation, Merged, Package, Recheck, Results, Reverified};
mod deployment;
use deployment::Deployment;

#[derive(Clone, Default, Serialize, Deserialize)]
struct Remote {
    binding: Option<String>,
    ci: Option<(String, u64, String)>,
    local_check: Option<String>,
    used: Vec<String>,
    revoked: bool,
    mapping: Option<Mapping>,
    head: Option<GitOid>,
    base: Option<GitOid>,
    submission: Option<Submission>,
    pull: Option<Pull>,
    proposal: Option<Proposal>,
    decision: Option<Decision>,
    approval: Option<Permit>,
    merged: Option<Merged>,
    closed: Option<Permit>,
    records: BTreeMap<String, Signed<Receipt>>,
    artifacts: BTreeMap<String, Signed<Artifact>>,
    deployment: Deployment,
    original: Option<Request>,
    grants: BTreeMap<String, Signed<Recheck>>,
    reruns: BTreeMap<String, (Signed<Reverified>, Vec<u8>)>,
    installs: BTreeMap<String, (Signed<Installation>, Results)>,
    sends: u32,
    checks: u32,
}
/// Distinct fixture roots. Never serialize the key ring or pass it to jobs.
pub struct Keys(BTreeMap<Role, Key>);
impl Keys {
    pub fn ephemeral(b: &mut ServiceBinding) -> Self {
        let mut keys = BTreeMap::new();
        for role in [
            Role::Controller,
            Role::Read,
            Role::Hook,
            Role::Ref,
            Role::Pr,
            Role::Merge,
            Role::Review,
            Role::Verify,
            Role::Ci,
            Role::Check,
            Role::Build,
            Role::Artifact,
            Role::Preview,
            Role::Stage,
            Role::Promote,
            Role::Rollback,
            Role::Permit,
            Role::Proxy,
            Role::Provider,
            Role::Submit,
            Role::Admin,
        ] {
            let mut bytes = [0; 32];
            for part in bytes.chunks_exact_mut(16) {
                part.copy_from_slice(uuid::Uuid::new_v4().as_bytes())
            }
            let k = Key::new(bytes);
            b.roles.insert(
                role,
                Principal {
                    id: format!("{role:?}"),
                    key_version: 1,
                    fingerprint: k.fingerprint(),
                },
            );
            keys.insert(role, k);
        }
        Self(keys)
    }
    pub fn get(&self, r: Role) -> &Key {
        &self.0[&r]
    }
}
pub struct Gateway<'a> {
    pub journal: &'a Journal,
    pub binding: &'a ServiceBinding,
    pub keys: &'a Keys,
}
impl Gateway<'_> {
    fn tx<T>(&self, op: impl FnOnce(&mut Remote) -> Result<T>) -> Result<T> {
        ensure(
            self.binding.origin != Origin::Live,
            "unsupported_capability",
        )?;
        let binding = self.binding.reference()?;
        self.journal.transact(|s: &mut Remote| {
            ensure(
                s.binding.get_or_insert_with(|| binding.clone()) == &binding,
                "wrong_service",
            )?;
            op(s)
        })
    }
    pub fn counts(&self) -> Result<(u32, u32)> {
        self.tx(|s| Ok((s.sends, s.checks)))
    }
    pub fn register(
        &self,
        continuation: &super::local::Continuation<'_>,
        now: u64,
    ) -> Result<Submission> {
        let c = continuation.fixture(now)?;
        ensure(continuation.binding == self.binding, "wrong_service")?;
        self.tx(|s| {
            ensure(s.mapping.is_none(), "conflict")?;
            s.local_check = Some(continuation.verified.invocation().to_owned());
            s.base = Some(c.local.base.clone());
            s.mapping = Some(c.mapping.clone());
            s.submission = Some(c.clone());
            Ok(c)
        })
    }
    pub fn pages(&self, nonce: &str, limit: usize) -> Result<Vec<Signed<Page>>> {
        self.tx(|s| {
            let submission = s.submission.as_ref().ok_or("incomplete")?;
            let mut pull = s.pull.clone().ok_or("incomplete")?;
            pull.base = s.base.clone().ok_or("incomplete")?;
            pull.head = s.head.clone().ok_or("incomplete")?;
            let files = &submission.local.files;
            ensure(limit > 0 && limit <= self.binding.max_files, "limit")?;
            files
                .chunks(limit)
                .enumerate()
                .map(|(i, entries)| {
                    self.sign(
                        Role::Read,
                        Page {
                            snapshot: nonce.into(),
                            cursor: i as u32 + 1,
                            next: if (i + 1) * limit >= files.len() {
                                0
                            } else {
                                i as u32 + 2
                            },
                            total: files.len(),
                            mapping: submission.mapping.clone(),
                            protected: true,
                            pulls: vec![pull.clone()],
                            files: entries.to_vec(),
                        },
                    )
                })
                .collect()
        })
    }
    fn sign<T: Serialize>(&self, role: Role, v: T) -> Result<Signed<T>> {
        self.keys.get(role).sign(self.binding, role, v)
    }
    pub fn post_check(
        &self,
        p: &Proposal,
        run: &Signed<CheckRun>,
        review: &Signed<Decision>,
        verified: &Verified,
    ) -> Result<String> {
        verified.check(self.binding, &p.local, Some(p), clock()?)?;
        let proof = verified.proof();
        let evidence = review.confirm(
            self.binding,
            self.keys.get(Role::Read),
            p,
            run,
            self.keys.get(Role::Check),
            proof,
        )?;
        self.tx(|s| {
            let c = s.submission.as_ref().ok_or("incomplete")?;
            ensure(
                !s.revoked
                    && s.local_check.as_deref() != Some(verified.invocation())
                    && s.base.as_ref() == Some(&p.local.base)
                    && s.head.as_ref() == Some(&p.local.head)
                    && c.mapping == p.mapping
                    && c.local == p.local
                    && digest("submit", c)? == p.submit_ref
                    && s.pull
                        .as_ref()
                        .is_some_and(|x| x.number == p.number && x.open)
                    && s.approval.is_none()
                    && s.proposal.as_ref().is_none_or(|old| old.serial < p.serial),
                "stale",
            )?;
            s.ci = Some((
                proof.to_owned(),
                verified.until(),
                verified.invocation().to_owned(),
            ));
            s.proposal = Some(p.clone());
            s.decision = Some(review.body.clone());
            Ok(evidence)
        })
    }
    pub fn arm(
        &self,
        grant: &Signed<Permit>,
        evidence: &Signed<Decision>,
        run: &Signed<CheckRun>,
        now: u64,
    ) -> Result {
        grant.authenticate(self.binding, Role::Permit, self.keys.get(Role::Permit))?;
        let p = &grant.body;
        self.binding.current(now)?;
        self.tx(|s| {
            let now = clock()?.max(now);
            let (expected, until, _) = s.ci.as_ref().ok_or("missing_ci")?;
            let proof = evidence.confirm(
                self.binding,
                self.keys.get(Role::Read),
                &p.proposal,
                run,
                self.keys.get(Role::Check),
                expected,
            )?;
            ensure(
                self.binding.atomic_base_head
                    && !s.revoked
                    && now < p.expires_ms
                    && p.expires_ms <= *until
                    && p.expires_ms - now <= 900000
                    && hashes([&p.approval, &p.digest])
                    && !s.used.contains(&p.approval)
                    && !s.used.contains(&p.digest)
                    && s.base.as_ref() == Some(&p.proposal.local.base)
                    && s.head.as_ref() == Some(&p.proposal.local.head)
                    && s.merged.is_none()
                    && s.approval.is_none()
                    && s.decision.as_ref() == Some(&evidence.body)
                    && s.proposal.as_ref() == Some(&p.proposal)
                    && proof == p.evidence,
                "stale",
            )?;
            match &s.closed {
                None => ensure(
                    p.generation == 1 && p.predecessor.is_none(),
                    "missing_closure",
                )?,
                Some(old) => ensure(
                    old.generation.checked_add(1) == Some(p.generation)
                        && p.predecessor.as_ref() == Some(&old.digest)
                        && old.approval != p.approval
                        && old.digest != p.digest,
                    "missing_closure",
                )?,
            }
            s.used.extend([p.digest.clone(), p.approval.clone()]);
            s.approval = Some(p.clone());
            Ok(())
        })
    }
    /// A signed complete G4 zero-send projection is a different fact from
    /// remote non-execution. Never manufacture it from an empty receipt lookup.
    pub fn expire(&self, closure: &Signed<ZeroSend>, now: u64) -> Result {
        closure.authenticate(
            self.binding,
            Role::Controller,
            self.keys.get(Role::Controller),
        )?;
        self.tx(|s| {
            ensure(now <= clock()?, "stale")?;
            let z = &closure.body;
            let p = s.approval.as_ref().ok_or("not_pending")?;
            ensure(
                z.permit == *p
                    && z.complete
                    && z.version > 0
                    && z.markers == 0
                    && now >= p.expires_ms
                    && !s.records.contains_key(&p.intent()?),
                "missing_closure",
            )?;
            s.closed = s.approval.take();
            Ok(())
        })
    }
    pub fn dismiss(&self, observation: &Signed<Decision>) -> Result {
        observation.authenticate(self.binding, Role::Read, self.keys.get(Role::Read))?;
        self.tx(|s| {
            let old = s.decision.as_mut().ok_or("not_pending")?;
            let mut dismissed = old.clone();
            dismissed.dismissed = true;
            ensure(observation.body == dismissed, "wrong_review")?;
            *old = dismissed;
            Ok(())
        })
    }
    pub fn revoke(&self) -> Result {
        self.tx(|s| {
            s.revoked = true;
            Ok(())
        })
    }
    pub fn change_base(&self, base: GitOid) -> Result {
        self.tx(|s| {
            s.base = Some(base);
            Ok(())
        })
    }
    pub fn merged(&self) -> Result<Merged> {
        self.tx(|s| s.merged.clone().ok_or("not_merged"))
    }
    pub fn artifact(&self, k: &str) -> Result<Signed<Package>> {
        self.tx(|s| {
            let proof = s.artifacts.get(k).cloned().ok_or("not_found")?;
            let bytes = s.deployment.objects.get(k).cloned().ok_or("not_found")?;
            self.sign(Role::Artifact, Package { proof, bytes })
        })
    }
    fn recheck(&self, s: &Remote, m: &Recheck, now: u64) -> Result {
        let r = s.original.as_ref().ok_or("not_merged")?;
        let f = s.records.get(&m.merged.intent).ok_or("not_merged")?;
        f.verify(
            self.binding,
            self.keys.get(Role::Merge),
            r,
            r.not_before,
            now,
        )?;
        ensure(
            s.proposal.as_ref() == Some(&m.proposal)
                && s.merged.as_ref() == Some(&m.merged)
                && s.decision
                    .as_ref()
                    .is_some_and(|d| d.approved && !d.dismissed)
                && s.local_check.as_ref() != Some(&m.invocation)
                && s.ci.as_ref().is_some_and(|c| c.2 != m.invocation),
            "stale",
        )?;
        m.allowed(
            self.binding,
            (r, f),
            s.base.as_ref().ok_or("not_merged")?,
            s.pull.as_ref().is_some_and(|pr| !pr.open),
            s.revoked,
            now,
        )
    }
    pub fn authorize_recheck(&self, grant: Signed<Recheck>) -> Result {
        grant.authenticate(self.binding, Role::Admin, self.keys.get(Role::Admin))?;
        self.tx(|s| {
            let now = clock()?;
            self.binding.current(now)?;
            self.recheck(s, &grant.body, now)?;
            let id = grant.body.invocation.clone();
            ensure(s.grants.insert(id, grant).is_none(), "conflict")
        })
    }
    pub fn reverified(&self, id: &str) -> Result<(Signed<Reverified>, Vec<u8>)> {
        self.tx(|s| s.reruns.get(id).cloned().ok_or("not_found"))
    }
    pub fn installation(&self, id: &str) -> Result<(Signed<Installation>, Results)> {
        self.tx(|s| s.installs.get(id).cloned().ok_or("not_found"))
    }
    fn execute(&self, s: &mut Remote, r: &Request, now: u64) -> Result<Outcome> {
        ensure(
            !s.revoked
                && s.decision
                    .as_ref()
                    .is_none_or(|d| d.approved && !d.dismissed),
            "revoked",
        )?;
        let confirm = |actual: String, evidence_refs: Vec<String>| {
            Ok(Outcome::Confirmed {
                actual,
                evidence_refs,
                applied_at: now,
            })
        };
        match &r.action {
            Target::PublishRef(c) | Target::CreatePr(c) => {
                ensure(
                    r.expires_at <= c.expires_at
                        && s.submission.as_ref() == Some(c)
                        && s.mapping.as_ref() == Some(&c.mapping)
                        && s.base.as_ref() == Some(&c.local.base)
                        && r.inputs == [c.approval.clone(), c.disclosure.clone()]
                        && r.subject_ref == digest("local", &c.local)?
                        && r.expected_state == digest("mapping", &c.mapping)?,
                    "target_mismatch",
                )?;
                if matches!(&r.action, Target::PublishRef(_)) {
                    ensure(s.head.is_none(), "ref_conflict")?;
                    s.head = Some(c.local.head.clone());
                    confirm(
                        digest("service_actual", &c.local.head)?,
                        vec![c.disclosure.clone()],
                    )
                } else {
                    ensure(
                        s.pull.is_none() && s.head.as_ref() == Some(&c.local.head),
                        "pr_conflict",
                    )?;
                    let pull = Pull {
                        number: 42,
                        base: c.local.base.clone(),
                        head: c.local.head.clone(),
                        branch: c.branch(),
                        destination: "main".into(),
                        author: c.mapping.author,
                        open: true,
                        draft: false,
                        mergeable: true,
                        changes_requested: false,
                    };
                    s.pull = Some(pull.clone());
                    confirm(digest("service_actual", &pull)?, vec![c.disclosure.clone()])
                }
            }
            Target::Merge(p) => {
                ensure(
                    s.approval.as_ref() == Some(p)
                        && s.merged.is_none()
                        && s.proposal.as_ref() == Some(&p.proposal),
                    "invalid_permit",
                )?;
                let l = &p.proposal.local;
                let pr = s.pull.as_mut().ok_or("incomplete")?;
                ensure(
                    pr.open
                        && !pr.draft
                        && pr.mergeable
                        && !pr.changes_requested
                        && s.decision
                            .as_ref()
                            .is_some_and(|d| d.approved && !d.dismissed),
                    "stale",
                )?;
                // Both comparisons, effect, closure and receipt share the same lock.
                if s.base.as_ref() != Some(&l.base) || s.head.as_ref() != Some(&l.head) {
                    s.closed = s.approval.take();
                    return Ok(Outcome::NotApplied {
                        closed_ms: now,
                        permanent: true,
                        in_flight: false,
                        downstream_closed: true,
                        watermark: u64::from(s.sends),
                    });
                }
                let trailer = format!("Clade-Intent: {}", r.intent);
                let bytes = format!(
                    "tree {}\nparent {}\nparent {}\n\n{}\n",
                    l.tree.value.as_str(),
                    l.base.value.as_str(),
                    l.head.value.as_str(),
                    trailer
                );
                let m = Merged {
                    number: pr.number,
                    commit: self.binding.format.object("commit", bytes.as_bytes()),
                    tree: l.tree.clone(),
                    parents: vec![l.base.clone(), l.head.clone()],
                    actor: r.actor_ref.clone(),
                    intent: r.intent.clone(),
                    trailer,
                };
                m.verify(self.binding, &p.proposal, &r.intent)?;
                s.original = Some(r.clone());
                s.merged = Some(m.clone());
                s.base = Some(m.commit.clone());
                pr.open = false;
                confirm(digest("service_actual", &m)?, vec![p.evidence.clone()])
            }
            Target::Build(build) => {
                let m = s.merged.as_ref().ok_or("not_merged")?;
                let p = s.proposal.as_ref().ok_or("incomplete")?;
                ensure(
                    s.base.as_ref() == Some(&m.commit)
                        && build.merge == m.commit
                        && build.tree == m.tree
                        && build.build_policy == p.mapping.build_policy
                        && build.spec_ref == p.local.acceptance
                        && build.inputs == r.inputs
                        && r.subject_ref == build.key()?
                        && r.expected_state == digest("merged", m)?,
                    "wrong_build",
                )?;
                let k = build.key()?;
                let artifact = Artifact {
                    build: build.clone(),
                    key: k.clone(),
                    sha256: hash(&encode(build)?),
                    evidence: digest("build_proof", &(m, &k, &r.inputs))?,
                };
                ensure(!s.artifacts.contains_key(&k), "conflict")?;
                s.deployment.objects.insert(k.clone(), encode(build)?);
                s.artifacts
                    .insert(k, self.sign(Role::Build, artifact.clone())?);
                confirm(
                    digest("service_actual", &artifact)?,
                    vec![artifact.evidence],
                )
            }
            Target::Preview(_) | Target::Install(_) => self.deploy(s, r, now),
            Target::PostMerge(m) => {
                self.recheck(s, m, now)?;
                let grant = s.grants.get(&m.invocation).ok_or("unauthorized")?;
                ensure(
                    grant.body == *m
                        && *r == m.request(self.binding, r.not_before)?
                        && !s.reruns.contains_key(&m.invocation),
                    "wrong_grant",
                )?;
                // Offline single-rule protocol vector. Production cold execution is .7.
                let log = encode(&(
                    &m.merged.commit,
                    &m.merged.tree,
                    &m.proposal.local.acceptance,
                    0,
                ))?;
                let proof = self.sign(
                    Role::Verify,
                    Reverified {
                        invocation: m.invocation.clone(),
                        grant: digest("post_grant", m)?,
                        materials: m.materials()?,
                        tree: m.merged.tree.clone(),
                        log: hash(&log),
                        until: m.expires_at,
                    },
                )?;
                let result = confirm(
                    digest("service_actual", &proof.body)?,
                    vec![digest("post_merge", &proof)?],
                )?;
                s.reruns.insert(m.invocation.clone(), (proof, log));
                Ok(result)
            }
            _ => Err("unsupported"),
        }
    }
}
#[derive(Serialize, Deserialize)]
pub struct ZeroSend {
    pub permit: Permit,
    pub version: u64,
    pub complete: bool,
    pub markers: u64,
}
impl Transport for Gateway<'_> {
    fn send(&self, wire: &[u8]) -> Result<Vec<u8>> {
        let msg: Signed<Request> = decode(wire)?;
        msg.authenticate(
            self.binding,
            Role::Controller,
            self.keys.get(Role::Controller),
        )?;
        let r = msg.body;
        self.tx(|s| {
            let check = r.lookup()?;
            if let Some(saved) = s.records.get(&r.intent) {
                ensure(saved.body.check == check, "conflict")?;
                return encode(saved);
            }
            let now = clock()?;
            r.check(self.binding, now)?;
            s.sends += 1;
            let result = self.execute(s, &r, now)?;
            let record = self.sign(
                r.action.actor(),
                Receipt {
                    origin: r.origin,
                    check,
                    result,
                    observed_at: now,
                },
            )?;
            let bytes = encode(&record)?;
            s.records.insert(r.intent, record);
            Ok(bytes)
        })
    }
    fn check(&self, wire: &[u8]) -> Result<Vec<u8>> {
        let query: Signed<Check> = decode(wire)?;
        query.authenticate(self.binding, Role::Read, self.keys.get(Role::Read))?;
        self.tx(|s| {
            let receipt = s
                .records
                .get(&query.body.original_intent)
                .ok_or("not_found")?;
            ensure(receipt.body.check == query.body, "conflict")?;
            s.checks += 1;
            encode(receipt)
        })
    }
}
