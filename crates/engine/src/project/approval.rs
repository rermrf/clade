//! Approval actions are distinct even when the same person can sign both.
use super::{GitOid, SAFE_INTEGER, Validation, digest};
use crate::{EventId, delivery::sha256, fixed::valid_path, workflow::Role};
use serde::{Deserialize, Serialize};
/// Physical PR exclusion is deliberately stronger than a workspace-local card key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct MergeKey {
    provider: &'static str,
    repository_id: i64,
    number: i64,
    head: GitOid,
}

impl MergeKey {
    pub fn github(repository_id: i64, number: i64, head: GitOid) -> Validation<Self> {
        if repository_id <= 0 || number <= 0 || !head.valid() {
            return Err("target_mismatch");
        }
        Ok(Self {
            provider: "github",
            repository_id,
            number,
            head,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Develop,
    SubmitPr,
    Merge,
    Promote,
    Rollback,
}

impl Purpose {
    pub fn name(self) -> &'static str {
        match self {
            Self::Develop => "develop",
            Self::SubmitPr => "submit_pr",
            Self::Merge => "merge",
            Self::Promote => "promote",
            Self::Rollback => "rollback",
        }
    }
    pub fn class(self) -> &'static str {
        match self {
            Self::Develop => "development",
            Self::SubmitPr | Self::Merge => "merge",
            Self::Promote => "release",
            Self::Rollback => "rollback",
        }
    }
    pub fn reviewed(self) -> bool {
        matches!(self, Self::Develop | Self::Merge)
    }
    pub fn max_ms(self) -> u64 {
        if self.reviewed() { 86_400_000 } else { 900_000 }
    }
    pub fn allows(self, role: Role) -> bool {
        match role {
            Role::Release => matches!(self, Self::Promote | Self::Rollback),
            Role::Approver => !matches!(self, Self::Promote | Self::Rollback),
            _ => self.reviewed(),
        }
    }
    pub fn effects(self) -> &'static [&'static str] {
        match self {
            Self::Develop => &["activate"],
            Self::SubmitPr => &["publish_ref", "create_pr"],
            Self::Merge => &["merge"],
            Self::Promote => &["promote"],
            Self::Rollback => &["rollback"],
        }
    }
}

