//! Frozen service contracts. No address, credential or caller-selected
//! protocol fallback in a request. The controller owns all authority inputs.
use super::{
    GitAlgorithm, GitOid, Origin, Validation, candidate::hash, canonical_version, digest_version,
};
use crate::delivery::sha256;
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::Sha256;
use std::collections::BTreeMap;

pub mod hosted;
pub mod inference;
pub mod release;

pub fn digest(kind: &str, value: &impl Serialize) -> Validation<String> {
    digest_version(kind, value, 2)
}
pub fn encode<T: Serialize>(value: &T) -> Validation<Vec<u8>> {
    let b = canonical_version("wire", value, 2)?;
    if b.len() > 1048576 {
        return Err("limit");
    }
    Ok(b[b"clade/wire/v2\n".len()..].to_vec())
}
/// Only canonical wire bytes, including nested objects. Reject duplicate keys,
/// positional structs, explicit nulls, unknown fields and unbounded integers.
pub fn decode<T: DeserializeOwned + Serialize>(b: &[u8]) -> Validation<T> {
    if b.len() > 1048576 {
        return Err("limit");
    }
    let v: T = serde_json::from_slice(b).map_err(|_| "invalid_wire")?;
    if encode(&v)? != b {
        return Err("invalid_wire");
    }
    Ok(v)
}
pub fn ensure(ok: bool, reason: &'static str) -> Validation {
    if ok { Ok(()) } else { Err(reason) }
}
pub fn name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}
pub fn hashes<'a>(items: impl IntoIterator<Item = &'a String>) -> bool {
    items.into_iter().all(|x| sha256(x))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Controller,
    Read,
    Hook,
    Ref,
    Pr,
    Merge,
    Review,
    Verify,
    Ci,
    Check,
    Build,
    Artifact,
    Preview,
    Stage,
    Promote,
    Rollback,
    Permit,
    Proxy,
    Provider,
    Submit,
    Admin,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Principal {
    pub id: String,
    pub key_version: u64,
    pub fingerprint: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceBinding {
    pub schema: String,
    pub origin: Origin,
    pub workspace: String,
    pub repo_id: String,
    pub service: String,
    pub instance: String,
    pub accounting_root: String,
    pub format: GitAlgorithm,
    pub policy: String,
    pub not_before: u64,
    pub expires_at: u64,
    pub roles: BTreeMap<Role, Principal>,
    pub max_files: usize,
    pub atomic_base_head: bool,
}
impl ServiceBinding {
    pub fn reference(&self) -> Validation<String> {
        ensure(
            self.schema == "clade.service.v2"
                && [
                    &self.workspace,
                    &self.repo_id,
                    &self.service,
                    &self.instance,
                ]
                .into_iter()
                .all(|s| name(s))
                && sha256(&self.policy)
                && sha256(&self.accounting_root)
                && self.not_before < self.expires_at
                && (1..=1024).contains(&self.max_files)
                && !self.roles.is_empty(),
            "unsupported_binding",
        )?;
        let mut actors = std::collections::BTreeSet::new();
        let mut keys = std::collections::BTreeSet::new();
        for p in self.roles.values() {
            ensure(
                name(&p.id)
                    && p.key_version > 0
                    && sha256(&p.fingerprint)
                    && actors.insert(&p.id)
                    && keys.insert(&p.fingerprint),
                "not_independent",
            )?;
        }
        digest("service_binding", self)
    }
    pub fn role(&self, r: Role) -> Validation<&Principal> {
        self.roles.get(&r).ok_or("wrong_service")
    }
    pub fn current(&self, now: u64) -> Validation {
        ensure(self.not_before <= now && now < self.expires_at, "stale")
    }
    pub fn native(&self, oid: &GitOid) -> bool {
        oid.valid() && oid.algorithm == self.format
    }
}
/// Non-serializable key selected from trusted storage, never from a body.
pub struct Key([u8; 32]);
impl Key {
    pub fn new(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
    pub fn fingerprint(&self) -> String {
        hash(&self.0)
    }
    fn signer(&self) -> Hmac<Sha256> {
        Hmac::<Sha256>::new_from_slice(&self.0).expect("fixed key")
    }
    pub fn verify_hook(&self, raw: &[u8], tag: &str) -> Validation {
        let mut mac = self.signer();
        mac.update(raw);
        verify(mac, tag.strip_prefix("sha256=").ok_or("invalid_signature")?)
    }
    pub fn sign<T: Serialize>(
        &self,
        b: &ServiceBinding,
        role: Role,
        body: T,
    ) -> Validation<Signed<T>> {
        let p = b.role(role)?;
        ensure(self.fingerprint() == p.fingerprint, "wrong_key")?;
        let mut msg = Signed {
            schema: 2,
            service_binding_ref: b.reference()?,
            role,
            issuer: p.id.clone(),
            key_version: p.key_version,
            body,
            proof: String::new(),
        };
        let mut mac = self.signer();
        mac.update(&msg.bytes()?);
        msg.proof = super::candidate::hex(&mac.finalize().into_bytes());
        Ok(msg)
    }
}
fn verify(mac: Hmac<Sha256>, tag: &str) -> Validation {
    ensure(sha256(tag), "invalid_signature")?;
    let mut bytes = [0; 32];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&tag[i * 2..i * 2 + 2], 16).map_err(|_| "invalid_signature")?;
    }
    mac.verify_slice(&bytes).map_err(|_| "invalid_signature")
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signed<T> {
    pub schema: u8,
    pub service_binding_ref: String,
    pub role: Role,
    pub issuer: String,
    pub key_version: u64,
    pub body: T,
    pub proof: String,
}
impl<T: Serialize> Signed<T> {
    fn bytes(&self) -> Validation<Vec<u8>> {
        canonical_version(
            "service_proof",
            &(
                self.schema,
                &self.service_binding_ref,
                self.role,
                &self.issuer,
                self.key_version,
                &self.body,
            ),
            2,
        )
    }
    pub fn authenticate(&self, b: &ServiceBinding, role: Role, key: &Key) -> Validation {
        let p = b.role(role)?;
        ensure(
            self.schema == 2
                && self.service_binding_ref == b.reference()?
                && role == self.role
                && p.id == self.issuer
                && p.key_version == self.key_version
                && key.fingerprint() == p.fingerprint,
            "wrong_service",
        )?;
        let mut mac = key.signer();
        mac.update(&self.bytes()?);
        verify(mac, &self.proof)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    rename_all = "snake_case",
    tag = "action",
    content = "target",
    deny_unknown_fields
)]
pub enum Target {
    Review(hosted::Local),
    Verify(hosted::Local),
    PublishRef(hosted::Submission),
    CreatePr(hosted::Submission),
    Ci(hosted::Proposal),
    Merge(hosted::Permit),
    PostMerge(release::Recheck),
    Build(release::Build),
    Preview(release::Preview),
    Install(release::Operation),
    Inference(inference::Call),
}
impl Target {
    pub fn actor(&self) -> Role {
        match self {
            Self::Review(_) => Role::Review,
            Self::Verify(_) | Self::PostMerge(_) => Role::Verify,
            Self::PublishRef(_) => Role::Ref,
            Self::CreatePr(_) => Role::Pr,
            Self::Ci(_) => Role::Ci,
            Self::Merge(_) => Role::Merge,
            Self::Build(_) => Role::Build,
            Self::Preview(_) => Role::Preview,
            Self::Install(op) => op.role(),
            Self::Inference(_) => Role::Proxy,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub schema: u8,
    pub origin: Origin,
    pub workspace: String,
    pub repo_id: String,
    pub service_binding_ref: String,
    pub action: Target,
    pub actor_ref: String,
    pub subject_ref: String,
    pub expected_state: String,
    pub inputs: Vec<String>,
    pub intent: String,
    pub not_before: u64,
    pub expires_at: u64,
}
impl Request {
    pub fn prepare(
        b: &ServiceBinding,
        action: Target,
        subject_ref: String,
        expected_state: String,
        inputs: Vec<String>,
        window: std::ops::Range<u64>,
    ) -> Validation<Self> {
        let actor_ref = b.role(action.actor())?.id.clone();
        let intent = match &action {
            Target::Merge(p) => p.intent()?,
            Target::Inference(c) => c.id()?,
            Target::Install(o) => o.intent.clone(),
            _ => digest(
                "service_intent",
                &(&b.workspace, &b.repo_id, &subject_ref, &action),
            )?,
        };
        let r = Self {
            schema: 2,
            origin: b.origin,
            workspace: b.workspace.clone(),
            repo_id: b.repo_id.clone(),
            service_binding_ref: b.reference()?,
            action,
            actor_ref,
            subject_ref,
            expected_state,
            inputs,
            intent,
            not_before: window.start,
            expires_at: window.end,
        };
        ensure(
            !r.inputs.is_empty()
                && r.inputs.len() <= 128
                && hashes(&r.inputs)
                && r.inputs
                    .iter()
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    == r.inputs.len()
                && hashes([&r.subject_ref, &r.expected_state, &r.intent])
                && b.not_before <= r.not_before
                && r.not_before < r.expires_at
                && r.expires_at <= b.expires_at,
            "invalid_request",
        )?;
        Ok(r)
    }
    pub fn check(&self, b: &ServiceBinding, now: u64) -> Validation {
        b.current(now)?;
        ensure(self.not_before <= now && now < self.expires_at, "stale")?;
        ensure(
            *self
                == Self::prepare(
                    b,
                    self.action.clone(),
                    self.subject_ref.clone(),
                    self.expected_state.clone(),
                    self.inputs.clone(),
                    self.not_before..self.expires_at,
                )?,
            "target_mismatch",
        )?;
        match &self.action {
            Target::Review(l) | Target::Verify(l) => l.validate(b),
            Target::PublishRef(s) | Target::CreatePr(s) => s.validate(b, now),
            Target::Ci(p) => p.validate(b),
            Target::Merge(p) => p.validate(b, self, now),
            Target::Build(k) => k.validate(b),
            Target::Preview(p) => p.validate(b),
            Target::PostMerge(m) => m.validate(b, now),
            Target::Install(op) => op.validate(b, self, now),
            Target::Inference(c) => c.validate(b, self, now),
        }
    }
    pub fn lookup(&self) -> Validation<Check> {
        Ok(Check {
            binding_ref: self.service_binding_ref.clone(),
            original_intent: self.intent.clone(),
            original_request_digest: digest("service_request", self)?,
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub binding_ref: String,
    pub original_intent: String,
    pub original_request_digest: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "status", deny_unknown_fields)]
pub enum Outcome {
    Pending,
    Conflict,
    Confirmed {
        applied_at: u64,
        actual: String,
        evidence_refs: Vec<String>,
    },
    NotApplied {
        closed_ms: u64,
        watermark: u64,
        permanent: bool,
        in_flight: bool,
        downstream_closed: bool,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub origin: Origin,
    pub check: Check,
    pub observed_at: u64,
    pub result: Outcome,
}
impl Signed<Receipt> {
    pub fn verify(
        &self,
        b: &ServiceBinding,
        k: &Key,
        r: &Request,
        sent: u64,
        now: u64,
    ) -> Validation {
        self.authenticate(b, r.action.actor(), k)?;
        let f = &self.body;
        ensure(
            f.origin == b.origin
                && r.origin == b.origin
                && f.check == r.lookup()?
                && r.service_binding_ref == b.reference()?
                && r.not_before <= sent
                && sent < r.expires_at
                && sent <= f.observed_at
                && f.observed_at <= now,
            "receipt_conflict",
        )?;
        match &f.result {
            Outcome::Pending | Outcome::Conflict => Ok(()),
            Outcome::Confirmed {
                applied_at,
                actual,
                evidence_refs,
            } => ensure(
                sent <= *applied_at
                    && *applied_at <= f.observed_at
                    && *applied_at < r.expires_at
                    && sha256(actual)
                    && !evidence_refs.is_empty()
                    && evidence_refs.len() <= 128
                    && hashes(evidence_refs),
                "invalid_result",
            ),
            Outcome::NotApplied {
                closed_ms,
                watermark,
                permanent,
                in_flight,
                downstream_closed,
            } => ensure(
                *permanent
                    && !*in_flight
                    && *downstream_closed
                    && *watermark > 0
                    && sent <= *closed_ms
                    && *closed_ms <= f.observed_at,
                "incomplete_closure",
            ),
        }
    }
    pub fn matches(&self, actual: &impl Serialize, refs: &[String]) -> Validation {
        let expected = digest("service_actual", actual)?;
        ensure(
            matches!(&self.body.result,Outcome::Confirmed{actual,evidence_refs,..} if *actual==expected&&evidence_refs==refs),
            "receipt_conflict",
        )
    }
}
