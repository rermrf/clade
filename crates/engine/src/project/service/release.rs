//! Post-merge and release contracts. No provider or installation capability.
use super::*;
use hosted::Proposal;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Merged {
    pub number: i64,
    pub commit: GitOid,
    pub tree: GitOid,
    pub parents: Vec<GitOid>,
    pub actor: String,
    pub intent: String,
    pub trailer: String,
}
impl Merged {
    pub fn verify(&self, b: &ServiceBinding, p: &Proposal, intent: &str) -> Validation {
        p.validate(b)?;
        ensure(
            self.number == p.number
                && b.native(&self.commit)
                && !self.parents.contains(&self.commit)
                && self.commit != self.tree
                && self.tree == p.local.tree
                && self.parents == [p.local.base.clone(), p.local.head.clone()]
                && self.actor == b.role(Role::Merge)?.id
                && sha256(intent)
                && self.intent == intent
                && self.trailer == format!("Clade-Intent: {intent}"),
            "wrong_merge",
        )
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recheck {
    pub proposal: Proposal,
    pub merged: Merged,
    pub receipt: String,
    pub invocation: String,
    pub expires_at: u64,
}
impl Recheck {
    pub fn validate(&self, b: &ServiceBinding, now: u64) -> Validation {
        self.merged.verify(b, &self.proposal, &self.merged.intent)?;
        ensure(
            hashes([&self.receipt, &self.invocation])
                && now < self.expires_at
                && self.expires_at - now <= 900000,
            "invalid_grant",
        )
    }
    pub fn materials(&self) -> Validation<Vec<String>> {
        Ok(vec![
            self.receipt.clone(),
            digest("merged", &self.merged)?,
            self.proposal.local.acceptance.clone(),
            self.proposal.mapping.protection.clone(),
        ])
    }
    pub fn request(&self, b: &ServiceBinding, start: u64) -> Validation<Request> {
        Request::prepare(
            b,
            Target::PostMerge(self.clone()),
            self.invocation.clone(),
            digest("merged", &self.merged)?,
            self.materials()?,
            start..self.expires_at,
        )
    }
    pub fn allowed(
        &self,
        b: &ServiceBinding,
        original_fact: (&Request, &Signed<Receipt>),
        head: &GitOid,
        closed: bool,
        revoked: bool,
        now: u64,
    ) -> Validation {
        let (original, fact) = original_fact;
        self.validate(b, now)?;
        ensure(
            matches!(&original.action,Target::Merge(p) if p.proposal==self.proposal)
                && original.intent == self.merged.intent
                && fact.body.check == original.lookup()?
                && digest("receipt", fact)? == self.receipt
                && matches!(&fact.body.result,Outcome::Confirmed{actual,..} if *actual==digest("service_actual",&self.merged)?)
                && head == &self.merged.commit
                && closed
                && !revoked,
            "ineligible",
        )
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Build {
    pub merge: GitOid,
    pub tree: GitOid,
    pub build_policy: String,
    pub platform: String,
    pub toolchain: String,
    pub lock: String,
    pub profile_ref: String,
    pub spec_ref: String,
    pub inputs: Vec<String>,
}
impl Build {
    pub fn validate(&self, b: &ServiceBinding) -> Validation {
        ensure(
            b.native(&self.merge)
                && b.native(&self.tree)
                && self.merge != self.tree
                && name(&self.platform)
                && hashes([
                    &self.build_policy,
                    &self.toolchain,
                    &self.lock,
                    &self.profile_ref,
                    &self.spec_ref,
                ])
                && !self.inputs.is_empty()
                && hashes(&self.inputs),
            "invalid_build",
        )
    }
    pub fn key(&self) -> Validation<String> {
        digest("build", self)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub build: Build,
    pub key: String,
    pub sha256: String,
    pub evidence: String,
}
impl Signed<Artifact> {
    pub fn fetch(&self, b: &ServiceBinding, builder: &Key, k: &Build, bytes: &[u8]) -> Validation {
        self.authenticate(b, Role::Build, builder)?;
        k.validate(b)?;
        ensure(
            &self.body.build == k
                && self.body.key == k.key()?
                && !bytes.is_empty()
                && self.body.sha256 == hash(bytes)
                && sha256(&self.body.evidence),
            "artifact_mismatch",
        )
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    pub state_ref: String,
    pub artifact: Artifact,
    pub environment: String,
    pub target_id: String,
    pub previous: String,
    pub resources: Vec<String>,
}
impl Preview {
    pub fn validate(&self, b: &ServiceBinding) -> Validation {
        self.artifact.build.validate(b)?;
        ensure(
            sha256(&self.state_ref)
                && self.artifact.key == self.artifact.build.key()?
                && hashes([&self.artifact.sha256, &self.artifact.evidence])
                && name(&self.environment)
                && name(&self.target_id)
                && name(&self.previous)
                && !self.resources.is_empty()
                && self.resources.len() <= 128
                && self.resources.iter().all(|s| name(s))
                && self.resources.windows(2).all(|p| p[0] < p[1]),
            "invalid_preview",
        )
    }
    pub fn inspect(&self, changes: &BTreeMap<String, String>) -> Validation<String> {
        ensure(
            changes.keys().eq(self.resources.iter())
                && changes
                    .values()
                    .all(|s| matches!(s.as_str(), "create" | "update" | "no-op")),
            "unsafe_preview",
        )?;
        digest("preview", &(self, changes))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Stage,
    Promote,
    Rollback,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub schema: String,
    pub workspace: String,
    pub repo_id: String,
    pub intent: String,
    pub action: Action,
    pub environment: String,
    pub target_id: String,
    pub previous: String,
    pub delivery_id: String,
    pub m: GitOid,
    pub k: String,
    pub artifact: String,
    pub profile_ref: String,
    pub spec_ref: String,
    pub input_evidence_refs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_appendix_ref: Option<String>,
    pub policy_digest: String,
    pub expires_ms: u64,
}
impl Operation {
    pub fn role(&self) -> Role {
        match self.action {
            Action::Stage => Role::Stage,
            Action::Promote => Role::Promote,
            Action::Rollback => Role::Rollback,
        }
    }
    pub fn validate(&self, b: &ServiceBinding, r: &Request, now: u64) -> Validation {
        ensure(
            self.schema == "operation.v2"
                && self.workspace == b.workspace
                && self.repo_id == b.repo_id
                && b.native(&self.m)
                && hashes([
                    &self.artifact,
                    &self.profile_ref,
                    &self.spec_ref,
                    &self.k,
                    &self.intent,
                ])
                && self.policy_digest == b.policy
                && name(&self.environment)
                && name(&self.target_id)
                && name(&self.previous)
                && name(&self.delivery_id)
                && self.input_evidence_refs == r.inputs
                && self.expires_ms == r.expires_at
                && now < self.expires_ms
                && self.input_evidence_refs.len() == 2
                && self.source_appendix_ref.is_none() == (self.action == Action::Stage)
                && hashes(self.source_appendix_ref.iter())
                && r.expected_state == digest("previous", &self.previous)?
                && r.subject_ref == digest("operation", self)?,
            "invalid_operation",
        )
    }
    pub fn request(&self, b: &ServiceBinding, start: u64) -> Validation<Request> {
        Request::prepare(
            b,
            Target::Install(self.clone()),
            digest("operation", self)?,
            digest("previous", &self.previous)?,
            self.input_evidence_refs.clone(),
            start..self.expires_ms,
        )
    }
    pub fn authorize(
        &self,
        plan: &Preview,
        changes: &BTreeMap<String, String>,
        pointer: &str,
        source: &Source,
    ) -> Validation {
        self.authorize_attempt(plan, changes, pointer, source, None)
    }
    /// Only a failed, independently identified stage operation may have
    /// installed this same delivery. The caller checks its terminal receipt.
    pub fn authorize_attempt(
        &self,
        plan: &Preview,
        changes: &BTreeMap<String, String>,
        pointer: &str,
        source: &Source,
        failed: Option<&str>,
    ) -> Validation {
        let a = &plan.artifact;
        ensure(
            self.previous == pointer
                && self.previous == plan.previous
                && self.environment == plan.environment
                && self.target_id == plan.target_id
                && self.k == a.key
                && self.artifact == a.sha256
                && self.m == a.build.merge
                && self.profile_ref == a.build.profile_ref
                && self.spec_ref == a.build.spec_ref
                && self.delivery_id == source.delivery
                && self.policy_digest == source.policy
                && self.delivery_id != "empty"
                && match failed {
                    None => self.delivery_id != self.previous,
                    Some(id) => {
                        self.action == Action::Stage
                            && sha256(id)
                            && id != self.intent
                            && self.delivery_id == self.previous
                            && plan.state_ref
                                == digest(
                                    "installed_state",
                                    &(&self.environment, &self.target_id, id),
                                )?
                    }
                }
                && source.artifact == *a
                && self.input_evidence_refs == [a.evidence.clone(), plan.inspect(changes)?]
                && (self.action == Action::Stage
                    || self.source_appendix_ref.as_ref() == Some(&source.appendix)),
            "deployment_drift",
        )
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Installation {
    pub schema: String,
    pub operation_ref: String,
    pub operation_digest: String,
    pub applied_ms: u64,
    pub actual_previous: String,
    pub installed_sha256: String,
    pub result_evidence_ref: String,
    pub issuer: String,
    pub attestation_ref: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Results {
    pub operation_digest: String,
    pub spec_ref: String,
    pub installed_sha256: String,
    pub exits: BTreeMap<String, i32>,
}
impl Signed<Installation> {
    pub fn inspect(
        &self,
        b: &ServiceBinding,
        key: &Key,
        op: &Operation,
        readback: (&str, &[u8]),
        checks: (&Results, &[String]),
        window: std::ops::RangeInclusive<u64>,
    ) -> Validation<bool> {
        let (result, required) = checks;
        self.authenticate(b, op.role(), key)?;
        let i = &self.body;
        ensure(
            i.schema == "receipt.v2"
                && i.operation_ref == op.intent
                && i.operation_digest == digest("operation", op)?
                && i.issuer == self.issuer
                && window.contains(&i.applied_ms)
                && i.applied_ms < op.expires_ms
                && i.actual_previous == op.previous
                && i.installed_sha256 == hash(readback.1)
                && i.installed_sha256 == op.artifact
                && readback.0 == op.delivery_id
                && i.result_evidence_ref == digest("result", result)?
                && i.attestation_ref
                    == digest(
                        "installation_proof",
                        &(&op.intent, &i.result_evidence_ref, &i.issuer),
                    )?
                && result.operation_digest == i.operation_digest
                && result.spec_ref == op.spec_ref
                && result.installed_sha256 == i.installed_sha256
                && result.exits.contains_key("smoke")
                && result.exits.keys().eq(required.iter()),
            "installation_conflict",
        )?;
        Ok(result.exits.values().all(|x| *x == 0))
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub delivery: String,
    pub artifact: Artifact,
    pub appendix: String,
    pub design: String,
    pub epoch: u64,
    pub policy: String,
    pub paths: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    BaselineAdvanced,
    Revoked,
    TrustLost,
    PermissionChanged,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Eligibility {
    pub delivery: String,
    pub reason: Reason,
    pub actor: String,
    pub epoch: u64,
    pub time: u64,
    pub seq: u64,
}
impl Source {
    pub fn rollback(
        &self,
        current: &Self,
        previous: &str,
        events: &[Eligibility],
        watermark: u64,
    ) -> Validation {
        ensure(
            self.delivery == previous
                && self.delivery != current.delivery
                && hashes([&self.appendix, &self.paths, &self.policy, &self.design])
                && self.epoch == current.epoch
                && self.policy == current.policy
                && self.design == current.design
                && self.paths == current.paths
                && events.len() as u64 == watermark
                && events.iter().enumerate().all(|(n, e)| {
                    e.seq == n as u64 + 1
                        && e.delivery == self.delivery
                        && name(&e.actor)
                        && e.epoch == self.epoch
                        && matches!(e.reason, Reason::BaselineAdvanced)
                }),
            "ineligible_predecessor",
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reverified {
    pub invocation: String,
    pub grant: String,
    pub materials: Vec<String>,
    pub tree: GitOid,
    pub log: String,
    pub until: u64,
}
impl Signed<Reverified> {
    pub fn inspect(
        &self,
        b: &ServiceBinding,
        key: &Key,
        r: &Request,
        f: &Signed<Receipt>,
        log: &[u8],
        now: u64,
    ) -> Validation {
        self.authenticate(b, Role::Verify, key)?;
        f.verify(b, key, r, r.not_before, now)?;
        let Target::PostMerge(m) = &r.action else {
            return Err("wrong_service");
        };
        let a = &self.body;
        let expected = encode(&(
            &m.merged.commit,
            &m.merged.tree,
            &m.proposal.local.acceptance,
            0,
        ))?;
        ensure(
            *r == m.request(b, r.not_before)?
                && a.invocation == m.invocation
                && a.grant == digest("post_grant", m)?
                && a.materials == m.materials()?
                && a.tree == m.merged.tree
                && log == expected
                && a.log == hash(log)
                && a.until <= m.expires_at
                && now < a.until,
            "invalid_evidence",
        )?;
        f.matches(a, &[digest("post_merge", self)?])
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub proof: Signed<Artifact>,
    pub bytes: Vec<u8>,
}
impl Signed<Package> {
    pub fn inspect(
        &self,
        b: &ServiceBinding,
        store: &Key,
        builder: &Key,
        k: &Build,
        m: &Merged,
    ) -> Validation {
        self.authenticate(b, Role::Artifact, store)?;
        self.body.proof.fetch(b, builder, k, &self.body.bytes)?;
        ensure(
            m.commit == k.merge
                && m.tree == k.tree
                && self.body.proof.body.evidence
                    == digest("build_proof", &(m, k.key()?, &k.inputs))?,
            "wrong_build",
        )
    }
}
