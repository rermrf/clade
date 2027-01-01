use super::*;
use crate::project::{
    EvidenceSet, MergeKey, Record, Stage, Verification, Verifier, candidate::paths,
};
use serde_json::json;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Blob {
    pub blob_oid: GitOid,
    pub sha256: String,
    pub bytes: u64,
    pub mode: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub path: String,
    pub op: String,
    pub mode: String,
    pub after: Blob,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Blob>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Local {
    pub order: String,
    pub source_ref: String,
    pub development: String,
    pub change: String,
    pub acceptance: String,
    pub policy: String,
    pub base: GitOid,
    pub base_tree: GitOid,
    pub head: GitOid,
    pub tree: GitOid,
    pub diff: String,
    pub files: Vec<Entry>,
    pub author: String,
    pub device: String,
    pub model: String,
    pub signer: String,
}
impl Local {
    pub fn diff_digest(&self, repo: &str) -> Validation<String> {
        digest(
            "diff",
            &json!({"repo_id":repo,"base":self.base,"base_tree":self.base_tree,"candidate_tree":self.tree,"entries":self.files}),
        )
    }
    pub fn validate(&self, b: &ServiceBinding) -> Validation {
        ensure(
            hashes([&self.development, &self.change, &self.acceptance])
                && self.policy == b.policy
                && name(&self.source_ref)
                && name(&self.order)
                && [&self.base, &self.base_tree, &self.head, &self.tree]
                    .iter()
                    .all(|v| b.native(v))
                && self.head != self.base
                && self.tree != self.base_tree
                && self.diff == self.diff_digest(&b.repo_id)?
                && !self.files.is_empty()
                && self.files.len() <= b.max_files
                && self.files.windows(2).all(|x| x[0].path < x[1].path),
            "invalid_candidate",
        )?;
        paths(self.files.iter().map(|e| e.path.as_str()))?;
        for e in &self.files {
            ensure(
                e.mode == "100644"
                    && e.op == if e.before.is_some() { "modify" } else { "add" }
                    && e.before.as_ref() != Some(&e.after)
                    && e.before.iter().chain([&e.after]).all(|x| {
                        b.native(&x.blob_oid)
                            && sha256(&x.sha256)
                            && x.mode == e.mode
                            && x.bytes <= 1048576
                    }),
                "file_mismatch",
            )?;
        }
        let actors = [&self.author, &self.device, &self.model, &self.signer];
        ensure(
            actors.iter().all(|x| name(x))
                && actors.iter().collect::<BTreeSet<_>>().len() == 4
                && b.roles.values().all(|x| !actors.contains(&&x.id)),
            "not_independent",
        )
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mapping {
    pub source_ref: String,
    pub repository_id: i64,
    pub installation: u64,
    pub author: u64,
    pub reviewer: u64,
    pub check_app: u64,
    pub protection: String,
    pub build_policy: String,
    pub preview: String,
}
impl Mapping {
    pub fn validate(&self, l: &Local) -> Validation {
        ensure(
            self.repository_id > 0
                && self.installation > 0
                && self.source_ref == l.source_ref
                && self.author > 0
                && self.reviewer > 0
                && self.author != self.reviewer
                && self.check_app > 0
                && hashes([&self.protection, &self.build_policy])
                && name(&self.preview),
            "target_mismatch",
        )
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Submission {
    pub local: Local,
    pub mapping: Mapping,
    pub local_evidence: String,
    pub approval: String,
    pub disclosure: String,
    pub expires_at: u64,
}
impl Submission {
    pub fn disclosure(&self) -> Validation<String> {
        digest(
            "disclosure",
            &(
                &self.mapping,
                &self.local.head,
                &self.local.files,
                &self.local_evidence,
            ),
        )
    }
    pub fn validate(&self, b: &ServiceBinding, now: u64) -> Validation {
        self.local.validate(b)?;
        self.mapping.validate(&self.local)?;
        ensure(
            now < self.expires_at
                && self.disclosure == self.disclosure()?
                && hashes([&self.local_evidence, &self.approval]),
            "disclosure_mismatch",
        )
    }
    pub fn branch(&self) -> String {
        format!("clade/{}", self.local.change)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub local: Local,
    pub mapping: Mapping,
    pub number: i64,
    pub serial: u8,
    pub submit_ref: String,
}
impl Proposal {
    pub fn validate(&self, b: &ServiceBinding) -> Validation {
        self.local.validate(b)?;
        self.mapping.validate(&self.local)?;
        ensure(
            self.number > 0 && (1..=32).contains(&self.serial) && sha256(&self.submit_ref),
            "invalid_proposal",
        )
    }
    pub fn q(&self) -> Validation<String> {
        digest("proposal", self)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pull {
    pub number: i64,
    pub base: GitOid,
    pub head: GitOid,
    pub branch: String,
    pub destination: String,
    pub author: u64,
    pub open: bool,
    pub mergeable: bool,
    pub draft: bool,
    pub changes_requested: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub snapshot: String,
    pub cursor: u32,
    pub next: u32,
    pub total: usize,
    pub mapping: Mapping,
    pub protected: bool,
    pub pulls: Vec<Pull>,
    pub files: Vec<Entry>,
}
/// Each signed read is scoped to the current request nonce. A notification
/// provides no proof of repository state.
pub fn proposal(
    b: &ServiceBinding,
    s: &Submission,
    serial: u8,
    nonce: &str,
    pages: &[Signed<Page>],
    read: &Key,
    now: u64,
) -> Validation<Proposal> {
    b.current(now)?;
    s.validate(b, now)?;
    let first = &pages.first().ok_or("incomplete_snapshot")?.body;
    ensure(
        sha256(nonce)
            && first.snapshot == nonce
            && first.total == s.local.files.len()
            && pages.len() <= first.total
            && first.pulls.len() == 1,
        "incomplete_snapshot",
    )?;
    let p = &first.pulls[0];
    ensure(
        p.author == s.mapping.author
            && p.branch == s.branch()
            && p.destination == "main"
            && p.open
            && !p.draft
            && p.mergeable
            && !p.changes_requested
            && p.base == s.local.base
            && p.head == s.local.head,
        "pr_conflict",
    )?;
    let mut files = Vec::new();
    for (i, page) in pages.iter().enumerate() {
        page.authenticate(b, Role::Read, read)?;
        let x = &page.body;
        ensure(
            x.mapping == s.mapping
                && x.protected
                && x.snapshot == first.snapshot
                && x.total == first.total
                && x.pulls == first.pulls
                && x.cursor as usize == i + 1
                && x.next as usize == if i + 1 == pages.len() { 0 } else { i + 2 }
                && !x.files.is_empty()
                && x.files.len() <= first.total - files.len(),
            "incomplete_snapshot",
        )?;
        files.extend_from_slice(&x.files);
    }
    ensure(files == s.local.files, "file_mismatch")?;
    let proposal = Proposal {
        local: s.local.clone(),
        mapping: s.mapping.clone(),
        number: p.number,
        serial,
        submit_ref: digest("submit", s)?,
    };
    proposal.validate(b)?;
    Ok(proposal)
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    pub path: String,
    pub sha256: String,
    pub offset: u64,
    pub blocking: bool,
    pub log_sha256: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub session: String,
    pub subject: String,
    pub observations: Vec<Finding>,
}
/// Deliberately not deserializable. Only successful inspections mint these.
pub struct Reviewed {
    binding: String,
    local: String,
    proof: String,
}
impl Reviewed {
    pub fn proof(&self) -> &str {
        &self.proof
    }
    pub fn check(&self, b: &ServiceBinding, l: &Local) -> Validation {
        ensure(
            self.binding == b.reference()? && self.local == digest("local", l)?,
            "missing_review",
        )
    }
}
pub struct Verified {
    binding: String,
    local: String,
    proposal: Option<String>,
    proof: String,
    until: u64,
    invocation: String,
}
impl Verified {
    pub fn proof(&self) -> &str {
        &self.proof
    }
    pub fn until(&self) -> u64 {
        self.until
    }
    pub fn invocation(&self) -> &str {
        &self.invocation
    }
    pub fn check(
        &self,
        b: &ServiceBinding,
        l: &Local,
        p: Option<&Proposal>,
        now: u64,
    ) -> Validation {
        b.current(now)?;
        ensure(
            self.binding == b.reference()?
                && self.local == digest("local", l)?
                && self.proposal == p.map(Proposal::q).transpose()?
                && now < self.until,
            "stale_check",
        )
    }
    /// Small protocol vectors use an isolated issuer and one frozen exit rule.
    /// They cannot create an EvidenceSet or a live verification.
    pub fn vector(
        b: &ServiceBinding,
        key: &Key,
        l: &Local,
        q: Option<&Proposal>,
        a: &Signed<Attestation>,
        log: &[u8],
        until: u64,
    ) -> Validation<Self> {
        ensure(b.origin == Origin::Fixture, "unsupported_capability")?;
        Self::check_vector(b, key, l, q, a, log, until)
    }
    /// Project the isolated check into a nominal formal-policy test. Return
    /// only its digest. No Verified capability can escape this path.
    pub fn projected_digest(
        b: &ServiceBinding,
        key: &Key,
        l: &Local,
        a: &Signed<Attestation>,
        log: &[u8],
        until: u64,
    ) -> Validation<String> {
        Ok(Self::check_vector(b, key, l, None, a, log, until)?.proof)
    }
    fn check_vector(
        b: &ServiceBinding,
        key: &Key,
        l: &Local,
        q: Option<&Proposal>,
        a: &Signed<Attestation>,
        log: &[u8],
        until: u64,
    ) -> Validation<Self> {
        l.validate(b)?;
        a.authenticate(b, if q.is_some() { Role::Ci } else { Role::Verify }, key)?;
        let v = &a.body;
        let local = digest("local", l)?;
        let proposal = q.map(Proposal::q).transpose()?;
        ensure(
            q.is_none_or(|q| q.local == *l)
                && v.subject == *proposal.as_ref().unwrap_or(&local)
                && v.job_secrets.is_empty()
                && v.clean_tree == l.tree
                && v.diff == l.diff
                && sha256(&v.invocation)
                && until <= b.expires_at
                && log == b"exit:0"
                && v.statement
                    == digest(
                        "fixture_check",
                        &(&local, &l.acceptance, &v.subject, hash(log), until),
                    )?,
            "untrusted_verifier",
        )?;
        Ok(Self {
            binding: b.reference()?,
            local,
            proposal,
            proof: digest("fixture_attestation", a)?,
            until,
            invocation: v.invocation.clone(),
        })
    }
}
impl Signed<Review> {
    pub fn inspect(
        &self,
        b: &ServiceBinding,
        key: &Key,
        l: &Local,
        fresh: &str,
        logs: &BTreeMap<String, Vec<u8>>,
    ) -> Validation<Reviewed> {
        self.authenticate(b, Role::Review, key)?;
        l.validate(b)?;
        let r = &self.body;
        ensure(
            sha256(fresh)
                && r.session == fresh
                && r.subject == digest("local", l)?
                && r.observations.len() == l.files.len()
                && logs.len() == l.files.len(),
            "missing_review",
        )?;
        for (x, file) in r.observations.iter().zip(&l.files) {
            let log = logs.get(&x.path).ok_or("missing_review")?;
            ensure(
                !log.is_empty()
                    && log.len() <= 4096
                    && x.path == file.path
                    && x.sha256 == file.after.sha256
                    && x.offset < file.after.bytes
                    && hash(log) == x.log_sha256,
                "missing_review",
            )?;
            ensure(!x.blocking, "review_blocked")?;
        }
        Ok(Reviewed {
            proof: digest("review", self)?,
            binding: b.reference()?,
            local: r.subject.clone(),
        })
    }
}
/// Signed attestation is independent of the host and binds the new invocation
/// to the immutable statement. Verification still replays every frozen rule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attestation {
    pub statement: String,
    pub invocation: String,
    pub subject: String,
    pub job_secrets: Vec<String>,
    pub clean_tree: GitOid,
    pub diff: String,
}
pub struct Evidence<'a> {
    pub attestation: &'a Signed<Attestation>,
    pub logs: &'a BTreeMap<String, Vec<u8>>,
}
impl Verifier for Evidence<'_> {
    fn authentic(&self, _: &crate::project::Issuer, id: &crate::EventId, h: &str) -> bool {
        self.attestation.body.statement == h && self.attestation.body.invocation == id.as_str()
    }
    fn log_matches(&self, id: &crate::EventId, h: &str) -> bool {
        self.logs
            .get(id.as_str())
            .is_some_and(|x| !x.is_empty() && x.len() <= 1048576 && hash(x) == h)
    }
}
impl Evidence<'_> {
    pub fn verify(
        &self,
        b: &ServiceBinding,
        key: &Key,
        local: &Local,
        q: Option<&Proposal>,
        v: &Verification<'_>,
        record: &Record<EvidenceSet>,
    ) -> Validation<Verified> {
        b.current(v.now_ms)?;
        local.validate(b)?;
        let (role, stage) = if let Some(p) = q {
            p.validate(b)?;
            ensure(
                &p.local == local && p.q()? == v.expected.subject_facts,
                "stale_check",
            )?;
            (Role::Ci, Stage::Pr)
        } else {
            (Role::Verify, Stage::Candidate)
        };
        self.attestation.authenticate(b, role, key)?;
        let a = &self.attestation.body;
        let materials = v
            .expected
            .git_materials
            .as_ref()
            .ok_or("invalid_materials")?;
        ensure(
            v.expected.stage == stage
                && v.expected.change_ref == local.change
                && v.expected.subject.spec.digest == local.acceptance
                && v.expected.invocation_id.as_str() == a.invocation
                && a.subject == v.expected.subject_facts
                && v.registry.workspace.as_str() == b.workspace
                && v.registry.repo_id.as_str() == b.repo_id
                && v.registry.origin == b.origin
                && a.job_secrets.is_empty()
                && a.clean_tree == local.tree
                && a.diff == local.diff
                && materials
                    .iter()
                    .map(|m| &m.oid)
                    .eq([&local.base, &local.head, &local.tree])
                && ![
                    &local.device,
                    &local.author,
                    &local.model,
                    &local.signer,
                    &b.role(Role::Review)?.id,
                ]
                .iter()
                .any(|id| id.as_str() == v.registry.body.issuer.as_str()),
            "untrusted_verifier",
        )?;
        v.verify(record, self)?;
        Ok(Verified {
            binding: b.reference()?,
            local: digest("local", local)?,
            proposal: q.map(Proposal::q).transpose()?,
            proof: digest("verification", &(record, self.attestation))?,
            until: record.body.statement.valid_until_ms,
            invocation: a.invocation.clone(),
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckRun {
    pub id: u64,
    pub app: u64,
    pub name: String,
    pub head: GitOid,
    pub q: String,
    pub proof: String,
    pub passed: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    pub check: CheckRun,
    pub review_id: u64,
    pub reviewer: u64,
    pub approved: bool,
    pub dismissed: bool,
    pub after_check: u64,
    pub review_head: GitOid,
}
impl Signed<Decision> {
    pub fn confirm(
        &self,
        b: &ServiceBinding,
        key: &Key,
        p: &Proposal,
        run: &Signed<CheckRun>,
        writer: &Key,
        proof: &str,
    ) -> Validation<String> {
        self.authenticate(b, Role::Read, key)?;
        run.authenticate(b, Role::Check, writer)?;
        p.validate(b)?;
        let d = &self.body;
        let c = &d.check;
        ensure(
            c == &run.body
                && c.id > 0
                && c.app == p.mapping.check_app
                && c.name == "clade/verify-v2"
                && c.passed
                && c.q == p.q()?
                && c.proof == proof
                && sha256(proof)
                && c.head == p.local.head
                && d.after_check == c.id
                && d.review_id > 0
                && d.reviewer == p.mapping.reviewer
                && d.approved
                && !d.dismissed
                && d.review_head == c.head,
            "untrusted_check",
        )?;
        digest("pr_evidence", &(run, self))
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permit {
    pub proposal: Proposal,
    pub evidence: String,
    pub generation: u64,
    pub approval: String,
    pub digest: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub predecessor: Option<String>,
    pub expires_ms: u64,
}
pub fn merge_intent(
    repository_id: i64,
    number: i64,
    head: GitOid,
    generation: u64,
) -> Validation<String> {
    ensure(generation > 0, "invalid_permit")?;
    let key = MergeKey::github(repository_id, number, head)?;
    crate::project::digest("merge_intent", &(key, generation))
}
impl Permit {
    pub fn intent(&self) -> Validation<String> {
        let p = &self.proposal;
        // Same domain and serialization as G4's durable dispatch marker.
        merge_intent(
            p.mapping.repository_id,
            p.number,
            p.local.head.clone(),
            self.generation,
        )
    }
    pub fn validate(&self, b: &ServiceBinding, r: &Request, now: u64) -> Validation {
        self.proposal.validate(b)?;
        ensure(b.atomic_base_head, "unsupported")?;
        ensure(
            self.generation > 0
                && (self.generation == 1) == self.predecessor.is_none()
                && hashes(self.predecessor.iter())
                && hashes([&self.digest, &self.approval, &self.evidence])
                && self.expires_ms == r.expires_at
                && self.expires_ms > now
                && self.proposal.q()? == r.subject_ref
                && r.expected_state == self.evidence
                && r.inputs == std::slice::from_ref(&self.digest),
            "invalid_permit",
        )
    }
}
