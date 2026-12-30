//! Pure gates for the single-file, protected main-branch delivery policy.
use crate::{CommitId, EventId, RepositoryId, device::oid, fixed::Scope};
use serde::{Deserialize, Serialize};

type Gate = Result<(), &'static str>;

pub fn sha256(value: &str) -> bool {
    value.len() == 64 && oid(value)
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct MergeContract {
    pub repository: RepositoryId,
    pub full_name: String,
    pub repository_id: i64,
    pub number: u64,
    pub base: CommitId,
    pub head: CommitId,
    pub path: String,
    pub file_sha256: String,
    pub card: String,
    pub scope: Scope,
}

#[derive(Debug, Serialize)]
pub struct PullFact {
    pub number: u64,
    pub base: String,
    pub head: String,
    pub reviewer: u64,
    pub review_head: String,
    pub review_base: String,
    pub approved: bool,
    pub check_app: u64,
    pub check_head: String,
    pub external_id: String,
    pub success: bool,
}

impl MergeContract {
    /// The protected checker, not the device, attests the approved input and file.
    pub fn validate_pull(&self, pull: &PullFact, reviewer: u64, app: u64) -> Gate {
        if pull.number != self.number || pull.head != self.head.as_str() {
            return Err("head_mismatch");
        }
        if pull.base != self.base.as_str() {
            return Err("base_mismatch");
        }
        if !pull.approved
            || pull.reviewer != reviewer
            || pull.review_head != pull.head
            || pull.review_base != pull.base
        {
            return Err("missing_review");
        }
        if pull.check_app != app
            || pull.check_head != pull.head
            || !pull.success
            || pull.external_id
                != format!("clade-v1:{}:{}:{}", self.card, pull.base, self.file_sha256)
        {
            return Err("missing_evidence");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    pub commit: String,
    pub artifact: String,
    pub suite: String,
    pub scope: Scope,
    pub file_sha256: String,
    pub exit: i32,
    pub changes: Vec<String>,
    pub log: EventId,
}

impl Preview {
    pub fn validate(&self, contract: &MergeContract, commit: &str) -> Gate {
        if self.commit != commit
            || self.scope != contract.scope
            || self.suite != "csv-v1"
            || self.file_sha256 != contract.file_sha256
            || self.exit != 0
            || !sha256(&self.artifact)
        {
            return Err("invalid_build");
        }
        // An allowlist, not a search for a few destructive verbs.
        if self.changes.len() > 64
            || !self
                .changes
                .iter()
                .all(|v| matches!(v.as_str(), "create" | "update" | "no-op"))
        {
            return Err("unsafe_preview");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Promote,
    Rollback,
}

/// The external deployer must compare `previous` atomically with its live
/// deployment ID (including null on first use), then persist the full receipt.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub intent: EventId,
    pub environment: String,
    pub action: String,
    pub previous: Option<EventId>,
    pub artifact: String,
    pub commit: String,
    pub evidence: String,
    pub expires_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub operation: Operation,
    pub installed_sha256: String,
    pub applied_ms: u64,
    pub smoke_exit: i32,
    pub a1_exit: i32,
    pub a2_exit: i32,
    pub suite: String,
    pub log: EventId,
}
impl Receipt {
    pub fn validate(&self, expected: &Operation) -> Gate {
        if &self.operation != expected
            || self.installed_sha256 != expected.artifact
            || self.suite != "csv-v1"
        {
            return Err("target_mismatch");
        }
        if self.applied_ms >= expected.expires_ms {
            return Err("deployment_expired");
        }
        if self.smoke_exit != 0 {
            return Err("smoke_failed");
        }
        if self.a1_exit != 0 || self.a2_exit != 0 {
            return Err("acceptance_failed");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn acceptance_needs_the_exact_operation_and_all_three_exit_codes() {
        let op = Operation {
            intent: "intent".to_string().try_into().unwrap(),
            action: "promote".into(),
            environment: "production".into(),
            previous: None,
            artifact: "a".repeat(64),
            commit: "b".repeat(40),
            evidence: "c".repeat(64),
            expires_ms: 100,
        };
        let r = Receipt {
            operation: op.clone(),
            installed_sha256: op.artifact.clone(),
            applied_ms: 99,
            suite: "csv-v1".into(),
            smoke_exit: 0,
            a1_exit: 0,
            a2_exit: 0,
            log: "log".to_string().try_into().unwrap(),
        };
        assert_eq!(r.validate(&op), Ok(()));
        assert_eq!(
            Receipt {
                applied_ms: 100,
                ..r.clone()
            }
            .validate(&op),
            Err("deployment_expired")
        );
        for invalid in [
            Receipt {
                a1_exit: 1,
                ..r.clone()
            },
            Receipt {
                a2_exit: 1,
                ..r.clone()
            },
        ] {
            assert_eq!(invalid.validate(&op), Err("acceptance_failed"));
        }
        let mut changed = op.clone();
        changed.previous = Some("other".to_owned().try_into().unwrap());
        assert_eq!(r.validate(&changed), Err("target_mismatch"));
        changed = op.clone();
        changed.action = "rollback".into();
        assert_eq!(r.validate(&changed), Err("target_mismatch"));
        changed = op;
        changed.evidence = "f".repeat(64);
        assert_eq!(r.validate(&changed), Err("target_mismatch"));
    }

    #[test]
    fn exact_review_and_protected_check_bind_the_whole_candidate() {
        let contract = MergeContract {
            full_name: "lab/tasks".into(),
            repository_id: 17,
            repository: "tasks".to_owned().try_into().unwrap(),
            number: 12,
            base: "a".repeat(40).try_into().unwrap(),
            head: "b".repeat(40).try_into().unwrap(),
            path: "a.json".into(),
            file_sha256: "c".repeat(64),
            card: "d".repeat(64),
            scope: Scope::CurrentPage,
        };
        let mut p = PullFact {
            number: 12,
            head: "b".repeat(40),
            base: "a".repeat(40),
            reviewer: 1,
            review_head: "b".repeat(40),
            review_base: "a".repeat(40),
            approved: true,
            check_app: 2,
            check_head: "b".repeat(40),
            external_id: format!(
                "clade-v1:{}:{}:{}",
                contract.card,
                contract.base.as_str(),
                contract.file_sha256
            ),
            success: true,
        };
        assert_eq!(contract.validate_pull(&p, 1, 2), Ok(()));
        assert_eq!(contract.validate_pull(&p, 1, 3), Err("missing_evidence"));
        p.review_head = "a".repeat(40);
        assert_eq!(contract.validate_pull(&p, 1, 2), Err("missing_review"));
        p.head = "e".repeat(40);
        assert_eq!(contract.validate_pull(&p, 1, 2), Err("head_mismatch"));
        let mut proof = Preview {
            commit: "f".repeat(40),
            artifact: "a".repeat(64),
            suite: "csv-v1".into(),
            scope: Scope::CurrentPage,
            file_sha256: contract.file_sha256.clone(),
            exit: 0,
            changes: vec!["update".into()],
            log: "log".to_owned().try_into().unwrap(),
        };
        assert_eq!(proof.validate(&contract, &proof.commit), Ok(()));
        assert_eq!(proof.validate(&contract, &p.head), Err("invalid_build"));
        for change in ["delete", "replace", "grant", "unknown"] {
            proof.changes[0] = change.into();
            assert_eq!(
                proof.validate(&contract, &proof.commit),
                Err("unsafe_preview")
            );
        }
    }
}
