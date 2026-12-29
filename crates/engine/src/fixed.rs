//! Fixed single-design workflow. No storage or simulated actors here.
use crate::{CommitId, DocumentRef, Log, Manifest, RunId, SourceId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    CurrentPage,
    AllFiltered,
}

/// Git tree names, never OS paths. Only a trailing `/**` has special meaning.
pub fn valid_path(path: &str) -> bool {
    (1..=512).contains(&path.len())
        && path.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && part.len() <= 255
                && !part.ends_with(['.', ' '])
                && !part.starts_with(' ')
                && !part
                    .chars()
                    .any(|ch| ch.is_control() || "\\:*?\"<>|".contains(ch))
        })
}

pub fn valid_rules(rules: &[String]) -> bool {
    (1..=32).contains(&rules.len())
        && rules.iter().enumerate().all(|(i, rule)| {
            valid_path(rule.strip_suffix("/**").unwrap_or(rule)) && !rules[..i].contains(rule)
        })
}

pub fn covers(rules: &[String], path: &str) -> bool {
    valid_path(path)
        && rules.iter().any(|rule| match rule.strip_suffix("**") {
            Some(prefix) if prefix.ends_with('/') => path.starts_with(prefix),
            _ => path == rule,
        })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Binding {
    pub design: DocumentRef,
    pub generation: std::num::NonZeroU64,
    pub plan: DocumentRef,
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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Run {
    pub log: Log,
    pub path: String,
    pub base: CommitId,
    pub executor: SourceId,
    pub proof: Option<Evidence>,
}

impl Run {
    pub fn id(&self) -> &RunId {
        &self.log.manifest.run
    }

    pub fn binding(&self) -> Binding {
        let m = &self.log.manifest;
        Binding {
            design: m.design.clone(),
            generation: m.generation,
            plan: m.plan.clone(),
        }
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_paths_are_case_sensitive_and_component_bounded() {
        let rules = ["src/tasks/**".into(), "资料/说明.md".into()];
        assert!(valid_rules(&rules));
        assert!(covers(&rules, "src/tasks/csv/export.rs"));
        assert!(covers(&rules, "资料/说明.md"));
        for path in [
            "src/tasks2/a",
            "src/Tasks/a",
            "src/tasks",
            "资料/说明.md.bak",
        ] {
            assert!(!covers(&rules, path));
        }
        for path in [
            "", "../a", "./a", "a/", "/a", "a//b", "a/../b", "C:/a", "a\\b", "a/*", "a/**/b",
            "a/?", "a/\n", "a/.. ", "a/\0",
        ] {
            assert!(!valid_path(path));
            assert!(!valid_rules(&[path.into()]));
        }
        assert!(!valid_rules(&[]));
        assert!(!valid_rules(&["a".into(), "a".into()]));
    }

    #[test]
    fn approval_does_not_substitute_for_evidence_or_move_to_another_head() {
        let log: Log =
            serde_json::from_str(include_str!("../../../fixtures/m0/csv-r8.json")).unwrap();
        let mut run = Run {
            log,
            path: "src/a".into(),
            base: "b".to_string().try_into().unwrap(),
            executor: "B".to_string().try_into().unwrap(),
            proof: None,
        };
        let head = "h".to_string().try_into().unwrap();
        assert!(!run.verified(&head));
        let proof = Evidence {
            manifest: run.log.manifest.clone(),
            base: run.base.clone(),
            head: head.clone(),
            path: run.path.clone(),
            scope_ok: true,
            privacy_ok: true,
            review_ok: true,
        };
        run.proof = Some(proof.clone());
        assert!(run.verified(&head));
        assert!(!run.verified(&"other".to_string().try_into().unwrap()));
        run.proof = Some(Evidence {
            privacy_ok: false,
            ..proof.clone()
        });
        assert!(!run.verified(&head));
        run.proof = Some(proof);
        run.log.manifest.design.revision.0 = 9.try_into().unwrap();
        assert!(!run.verified(&head));
    }
}
