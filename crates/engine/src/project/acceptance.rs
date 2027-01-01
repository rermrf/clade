//! Structured tasks are independent of the Markdown plan syntax. Nothing here
//! interprets a command line, a repository script, or a model's verdict.
use super::{
    Capabilities, Component, DocumentRevision, Kind, ProjectProfile, Record, Reference, Registry,
    Stage, Validation, ordered,
};
use crate::{DocumentRef, EventId, delivery::sha256};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Observation {
    Exit(i32),
    Count(u32),
    Text(String),
    Members(Vec<String>),
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Matcher {
    EqualV1,
    AtLeastV1,
    AtMostV1,
}

impl Observation {
    pub(super) fn valid(&self, schema: &str) -> bool {
        let text = |s: &String| !s.trim().is_empty() && s.len() <= 1024 && !s.contains('\0');
        match self {
            Self::Exit(_) => schema == "exit_v1",
            Self::Count(_) => schema == "count_v1",
            Self::Text(s) => schema == "text_v1" && text(s),
            Self::Members(v) => {
                schema == "members_v1"
                    && (v.is_empty() || ordered(v, 128, |s| s))
                    && v.iter().all(text)
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub check: Component,
    pub inputs: Vec<EventId>,
    pub expected: Observation,
    pub matcher_ref: Matcher,
    pub result_schema_ref: EventId,
    pub verifier_policy_ref: EventId,
    pub log_policy: EventId,
    pub timeout_ms: u32,
}
impl Rule {
    pub(super) fn matches(&self, actual: &Observation) -> bool {
        if !actual.valid(self.result_schema_ref.as_str()) {
            return false;
        }
        match (self.matcher_ref, &self.expected, actual) {
            (Matcher::EqualV1, a, b) => a == b,
            (Matcher::AtLeastV1, Observation::Count(a), Observation::Count(b)) => b >= a,
            (Matcher::AtMostV1, Observation::Count(a), Observation::Count(b)) => b <= a,
            _ => false,
        }
    }
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RegisteredCheck {
    pub stages: Vec<Stage>,
    pub rule: Rule,
}
impl RegisteredCheck {
    pub(super) fn valid(&self, cap: &Capabilities) -> bool {
        let r = &self.rule;
        r.check.valid()
            && r.inputs.len() <= 32
            && r.matches(&r.expected)
            && (1..=cap.budgets.seconds * 1000).contains(&r.timeout_ms)
            && ordered(&self.stages, 6, |s| s)
            && self
                .stages
                .iter()
                .all(|s| cap.handlers.iter().any(|h| &h.stage == s))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub id: EventId,
    pub depends_on: Vec<EventId>,
    pub source: DocumentRef,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Criterion {
    pub id: EventId,
    pub task: EventId,
    pub source: DocumentRef,
    pub stages: Vec<Stage>,
    pub required: bool,
    #[serde(flatten)]
    pub rule: Rule,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AcceptanceSpec {
    pub profile: Reference,
    pub requirement: DocumentRevision,
    pub design: DocumentRevision,
    pub tasks: Vec<Task>,
    pub criteria: Vec<Criterion>,
    pub platform_gates: Vec<EventId>,
    pub target_id: EventId,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlanBinding {
    pub spec: Reference,
    pub tasks: Vec<EventId>,
}

impl Record<AcceptanceSpec> {
    pub fn validate_spec(
        &self,
        profile: &Record<ProjectProfile>,
        registry: &Record<Registry>,
    ) -> Validation {
        registry.validate_profile(&profile.body)?;
        let spec = &self.body;
        if self.kind != Kind::Acceptance
            || profile.kind != Kind::Profile
            || spec.profile != profile.reference()?
            || self.origin != registry.origin
            || profile.origin != registry.origin
            || self.workspace != registry.workspace
            || self.repo_id != registry.repo_id
        {
            return Err("invalid_reference");
        }
        spec.profile
            .check(Kind::Profile, &self.workspace, &self.repo_id)?;
        self.reference()?;
        if spec.requirement.doc.id == spec.design.doc.id
            || [&spec.requirement, &spec.design]
                .iter()
                .any(|r| r.generation == 0 || !sha256(&r.content_digest))
        {
            return Err("invalid_source");
        }
        let cap = &profile.body.selected;
        if !cap.targets.iter().any(|t| t.id == spec.target_id) {
            return Err("unknown_target");
        }
        let valid_source = |s: &DocumentRef| *s == spec.requirement.doc || *s == spec.design.doc;
        if !ordered(&spec.tasks, 128, |v| &v.id)
            || spec.tasks.iter().any(|t| {
                !valid_source(&t.source)
                    || (!t.depends_on.is_empty() && !ordered(&t.depends_on, 128, |d| d))
            })
        {
            return Err("invalid_task");
        }
        // Task IDs are sorted for hashing, not necessarily topologically.
        if let Some(suite) = &cap.toolchain.processors
            && !spec.criteria.iter().any(|c| {
                c.required
                    && c.stages.contains(&Stage::Candidate)
                    && (!cap.handlers.iter().any(|h| h.stage == Stage::Pr)
                        || c.stages.contains(&Stage::Pr))
                    && c.rule.check == suite.test.component()
                    && c.rule.timeout_ms == suite.test_ms()
                    && c.rule.expected == Observation::Exit(0)
                    && c.rule.matcher_ref == Matcher::EqualV1
            })
        {
            return Err("missing_check");
        }
        let mut resolved = BTreeSet::new();
        while resolved.len() < spec.tasks.len() {
            let before = resolved.len();
            for t in &spec.tasks {
                if t.depends_on.iter().all(|d| resolved.contains(d)) {
                    resolved.insert(&t.id);
                }
            }
            if before == resolved.len() {
                return Err("invalid_dependency");
            }
        }
        if !ordered(&spec.criteria, 256, |v| &v.id) || spec.platform_gates != cap.required_checks {
            return Err("invalid_criteria");
        }
        let mut covered = BTreeSet::new();
        let mut checks = BTreeSet::new();
        let mut stages = BTreeSet::new();
        for c in &spec.criteria {
            if resolved.contains(&c.id) {
                return Err("duplicate_id");
            }
            if !resolved.contains(&c.task) || !valid_source(&c.source) {
                return Err("invalid_source");
            }
            let rule = &c.rule;
            let registered = registry
                .body
                .checks
                .iter()
                .find(|entry| entry.rule.check.id == rule.check.id)
                .ok_or("unknown_check")?;
            if registered.rule != *rule
                || registered.stages != c.stages
                || rule.timeout_ms > cap.budgets.seconds * 1000
                || !c
                    .stages
                    .iter()
                    .all(|s| cap.handlers.iter().any(|h| h.stage == *s))
            {
                return Err("check_denied");
            }
            if c.required {
                covered.insert(&c.task);
                stages.extend(c.stages.iter().copied());
                checks.insert(&rule.check.id);
            }
        }
        if covered != resolved
            || !spec.platform_gates.iter().all(|id| checks.contains(id))
            || cap.handlers.iter().any(|h| !stages.contains(&h.stage))
        {
            return Err("missing_check");
        }
        Ok(())
    }
}
