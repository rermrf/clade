//! A native tree can retain more entries than a device may export.
use super::{
    GitAlgorithm, GitOid, Validation,
    candidate::{self, Baseline, File, hash},
    digest_version,
};
use crate::{EventId, RepositoryId, WorkspaceId, delivery::sha256, fixed::valid_path};
use serde::{Deserialize, Serialize};

pub fn preserved(path: &str) -> bool {
    valid_path(path)
        && path.split('/').all(|p| {
            let name = p.trim_start_matches('.');
            !name.is_empty() && !p.eq_ignore_ascii_case(".git") && candidate::portable(name)
        })
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BaselineRef {
    pub schema: u8,
    pub workspace: WorkspaceId,
    pub repo_id: RepositoryId,
    pub source_ref: EventId,
    pub format: GitAlgorithm,
    pub base: GitOid,
    pub base_tree: GitOid,
    pub manifest_ref: String,
    pub manifest_sha256: String,
    pub commit_sha256: String,
    pub file_count: usize,
    pub byte_count: usize,
    pub retention_policy_ref: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ManifestEntry {
    pub path: String,
    pub mode: String,
    pub blob_oid: GitOid,
    pub bytes: usize,
    pub sha256: String,
}
impl ManifestEntry {
    pub fn new(f: &File, format: GitAlgorithm) -> Self {
        Self {
            path: f.path.clone(),
            mode: "100644".into(),
            blob_oid: format.object("blob", f.text.as_bytes()),
            bytes: f.text.len(),
            sha256: hash(f.text.as_bytes()),
        }
    }
}
impl BaselineRef {
    pub fn create(
        workspace: WorkspaceId,
        repo_id: RepositoryId,
        source_ref: EventId,
        base: GitOid,
        s: &Baseline,
        policy: String,
    ) -> Validation<(Self, Vec<ManifestEntry>)> {
        let format = base.algorithm;
        let base_tree = candidate::file_tree(&s.files, format, true)?;
        if !base.valid()
            || base != format.object("commit", s.commit.as_bytes())
            || !sha256(&policy)
            || s.commit.contains('\0')
            || !s
                .commit
                .starts_with(&format!("tree {}\n", base_tree.value.as_str()))
        {
            return Err("baseline_mismatch");
        }
        let (headers, _) = s.commit.split_once("\n\n").ok_or("invalid_commit")?;
        for line in headers.lines().skip(1) {
            if line.starts_with("tree ") {
                return Err("invalid_commit");
            }
            if let Some(parent) = line.strip_prefix("parent ")
                && !(GitOid {
                    algorithm: format,
                    value: parent.to_owned().try_into()?,
                })
                .valid()
            {
                return Err("invalid_commit");
            }
        }
        let entries = s
            .files
            .iter()
            .map(|f| ManifestEntry::new(f, format))
            .collect::<Vec<_>>();
        let manifest_sha256 = digest_version("manifest", &entries, 2)?;
        let commit_sha256 = hash(s.commit.as_bytes());
        let manifest_ref = digest_version(
            "snapshot",
            &(
                &workspace,
                &repo_id,
                &source_ref,
                &base,
                &base_tree,
                &commit_sha256,
                &manifest_sha256,
                &policy,
            ),
            2,
        )?;
        Ok((
            Self {
                schema: 2,
                workspace,
                repo_id,
                source_ref,
                format,
                base,
                base_tree,
                manifest_ref,
                manifest_sha256,
                commit_sha256,
                file_count: entries.len(),
                byte_count: entries.iter().map(|e| e.bytes).sum(),
                retention_policy_ref: policy,
            },
            entries,
        ))
    }
    pub fn verify(&self, s: &Baseline) -> Validation<Vec<ManifestEntry>> {
        let (value, entries) = Self::create(
            self.workspace.clone(),
            self.repo_id.clone(),
            self.source_ref.clone(),
            self.base.clone(),
            s,
            self.retention_policy_ref.clone(),
        )?;
        if value != *self {
            return Err("baseline_mismatch");
        }
        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retention_is_not_checkout() {
        for path in [".agents/example", ".gitignore", "src/.nested"] {
            assert!(preserved(path));
            assert!(!candidate::portable(path));
        }
        for path in [
            ".GiT/config",
            "x/.git",
            "a/.aux.txt",
            ".git~1",
            "a/..",
            ".\\config",
            "src/../x",
        ] {
            assert!(!preserved(path));
        }
        assert_eq!(
            candidate::check_paths([".agents/x", ".Agents/y"], true),
            Err("path_collision")
        );
    }
}
