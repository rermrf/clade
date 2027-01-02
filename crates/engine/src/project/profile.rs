//! A registry is an administrator-owned snapshot, never a project request.
use super::{Kind, Record, Reference, RegisteredCheck, Validation, ordered};
use crate::{
    EventId, RepositoryId,
    delivery::sha256,
    fixed::{covers, valid_path, valid_rules},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Build,
    Candidate,
    Pr,
    Promote,
    Rollback,
    #[serde(rename = "stage")]
    Staging,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Component {
    pub id: EventId,
    pub version: u32,
    pub digest: String,
}
impl Component {
    pub fn valid(&self) -> bool {
        self.version > 0 && sha256(&self.digest)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub id: EventId,
    pub platform: EventId,
    pub output_kind: EventId,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum FileOp {
    Add,
    Modify,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WriteRule {
    pub path: String,
    pub ops: Vec<FileOp>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LockInput {
    pub path: String,
    pub sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Toolchain {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processors: Option<super::processor::Suite>,
    pub image_digest: String,
    pub tools: Vec<Component>,
    pub lock_inputs: Vec<LockInput>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Handler {
    pub stage: Stage,
    #[serde(flatten)]
    pub component: Component,
    pub parameter_schema: EventId,
    pub params: Vec<EventId>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Environment {
    pub logical: EventId,
    pub controlled_target: EventId,
    pub handler_ref: Component,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Budgets {
    pub seconds: u32,
    pub attempts: u8,
    pub files: u8,
    pub bytes: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    pub repository: RepositoryId,
    pub project_root: String,
    pub target_branch: String,
    pub targets: Vec<Target>,
    pub read_rules: Vec<String>,
    pub write_rules: Vec<WriteRule>,
    pub toolchain: Toolchain,
    pub handlers: Vec<Handler>,
    pub required_checks: Vec<EventId>,
    pub environments: Vec<Environment>,
    pub data_class: EventId,
    pub budgets: Budgets,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectProfile {
    pub policy_ref: Reference,
    #[serde(flatten)]
    pub selected: Capabilities,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Registry {
    pub enabled: bool,
    /// Optional ordered, exact write sets under one administrator policy.
    /// The first compiler projection excludes only future Add slots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iterations: Option<[Vec<WriteRule>; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inspection_package: Option<String>,
    pub allowed: Capabilities,
    pub checks: Vec<RegisteredCheck>,
    pub issuer: EventId,
    pub verifier_digest: String,
}

fn path_ok(path: &str) -> bool {
    valid_path(path) && !path.split('/').any(|p| p.eq_ignore_ascii_case(".git"))
}
fn under_root(root: &str, path: &str) -> bool {
    path_ok(path) && (root == "." || path.strip_prefix(root).is_some_and(|s| s.starts_with('/')))
}
fn contains_rule(rules: &[String], path: &str) -> bool {
    if let Some(dir) = path.strip_suffix("/**") {
        rules.iter().filter_map(|v| v.strip_suffix("/**")).any(|r| {
            dir == r
                || dir
                    .strip_prefix(r)
                    .is_some_and(|tail| tail.starts_with('/'))
        })
    } else {
        covers(rules, path)
    }
}

impl Capabilities {
    fn validate(&self) -> Validation {
        let b = &self.budgets;
        if !(10..=3600).contains(&b.seconds)
            || !(1..=8).contains(&b.attempts)
            || !(1..=32).contains(&b.files)
            || !(1..=8 * 1024 * 1024).contains(&b.bytes)
        {
            return Err("invalid_budget");
        }
        let t = &self.toolchain;
        if let Some(suite) = &t.processors {
            suite.validate(self)?;
        }
        if self.target_branch != "main"
            || !ordered(&self.targets, 16, |v| &v.id)
            || !sha256(&t.image_digest)
            || !ordered(&t.tools, 32, |v| &v.id)
            || !t.tools.iter().all(Component::valid)
            || !ordered(&t.lock_inputs, 32, |v| &v.path)
            || !t
                .lock_inputs
                .iter()
                .all(|l| under_root(&self.project_root, &l.path) && sha256(&l.sha256))
        {
            return Err("invalid_toolchain");
        }
        if !(self.project_root == "." || path_ok(&self.project_root))
            || !valid_rules(&self.read_rules)
            || !ordered(&self.read_rules, 32, |v| v)
            || !self.read_rules.iter().all(|v| match v.strip_suffix("/**") {
                Some(dir) => dir == self.project_root || under_root(&self.project_root, dir),
                None => under_root(&self.project_root, v),
            })
            || !ordered(&self.write_rules, b.files.into(), |r| &r.path)
            || !self.write_rules.iter().all(|r| {
                under_root(&self.project_root, &r.path)
                    && covers(&self.read_rules, &r.path)
                    && ordered(&r.ops, 2, |v| v)
            })
        {
            return Err("invalid_path");
        }
        if !ordered(&self.handlers, 6, |h| &h.stage)
            || !self
                .handlers
                .iter()
                .all(|h| h.component.valid() && h.params.len() <= 16)
            || !ordered(&self.required_checks, 128, |v| v)
            || self.environments.len() > 8
            || (!self.environments.is_empty() && !ordered(&self.environments, 8, |e| &e.logical))
        {
            return Err("invalid_capability");
        }
        for h in &self.handlers {
            if matches!(h.stage, Stage::Staging | Stage::Promote | Stage::Rollback)
                && !self
                    .environments
                    .iter()
                    .any(|e| e.handler_ref == h.component)
            {
                return Err("invalid_environment");
            }
        }
        for env in &self.environments {
            if !self.handlers.iter().any(|h| {
                h.component == env.handler_ref
                    && matches!(h.stage, Stage::Staging | Stage::Promote | Stage::Rollback)
            }) {
                return Err("invalid_environment");
            }
        }
        Ok(())
    }
}

impl Registry {
    fn validate_iterations(&self) -> Validation {
        if self.inspection_package.is_some() != self.iterations.is_some()
            || self.inspection_package.as_ref().is_some_and(|d| !sha256(d))
        {
            return Err("invalid_registry");
        }
        let Some(pair) = &self.iterations else {
            return Ok(());
        };
        let allowed = &self.allowed;
        let suite = allowed
            .toolchain
            .processors
            .as_ref()
            .ok_or("invalid_registry")?;
        let mut union = std::collections::BTreeMap::new();
        for rules in pair {
            if !ordered(rules, 32, |w| &w.path)
                || !rules.iter().any(|w| w.ops == [FileOp::Add])
                || !rules.iter().any(|w| w.ops == [FileOp::Modify])
            {
                return Err("invalid_registry");
            }
            for w in rules {
                if w.ops.len() != 1
                    || !suite.compile.contains(&w.path)
                    || (w.ops == [FileOp::Add] && union.contains_key(&w.path))
                {
                    return Err("invalid_registry");
                }
                union
                    .entry(w.path.clone())
                    .or_insert_with(std::collections::BTreeSet::new)
                    .insert(w.ops[0]);
            }
        }
        if !union
            .into_iter()
            .map(|(path, ops)| WriteRule {
                path,
                ops: ops.into_iter().collect(),
            })
            .eq(allowed.write_rules.iter().cloned())
        {
            return Err("invalid_registry");
        }
        Ok(())
    }

    pub fn projection(&self, index: usize) -> Validation<Vec<String>> {
        let mut paths = self
            .allowed
            .toolchain
            .processors
            .as_ref()
            .ok_or("invalid_processors")?
            .compile
            .clone();
        if let Some(pair) = &self.iterations {
            match index {
                0 => paths.retain(|path| {
                    !pair[1]
                        .iter()
                        .any(|w| w.path == *path && w.ops == [FileOp::Add])
                }),
                1 => (),
                _ => return Err("invalid_processors"),
            }
        }
        Ok(paths)
    }

    fn processor_match(&self, p: &Capabilities) -> Validation<bool> {
        let mut expected = self.allowed.toolchain.processors.clone();
        if let Some(pair) = &self.iterations {
            let i = pair
                .iter()
                .position(|w| w == &p.write_rules)
                .ok_or("path_denied")?;
            let suite = expected.as_mut().ok_or("invalid_processors")?;
            suite.compile = self.projection(i)?;
            if pair[1]
                .iter()
                .any(|w| w.ops == [FileOp::Add] && i == 0 && covers(&p.read_rules, &w.path))
            {
                return Err("path_denied");
            }
        }
        Ok(p.toolchain.processors == expected)
    }
}

impl Record<Registry> {
    pub fn validate_registry(&self) -> Validation {
        if self.kind != Kind::Registry
            || self.id.as_str() != "registry"
            || !sha256(&self.body.verifier_digest)
        {
            return Err("invalid_registry");
        }
        self.reference()?;
        if !self.body.enabled {
            return Err("policy_withdrawn");
        }
        let allowed = &self.body.allowed;
        allowed.validate()?;
        self.body.validate_iterations()?;
        let checks = &self.body.checks;
        if !ordered(checks, 128, |c| &c.rule.check.id)
            || checks.iter().any(|c| !c.valid(allowed))
            || !allowed
                .required_checks
                .iter()
                .all(|id| checks.iter().any(|c| &c.rule.check.id == id))
        {
            return Err("invalid_registry");
        }
        Ok(())
    }

    pub fn validate_profile(&self, profile: &ProjectProfile) -> Validation {
        self.validate_registry()?;
        if profile.policy_ref != self.reference()? {
            return Err("stale_policy");
        }
        let a = &self.body.allowed;
        let p = &profile.selected;
        p.validate()?;
        if p.repository != a.repository
            || p.project_root != a.project_root
            || p.target_branch != a.target_branch
            || p.data_class != a.data_class
            || p.toolchain.image_digest != a.toolchain.image_digest
            || !self.body.processor_match(p)?
            || p.toolchain.lock_inputs != a.toolchain.lock_inputs
            || !p
                .toolchain
                .tools
                .iter()
                .all(|x| a.toolchain.tools.contains(x))
            || !p.targets.iter().all(|x| a.targets.contains(x))
            || !p.handlers.iter().all(|x| a.handlers.contains(x))
            || !p.environments.iter().all(|x| a.environments.contains(x))
        {
            return Err("capability_denied");
        }
        if !p.read_rules.iter().all(|r| contains_rule(&a.read_rules, r))
            || !p.write_rules.iter().all(|w| {
                a.write_rules
                    .iter()
                    .any(|r| r.path == w.path && w.ops.iter().all(|op| r.ops.contains(op)))
            })
        {
            return Err("path_denied");
        }
        let (b, limit) = (&p.budgets, &a.budgets);
        if b.seconds > limit.seconds
            || b.attempts > limit.attempts
            || b.files > limit.files
            || b.bytes > limit.bytes
        {
            return Err("budget_exceeded");
        }
        // Optional registered checks are the only possible coverage for some
        // stages. Require at least one eligible rule for every selected stage.
        let feasible = |c: &RegisteredCheck| {
            c.rule.timeout_ms <= b.seconds * 1000
                && c.stages
                    .iter()
                    .all(|s| p.handlers.iter().any(|h| h.stage == *s))
        };
        if !a
            .required_checks
            .iter()
            .all(|id| p.required_checks.contains(id))
            || !p.required_checks.iter().all(|id| {
                self.body
                    .checks
                    .iter()
                    .any(|c| &c.rule.check.id == id && feasible(c))
            })
            || !p.handlers.iter().all(|h| {
                self.body
                    .checks
                    .iter()
                    .any(|c| c.stages.contains(&h.stage) && feasible(c))
            })
        {
            return Err("missing_check");
        }
        Ok(())
    }
}
