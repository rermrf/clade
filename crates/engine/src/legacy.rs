//! Frozen v1–v5 wire shapes and gates. Only the CSV compatibility path uses them.
use crate::{
    CommitId, EventId, Manifest, RepositoryId,
    delivery::{Gate, Operation, sha256},
    fixed::Run,
};
use serde::{Deserialize, Serialize};

pub const SUITE: &str = "csv-v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    CurrentPage,
    AllFiltered,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub manifest: Manifest,
    pub base: CommitId,
    pub head: CommitId,
    pub path: String,
    pub scope_ok: bool,
    pub privacy_ok: bool,
    pub review_ok: bool,
}

impl Run {
    pub fn verified(&self, head: &CommitId) -> bool {
        self.proof.as_ref().is_some_and(|proof| {
            proof.manifest == self.log.manifest
                && proof.path == self.path
                && proof.base == self.base
                && &proof.head == head
                && proof.scope_ok
                && proof.privacy_ok
                && proof.review_ok
        })
    }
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
            || self.suite != SUITE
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
            || self.suite != SUITE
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