/// Controlled test snapshots only. No live evidence producer or provider write
/// can consume these decisions. Each reference covers a complete frozen input.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrialCandidate {
    pub head: GitOid,
    pub tree: GitOid,
    pub diff: String,
    pub change: String,
    pub paths: Vec<String>,
    pub review: String,
    pub checks: String,
    pub reviewer: EventId,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum PriorDeployment {
    Empty {},
    Installed { id: EventId, artifact: String },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrialDeployment {
    pub intent: EventId,
    pub environment: EventId,
    pub commit: GitOid,
    pub build: EventId,
    pub artifact: String,
    pub appendix: String,
    pub acceptance: String,
    pub merge_signer: EventId,
    pub previous: PriorDeployment,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum TrialTarget {
    SubmitPr {
        candidate: TrialCandidate,
        branch: String,
        target: EventId,
        body_digest: String,
        disclosure: String,
    },
    Merge {
        candidate: TrialCandidate,
        pr: u64,
        proposal: String,
        ci: String,
        pr_review: String,
        protection: String,
        preview: EventId,
        build_policy: String,
    },
    Promote {
        deployment: TrialDeployment,
        stage: EventId,
    },
    Rollback {
        deployment: TrialDeployment,
        predecessor: EventId,
        current_parent: EventId,
    },
}
impl TrialTarget {
    pub fn purpose(&self) -> Purpose {
        match self {
            Self::SubmitPr { .. } => Purpose::SubmitPr,
            Self::Merge { .. } => Purpose::Merge,
            Self::Promote { .. } => Purpose::Promote,
            Self::Rollback { .. } => Purpose::Rollback,
        }
    }
    /// Business identity excludes the proposal serial, time, and approval ID.
    pub fn target_key(&self, repo: &crate::RepositoryId) -> Validation<String> {
        match self {
            Self::SubmitPr { branch, .. } => digest("trial_ref", &(repo, branch)),
            Self::Merge { pr, candidate, .. } => {
                digest("trial_merge", &(repo, pr, &candidate.head))
            }
            Self::Promote { deployment, .. } | Self::Rollback { deployment, .. } => digest(
                "trial_install",
                &(repo, &deployment.environment, &deployment.intent),
            ),
        }
    }
    pub fn validate(
        &self,
        base: &GitOid,
        paths: &[String],
        author: &EventId,
        signer: Option<&EventId>,
    ) -> Validation {
        let valid_oid = |v: &GitOid| {
            v.valid()
                && v.algorithm == base.algorithm
                && v.value.as_str().bytes().any(|c| c != b'0')
        };
        let candidate_ok = |c: &TrialCandidate| {
            valid_oid(&c.head)
                && &c.head != base
                && &c.tree != base
                && valid_oid(&c.tree)
                && c.head != c.tree
                && c.paths == paths
                && !paths.is_empty()
                && paths.iter().all(|s| valid_path(s))
                && &c.reviewer != author
                && signer != Some(&c.reviewer)
                && [&c.diff, &c.change, &c.review, &c.checks]
                    .iter()
                    .all(|s| sha256(s))
        };
        let deployment_ok = |d: &TrialDeployment| {
            valid_oid(&d.commit)
                && d.environment.as_str() == "isolated-release"
                && match &d.previous {
                    PriorDeployment::Empty {} => matches!(self, Self::Promote { .. }),
                    PriorDeployment::Installed { id, artifact } => {
                        id != &d.intent && sha256(artifact) && artifact != &d.artifact
                    }
                }
                && signer != Some(&d.merge_signer)
                && &d.merge_signer != author
                && [&d.artifact, &d.appendix, &d.acceptance]
                    .iter()
                    .all(|s| sha256(s))
        };
        let ok = match self {
            Self::SubmitPr {
                candidate,
                branch,
                target,
                body_digest,
                disclosure,
            } => {
                candidate_ok(candidate)
                    && branch.strip_prefix("clade/").is_some_and(|b| {
                        !b.is_empty()
                            && b.len() <= 128
                            && b.bytes()
                                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
                    })
                    && target.as_str() == "main"
                    && sha256(body_digest)
                    && sha256(disclosure)
            }
            Self::Merge {
                candidate,
                pr,
                proposal,
                ci,
                pr_review,
                protection,
                preview,
                build_policy,
            } => {
                candidate_ok(candidate)
                    && (1..=SAFE_INTEGER).contains(pr)
                    && preview.as_str() == "isolated-preview"
                    && [proposal, ci, pr_review, protection, build_policy]
                        .iter()
                        .all(|s| sha256(s))
            }
            Self::Promote { deployment, stage } => {
                deployment_ok(deployment)
                    && stage != &deployment.intent
                    && &deployment.commit != base
                    && !matches!(&deployment.previous,PriorDeployment::Installed{id,..} if id==stage)
            }
            Self::Rollback {
                deployment,
                predecessor,
                current_parent,
            } => {
                deployment_ok(deployment)
                    && predecessor == current_parent
                    && matches!(&deployment.previous, PriorDeployment::Installed{id,..} if id!=predecessor)
                    && predecessor != &deployment.intent
            }
        };
        if !base.valid() || signer == Some(author) || !ok {
            return Err("target_mismatch");
        }
        digest("trial", self).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_reviewed_actions_have_independent_seats() {
        for (purpose, signer, reviewed) in [
            (Purpose::Develop, Role::Approver, true),
            (Purpose::SubmitPr, Role::Approver, false),
            (Purpose::Merge, Role::Approver, true),
            (Purpose::Promote, Role::Release, false),
            (Purpose::Rollback, Role::Release, false),
        ] {
            assert_eq!(json!(purpose), purpose.name());
            assert_eq!(
                purpose.max_ms(),
                if reviewed { 86_400_000 } else { 900_000 }
            );
            for duty in [Role::Approver, Role::Release] {
                assert_eq!(purpose.allows(duty), duty == signer);
            }
            for duty in [Role::Safety, Role::Simplicity, Role::Source] {
                assert_eq!(purpose.allows(duty), reviewed);
            }
        }
        assert_eq!(Purpose::SubmitPr.class(), Purpose::Merge.class());
        assert_eq!(Purpose::SubmitPr.effects(), ["publish_ref", "create_pr"]);
        assert_eq!(Purpose::Merge.effects(), ["merge"]);
    }

    #[test]
    fn only_promotion_accepts_an_explicitly_empty_target() {
        let oid = |hex: &str| json!({"algorithm":"sha1","value":hex.repeat(40)});
        let base = serde_json::from_value(oid("a")).unwrap();
        let author = EventId::try_from("author".to_owned()).unwrap();
        let mut deployment = json!({"intent":"move","environment":"isolated-release","commit":oid("b"),"build":"build",
            "artifact":"a".repeat(64),"appendix":"b".repeat(64),"acceptance":"c".repeat(64),
            "merge_signer":"merger","previous":{"state":"empty"}});
        let promote = |d: &serde_json::Value| {
            serde_json::from_value::<TrialTarget>(
                json!({"action":"promote","deployment":d,"stage":"stage"}),
            )
            .unwrap()
        };
        let back = |d: &serde_json::Value| {
            serde_json::from_value::<TrialTarget>(json!({"action":"rollback","deployment":d,"predecessor":"prior","current_parent":"prior"})).unwrap()
        };
        assert_eq!(
            promote(&deployment).validate(&base, &[], &author, None),
            Ok(())
        );
        assert_eq!(
            back(&deployment).validate(&base, &[], &author, None),
            Err("target_mismatch")
        );
        deployment["previous"] =
            json!({"state":"installed","id":"current","artifact":"d".repeat(64)});
        deployment["commit"] = oid("a");
        assert_eq!(
            back(&deployment).validate(&base, &[], &author, None),
            Ok(())
        );
        let repo = "books".to_owned().try_into().unwrap();
        assert_eq!(
            promote(&deployment).target_key(&repo).unwrap(),
            back(&deployment).target_key(&repo).unwrap()
        );
        deployment["previous"]["artifact"] = deployment["artifact"].clone();
        assert_eq!(
            back(&deployment).validate(&base, &[], &author, None),
            Err("target_mismatch")
        );
    }
}
