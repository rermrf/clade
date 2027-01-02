//! Verification only. No issuer, CLI evidence upload, or dispatch path.
use super::{
    AcceptanceSpec, Component, Kind, Observation, ProjectProfile, Record, Reference, Registry,
    SAFE_INTEGER, Stage, Validation, digest_version, ordered,
};
use crate::{CommitId, EventId, RunId, delivery::sha256, device::oid, fixed::Binding};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU64;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GitOid {
    pub algorithm: GitAlgorithm,
    pub value: CommitId,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum GitAlgorithm {
    Sha1,
    Sha256,
}
impl GitOid {
    pub fn valid(&self) -> bool {
        let expected = match self.algorithm {
            GitAlgorithm::Sha1 => 40,
            GitAlgorithm::Sha256 => 64,
        };
        self.value.as_str().len() == expected
            && oid(self.value.as_str())
            && self.value.as_str().bytes().any(|b| b != b'0')
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Subject {
    pub order: RunId,
    pub binding: Binding,
    pub profile: Reference,
    pub spec: Reference,
    pub policy_rev: u64,
    pub policy_digest: String,
    pub access_epoch: u64,
    pub base: GitOid,
    pub repo_id: crate::RepositoryId,
    pub plan_digest: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Issuer {
    pub principal: EventId,
    pub registry_rev: u64,
    pub verifier_digest: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Pass,
    Fail,
    Skipped,
    Timeout,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CheckResult {
    pub criterion_id: EventId,
    pub check_ref: Component,
    pub result_schema_ref: EventId,
    pub actual: Observation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
    pub verdict: Verdict,
    pub log_ref: EventId,
    pub log_sha256: String,
    pub elapsed_ms: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GitMaterial {
    pub role: String,
    pub object_kind: String,
    pub oid: GitOid,
    pub raw_sha256: String,
}
impl GitMaterial {
    pub fn digest(&self) -> Validation<String> {
        digest_version("git_material", self, 2)
    }
}
/// Digests identify the exact controlled inputs (e.g. H/T/D and review for a
/// candidate). The caller must obtain these from the authority, not the report.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Inputs {
    pub subject: Subject,
    pub stage: Stage,
    pub change_ref: String,
    pub subject_facts: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<EventId>,
    pub invocation_id: EventId,
    pub attempt: NonZeroU64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_materials: Option<Vec<GitMaterial>>,
    pub materials: Vec<String>,
    pub previous_evidence: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Statement {
    #[serde(flatten)]
    pub inputs: Inputs,
    pub issuer: Issuer,
    pub started_ms: u64,
    pub finished_ms: u64,
    pub valid_until_ms: u64,
    pub results: Vec<CheckResult>,
}
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct EvidenceSet {
    #[serde(flatten)]
    pub statement: Statement,
    pub attestation_ref: EventId,
}

// Reuse the existing Binding without changing the old signed shapes.
impl<'de> Deserialize<'de> for EvidenceSet {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error as _;
        #[derive(Deserialize)]
        struct Wire {
            #[serde(flatten)]
            statement: Statement,
            attestation_ref: EventId,
        }
        let raw = Box::<serde_json::value::RawValue>::deserialize(d)?;
        let invalid = || D::Error::custom("invalid_evidence");
        if raw.get().len() > 1024 * 1024 {
            return Err(invalid());
        }
        let wire: Wire = serde_json::from_str(raw.get()).map_err(|_| invalid())?;
        let value = Self {
            statement: wire.statement,
            attestation_ref: wire.attestation_ref,
        };
        let shape: serde_json::Value = serde_json::from_str(raw.get()).map_err(|_| invalid())?;
        if serde_json::to_value(&value).map_err(|_| invalid())? != shape {
            return Err(invalid());
        }
        Ok(value)
    }
}

/// Implemented in a trusted boundary. The test verifier is not a production
/// signer. Neither a verdict nor an attestation identifier is proof by itself.
pub trait Verifier {
    fn authentic(&self, issuer: &Issuer, reference: &EventId, statement_digest: &str) -> bool;
    fn log_matches(&self, reference: &EventId, sha256: &str) -> bool;
}

impl Record<EvidenceSet> {
    /// The signed record cannot include the locator for its own attestation.
    fn unsigned(&self) -> Record<&Statement> {
        Record {
            kind: self.kind,
            schema: self.schema,
            workspace: self.workspace.clone(),
            repo_id: self.repo_id.clone(),
            id: self.id.clone(),
            rev: self.rev,
            origin: self.origin,
            body: &self.body.statement,
        }
    }
    pub fn statement_digest(&self) -> Validation<String> {
        digest_version("evidence", &self.unsigned(), self.schema)
    }
    pub fn statement_bytes(&self) -> Validation<Vec<u8>> {
        super::canonical_version("evidence", &self.unsigned(), self.schema)
    }
}

pub struct Verification<'a> {
    pub registry: &'a Record<Registry>,
    pub profile: &'a Record<ProjectProfile>,
    pub spec: &'a Record<AcceptanceSpec>,
    pub expected: &'a Inputs,
    pub excluded_principals: &'a [EventId],
    pub now_ms: u64,
    pub deadline_ms: u64,
}
impl Verification<'_> {
    pub fn verify(&self, evidence: &Record<EvidenceSet>, verifier: &impl Verifier) -> Validation {
        if self.inspect(evidence, verifier)? {
            Ok(())
        } else {
            Err("check_failed")
        }
    }

    /// A genuine negative result still needs complete coverage and provenance.
    pub fn inspect(
        &self,
        evidence: &Record<EvidenceSet>,
        verifier: &impl Verifier,
    ) -> Validation<bool> {
        let mut success = true;
        let reg = self.registry;
        self.spec.validate_spec(self.profile, reg)?;
        let spec = &self.spec.body;
        let s = &evidence.body.statement;
        let input = &s.inputs;
        let subject = &input.subject;
        let cap = &self.profile.body.selected;
        if evidence.kind != Kind::Evidence
            || evidence.schema
                != if self.expected.git_materials.is_some() {
                    2
                } else {
                    1
                }
            || evidence.rev != 1
            || evidence.workspace != reg.workspace
            || evidence.repo_id != reg.repo_id
            || evidence.origin != reg.origin
            || evidence.id != input.invocation_id
            || subject.repo_id != reg.repo_id
            || !sha256(&subject.plan_digest)
            || input != self.expected
            || subject.profile != spec.profile
            || subject.spec != self.spec.reference()?
            || subject.policy_rev != reg.rev
            || subject.policy_digest != reg.reference()?.digest
            || subject.binding.design != spec.design.doc
            || subject.binding.generation.get() != spec.design.generation
            || !subject.base.valid()
            || !sha256(&input.change_ref)
            || !sha256(&input.subject_facts)
            || input.attempt.get() > u64::from(cap.budgets.attempts)
            || !cap.handlers.iter().any(|h| h.stage == input.stage)
        {
            return Err("evidence_mismatch");
        }
        let handler = cap
            .handlers
            .iter()
            .find(|h| h.stage == input.stage)
            .ok_or("evidence_mismatch")?;
        match (&input.environment, input.stage) {
            (Some(name), Stage::Staging | Stage::Promote | Stage::Rollback)
                if cap
                    .environments
                    .iter()
                    .any(|e| e.logical == *name && e.handler_ref == handler.component) => {}
            (None, Stage::Build | Stage::Candidate | Stage::Pr) => (),
            _ => return Err("environment_mismatch"),
        }
        if let Some(native) = &input.git_materials {
            // Candidate and pre-merge PR proofs bind B/H/T. A closed PR
            // recheck, build or installation also binds the actual merge M.
            let with_merge = match input.stage {
                Stage::Candidate => false,
                Stage::Pr => native.len() == 4,
                _ => true,
            };
            if native.len() != if with_merge { 4 } else { 3 }
                || native[0].oid != subject.base
                || native[1].oid == subject.base
                || native[2].oid == subject.base
                || native[2].oid == native[1].oid
            {
                return Err("invalid_materials");
            }
            if with_merge && native[..3].iter().any(|g| g.oid == native[3].oid) {
                return Err("invalid_materials");
            }
            for (m, (role, kind)) in native.iter().zip([
                ("base", "commit"),
                ("head", "commit"),
                ("tree", "tree"),
                ("merge", "commit"),
            ]) {
                if m.role != role
                    || m.object_kind != kind
                    || !m.oid.valid()
                    || m.oid.algorithm != subject.base.algorithm
                    || !sha256(&m.raw_sha256)
                    || !input.materials.contains(&m.digest()?)
                {
                    return Err("invalid_materials");
                }
            }
        }
        if !ordered(&input.materials, 128, |m| m)
            || (!input.previous_evidence.is_empty()
                && !ordered(&input.previous_evidence, 128, |m| m))
            || !input
                .materials
                .iter()
                .chain(&input.previous_evidence)
                .all(|m| sha256(m))
        {
            return Err("invalid_materials");
        }
        if s.issuer.principal != reg.body.issuer
            || s.issuer.registry_rev != reg.rev
            || s.issuer.verifier_digest != reg.body.verifier_digest
            || self.excluded_principals.is_empty()
            || self.excluded_principals.contains(&s.issuer.principal)
        {
            return Err("untrusted_issuer");
        }
        if s.started_ms > s.finished_ms
            || s.finished_ms > self.now_ms
            || self.now_ms >= s.valid_until_ms
            || s.valid_until_ms > self.deadline_ms
            || self.deadline_ms > SAFE_INTEGER
            || s.finished_ms - s.started_ms > u64::from(cap.budgets.seconds) * 1000
        {
            return Err("evidence_expired");
        }
        if !ordered(&s.results, 256, |r| &r.criterion_id) {
            return Err("invalid_results");
        }
        if !verifier.authentic(
            &s.issuer,
            &evidence.body.attestation_ref,
            &evidence.statement_digest()?,
        ) {
            return Err("invalid_attestation");
        }
        for r in &s.results {
            let c = spec
                .criteria
                .iter()
                .find(|c| c.id == r.criterion_id && c.stages.contains(&input.stage))
                .ok_or("unknown_result")?;
            if c.rule.check != r.check_ref
                || c.rule.result_schema_ref != r.result_schema_ref
                || !sha256(&r.log_sha256)
                || !verifier.log_matches(&r.log_ref, &r.log_sha256)
            {
                return Err("invalid_provenance");
            }
            if r.elapsed_ms as u64 > s.finished_ms - s.started_ms {
                return Err("invalid_duration");
            }
            if !r.actual.valid(r.result_schema_ref.as_str())
                || r.elapsed_ms > c.rule.timeout_ms
                || matches!(r.verdict, Verdict::Skipped | Verdict::Timeout)
            {
                return Err("invalid_result");
            }
            let passed = c.rule.matches(&r.actual) && r.exit.is_none_or(|exit| exit == 0);
            if (r.verdict == Verdict::Pass) != passed {
                return Err("false_verdict");
            }
            if c.required && (r.verdict != Verdict::Pass || !passed) {
                success = false;
            }
        }
        if spec.criteria.iter().any(|c| {
            c.required
                && c.stages.contains(&input.stage)
                && !s.results.iter().any(|r| r.criterion_id == c.id)
        }) {
            return Err("missing_result");
        }
        Ok(success)
    }
}
