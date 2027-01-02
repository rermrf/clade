//! Local evidence is read-only. A hosted submission is an additional
//! authorization over that exact chain, never an edit to the development grant.
use super::meter::Meter;
use super::*;
use hosted::*;
use inference::{ModelPermit, Policy};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chain {
    pub local: Local,
    pub permit_ref: String,
    pub calls: Vec<String>,
    pub review: String,
    pub verification: String,
    pub local_intents: Vec<String>,
    pub stages: Vec<String>,
    pub trust_root: String,
    pub until: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Consent {
    pub submission: Submission,
    pub mapping_ref: String,
    pub intents: Vec<String>,
}
impl Chain {
    pub fn consent(
        &self,
        b: &ServiceBinding,
        m: &Mapping,
        approval: String,
        expires_at: u64,
    ) -> Result<Consent> {
        let local_evidence = digest("local_chain", self)?;
        let mut submission = Submission {
            local: self.local.clone(),
            mapping: m.clone(),
            local_evidence,
            approval,
            disclosure: String::new(),
            expires_at,
        };
        submission.disclosure = submission.disclosure()?;
        let intents = [
            Target::PublishRef(submission.clone()),
            Target::CreatePr(submission.clone()),
        ]
        .map(|action| {
            digest(
                "service_intent",
                &(
                    &b.workspace,
                    &b.repo_id,
                    digest("local", &self.local)?,
                    action,
                ),
            )
        })
        .into_iter()
        .collect::<Result<Vec<_>>>()?;
        Ok(Consent {
            submission,
            mapping_ref: digest("mapping", m)?,
            intents,
        })
    }
}
pub enum Calls<'a> {
    Metered {
        meter: &'a Meter<'a>,
        permit: &'a ModelPermit,
        proxy: &'a Key,
        provider: &'a Key,
    },
    /// Only for an already replayed G3 Local record. Never re-label these
    /// controller manifests as independent v2 provider observations.
    Legacy {
        development: &'a serde_json::Value,
        change: &'a serde_json::Value,
        manifests: &'a [serde_json::Value],
    },
}
impl Calls<'_> {
    fn inspect(&self, b: &ServiceBinding, f: &Chain, now: u64) -> Result {
        match self {
            Self::Metered {
                meter,
                permit,
                proxy,
                provider,
            } => ensure(
                meter.binding == b
                    && permit.policy(b, now)? == Policy::FixtureOnly
                    && f.permit_ref == digest("model_permit", permit)?
                    && f.local.order == permit.order
                    && f.local.base == permit.base
                    && f.local.model == permit.model
                    && meter.trace(permit, &f.local.development, proxy, provider, now)? == f.calls,
                "ineligible",
            ),
            Self::Legacy {
                development: d,
                change: c,
                manifests,
            } => {
                let p = &d["scope"]["model_permit"];
                ensure(
                    b.origin == Origin::Fixture
                        && p["provider"] == "synthetic"
                        && p["model"] == f.local.model
                        && p["origin"] == "fixture"
                        && p["order"] == f.local.order
                        && p["workspace"] == b.workspace
                        && p["repo_id"] == b.repo_id
                        && p["outbound"] == false
                        && p["expires_ms"].as_u64().is_some_and(|t| now < t)
                        && d["scope"]["mode"] == "local"
                        && d["scope"]["model_policy_ref"] == f.permit_ref
                        && digest("model_permit", p)? == f.permit_ref
                        && c["development_grant"] == f.local.development
                        && c["diff_digest"] == f.local.diff
                        && c["scope_ref"] == d["scope_digest"]
                        && manifests.len() == f.calls.len()
                        && manifests.len() <= 8,
                    "ineligible",
                )?;
                let mut last = d["scope_digest"].as_str().ok_or("ineligible")?;
                for (i, (m, id)) in manifests.iter().zip(&f.calls).enumerate() {
                    ensure(
                        m["previous"] == last
                            && m["origin"] == "fixture"
                            && m["fence"] == c["fence"]
                            && m["development"] == f.local.development
                            && m["permit"] == f.permit_ref
                            && m["round"] == i + 1
                            && m["receipt"].is_string()
                            && digest("consumed", m)? == *id,
                        "broken_chain",
                    )?;
                    last = id;
                }
                ensure(
                    c["consumed_context_ref"] == last
                        && manifests.last().is_some_and(|m| {
                            m["state"]["phase"] == "frozen"
                                && m["state"]["identity"] == c["confirmation"]
                        }),
                    "broken_chain",
                )
            }
        }
    }
}
/// The original controller supplies a fresh, signed snapshot of the entire
/// order. Its nonce and checkpoint are read independently of this payload.
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Projection {
    pub nonce: String,
    pub checkpoint: u64,
    pub current: Chain,
    pub calls: Vec<super::meter::Entry>,
    pub revoked: bool,
    pub sealed: String,
}
/// Nominal live data under test keys. A successful comparison returns no
/// capability, signed credential, production receipt or writable Submission.
pub struct DeliveryVector<'a> {
    pub meter: &'a Meter<'a>,
    pub snapshot: &'a Signed<Projection>,
    pub consent: &'a Signed<Consent>,
    pub mapping: &'a Signed<Mapping>,
    pub frozen: &'a Chain,
    pub review: &'a Reviewed,
    pub verification: &'a Signed<Attestation>,
    pub log: &'a [u8],
}
impl DeliveryVector<'_> {
    pub fn assess(
        &self,
        keys: &super::gateway::Keys,
        nonce: &str,
        checkpoint: u64,
        now: u64,
    ) -> Result {
        let b = self.meter.binding;
        let f = self.frozen;
        let view = &self.snapshot.body;
        let s = &self.consent.body.submission;
        let l = &f.local;
        ensure(
            b.origin == Origin::Live
                && hashes([&view.nonce])
                && view.nonce == nonce
                && view.checkpoint == checkpoint
                && checkpoint > 0
                && !view.revoked
                && view.current == *f
                && view.sealed == l.change,
            "stale",
        )?;
        self.snapshot
            .authenticate(b, Role::Controller, keys.get(Role::Controller))?;
        self.mapping
            .authenticate(b, Role::Admin, keys.get(Role::Admin))?;
        self.consent
            .authenticate(b, Role::Submit, keys.get(Role::Submit))?;
        s.validate(b, now)?;
        self.review.check(b, l)?;
        ensure(
            f.review == self.review.proof()
                && f.verification
                    == Verified::projected_digest(
                        b,
                        keys.get(Role::Verify),
                        l,
                        self.verification,
                        self.log,
                        f.until,
                    )?
                && f.trust_root == b.reference()?
                && f.until >= s.expires_at
                && s.expires_at - now <= 900000
                && f.consent(b, &self.mapping.body, s.approval.clone(), s.expires_at)?
                    == self.consent.body
                && f.local_intents.len() == 3
                && hashes(&f.local_intents)
                && f.local_intents
                    .iter()
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    == 3
                && f.stages == ["candidate", "pr", "build", "staging", "promote", "rollback"]
                && !view.calls.is_empty()
                && view.calls.len() == f.calls.len(),
            "ineligible",
        )?;
        let p = &view.calls[0].permit;
        let mut last = super::meter::first_call(p)?;
        let mut cost = 0u64;
        let mut requests = std::collections::BTreeSet::new();
        for (i, (e, id)) in view.calls.iter().zip(&f.calls).enumerate() {
            let (policy, consumed) =
                self.meter
                    .audit_call(e, keys.get(Role::Proxy), keys.get(Role::Provider), now)?;
            let Target::Inference(call) = &e.request.action else {
                return Err("invalid_call");
            };
            let bill = &e.bill.as_ref().ok_or("missing_history")?.body;
            cost = cost.checked_add(e.held).ok_or("overflow")?;
            ensure(
                policy == Policy::RequiresLiveProof
                    && e.permit == *p
                    && digest("model_permit", p)? == f.permit_ref
                    && p.order == l.order
                    && p.base == l.base
                    && p.model == l.model
                    && e.authorization.body.development == l.development
                    && call.frame.previous == last
                    && call.frame.round == i as u64 + 1
                    && requests.insert(&bill.provider_request)
                    && consumed == *id,
                "broken_chain",
            )?;
            last = consumed;
        }
        ensure(
            cost <= p.total
                && cost <= self.meter.account.ceiling
                && view.calls.len() as u64 <= p.calls.min(self.meter.account.calls),
            "over_budget",
        )
    }
}
pub struct Continuation<'a> {
    pub binding: &'a ServiceBinding,
    pub frozen: &'a Chain,
    pub current: &'a Chain,
    pub calls: Calls<'a>,
    pub reviewed: &'a Reviewed,
    pub verified: &'a Verified,
    pub mapping: &'a Signed<Mapping>,
    pub consent: &'a Signed<Consent>,
    pub admin: &'a Key,
    pub signer: &'a Key,
}
impl Continuation<'_> {
    /// Only the experiment adapter is implemented in G5. Even a successful
    /// offline vector cannot issue a credential for a live destination.
    pub fn fixture(&self, now: u64) -> Result<Submission> {
        let b = self.binding;
        ensure(b.origin != Origin::Live, "unsupported_capability")?;
        self.mapping.authenticate(b, Role::Admin, self.admin)?;
        self.consent.authenticate(b, Role::Submit, self.signer)?;
        let s = &self.consent.body.submission;
        s.validate(b, now)?;
        let f = self.frozen;
        self.calls.inspect(b, f, now)?;
        self.reviewed.check(b, &f.local)?;
        self.verified.check(b, &f.local, None, now)?;
        ensure(
            f.verification == self.verified.proof()
                && f.review == self.reviewed.proof()
                && f.until <= self.verified.until()
                && f == self.current
                && f.trust_root == b.reference()?
                && f.until >= s.expires_at
                && s.expires_at - now <= 900000
                && f.local_intents.len() == 3
                && f.local_intents
                    .iter()
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    == 3
                && hashes(&f.local_intents)
                && !f.calls.is_empty()
                && hashes(&f.calls)
                && hashes([&f.review, &f.verification])
                && (f.stages == ["candidate", "pr"]
                    || f.stages == ["build", "candidate", "pr", "promote", "rollback", "stage"])
                && f.consent(b, &self.mapping.body, s.approval.clone(), s.expires_at)?
                    == self.consent.body,
            "ineligible",
        )?;
        Ok(s.clone())
    }
}
/// Exact read-only material grant. The caller resolves content by digest,
/// never by an input-controlled path. No ambient credentials in the job.
pub struct Materials {
    principal: Principal,
    check: Check,
    refs: Vec<String>,
    until: u64,
}
impl Materials {
    pub fn issue(
        b: &ServiceBinding,
        r: &Signed<Request>,
        controller: &Key,
        until: u64,
        now: u64,
    ) -> Result<Self> {
        ensure(b.origin != Origin::Live, "unsupported_capability")?;
        r.authenticate(b, Role::Controller, controller)?;
        let r = &r.body;
        r.check(b, now)?;
        ensure(
            now < until
                && until <= r.expires_at
                && matches!(
                    r.action,
                    Target::Review(_)
                        | Target::Verify(_)
                        | Target::Ci(_)
                        | Target::Build(_)
                        | Target::PostMerge(_)
                ),
            "denied",
        )?;
        Ok(Self {
            principal: b.role(r.action.actor())?.clone(),
            check: r.lookup()?,
            refs: r.inputs.clone(),
            until,
        })
    }
    pub fn read(
        &self,
        key: &Key,
        r: &Request,
        now: u64,
        pool: &BTreeMap<String, Vec<u8>>,
    ) -> Result<Vec<Vec<u8>>> {
        ensure(
            self.principal.fingerprint == key.fingerprint()
                && self.principal.id == r.actor_ref
                && self.check == r.lookup()?
                && self.refs == r.inputs
                && now >= r.not_before
                && now < self.until
                && self.until <= r.expires_at,
            "denied",
        )?;
        self.refs
            .iter()
            .map(|id| {
                let bytes = pool.get(id).ok_or("incomplete")?;
                ensure(hash(bytes) == *id, "material_mismatch")?;
                Ok(bytes.clone())
            })
            .collect()
    }
}
