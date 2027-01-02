//! Closed, versioned recipes. Only a registry can bind a recipe to an image.
//! Commands are never deserialized, assembled from paths or selected by language hints.
use super::{
    Capabilities, Component, GitOid, Reference, Stage, Toolchain, Validation,
    candidate::{Baseline, EditPlan, Upload, hash, portable},
    digest_version, ordered,
};
use crate::{EventId, delivery::sha256, fixed::covers};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const MODEL: &str = "structured-json-v2";
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Model,
    SelfTest,
    Verify,
    Build,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Recipe {
    Structured,
    RustCli,
    RustCliPool,
    /// Build only. Same pool, size-bounded ELF without debug or symbol tables.
    RustCliArtifact,
    RustWorkspace,
    Go,
    TypeScript,
}
pub const ENV: &[&str] = &[
    "PATH=/usr/local/cargo/bin:/usr/local/bin:/usr/bin:/bin:/opt/go/bin",
    "CARGO_HOME=/opt/cargo",
    "RUSTUP_HOME=/opt/rustup",
    "GOROOT=/opt/go",
    "CGO_ENABLED=0",
    "HOME=/tmp",
    "CARGO_NET_OFFLINE=true",
    "CARGO_TARGET_DIR=/tmp/target",
    "CARGO_BUILD_JOBS=1",
    "GOCACHE=/tmp/cache",
    "GOTOOLCHAIN=local",
    "GOPROXY=off",
    "GOENV=off",
    "GOMAXPROCS=1",
];
impl Recipe {
    pub fn pooled(self) -> bool {
        matches!(self, Self::RustCliPool | Self::RustCliArtifact)
    }
    pub fn environment(self) -> Vec<&'static str> {
        let mut env = ENV.to_vec();
        if self.pooled() {
            env.retain(|p| !p.starts_with("CARGO_BUILD_JOBS="));
            env.extend([
                "CARGO_BUILD_JOBS=2",
                "CARGO_PROFILE_TEST_DEBUG=0",
                "CARGO_INCREMENTAL=0",
            ]);
        }
        if self == Self::RustCliArtifact {
            env.extend([
                "CARGO_PROFILE_DEV_DEBUG=0",
                "CARGO_PROFILE_DEV_STRIP=symbols",
            ]);
        }
        env
    }
    pub fn timeout(self, limits: &Budget) -> u32 {
        if self.pooled() {
            90_000
        } else {
            limits.step_ms
        }
    }
    pub fn prepare(self) -> &'static [&'static str] {
        if self == Self::Go {
            &["/bin/cp", "-rs", "/opt/cache", "/tmp/cache"]
        } else {
            &[]
        }
    }
    pub fn test_entry(self, role: Role) -> &'static [&'static str] {
        if self == Self::TypeScript && matches!(role, Role::SelfTest | Role::Verify) {
            &["node", "/work/test.cjs"]
        } else {
            &[]
        }
    }
    pub fn argv(self, role: Role) -> Validation<&'static [&'static str]> {
        use Recipe::*;
        use Role::*;
        Ok(match (self, role) {
            (Structured, Model) => &["/opt/clade/editor"],
            (Structured, _) | (_, Model) => return Err("unsupported_handler"),
            (RustCliArtifact, SelfTest | Verify) => return Err("unsupported_handler"),
            (RustCli | RustCliPool | RustCliArtifact, Build) => &[
                "cargo",
                "build",
                "--locked",
                "--offline",
                "-p",
                "clade",
                "--message-format=json",
            ],
            (RustWorkspace, Build) => &[
                "cargo",
                "build",
                "--locked",
                "--offline",
                "--workspace",
                "--message-format=json",
            ],
            (RustCli | RustCliPool, _) => &[
                "cargo",
                "test",
                "--locked",
                "--offline",
                "-p",
                "clade",
                "--test",
                "cli",
                "--message-format=json",
            ],
            (RustWorkspace, _) => &[
                "cargo",
                "test",
                "--locked",
                "--offline",
                "--workspace",
                "--message-format=json",
            ],
            (Go, Build) => &[
                "/opt/go/bin/go",
                "build",
                "-mod=readonly",
                "-o",
                "/tmp/app",
                ".",
            ],
            (Go, _) => &["/opt/go/bin/go", "test", "-json", "-mod=readonly", "./..."],
            (TypeScript, Build) => &[
                "node",
                "/opt/typescript/lib/tsc.js",
                "--pretty",
                "false",
                "--outDir",
                "/tmp/site",
            ],
            (TypeScript, _) => &[
                "node",
                "/opt/typescript/lib/tsc.js",
                "--pretty",
                "false",
                "--noEmit",
            ],
        })
    }
    fn name(self) -> &'static str {
        match self {
            Self::Structured => "structured-json",
            Self::RustCli => "rust-cli",
            Self::RustCliPool => "rust-cli-pool",
            Self::RustCliArtifact => "rust-cli-artifact",
            Self::RustWorkspace => "rust-workspace",
            Self::Go => "go",
            Self::TypeScript => "typescript",
        }
    }
    fn locks(self) -> &'static [&'static str] {
        match self {
            Self::RustCli | Self::RustCliPool | Self::RustCliArtifact | Self::RustWorkspace => {
                &["Cargo.toml", "Cargo.lock"]
            }
            Self::Go => &["go.mod", "go.sum"],
            Self::TypeScript => &["package.json", "package-lock.json", "tsconfig.json"],
            _ => &[],
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProcessorRef {
    pub role: Role,
    pub id: EventId,
    pub version: u32,
    pub recipe: Recipe,
    pub implementation_sha256: String,
    pub image_digest: String,
    pub parameter_schema: EventId,
}
impl ProcessorRef {
    pub fn bind(role: Role, recipe: Recipe, image_digest: String) -> Validation<Self> {
        if !sha256(&image_digest) {
            return Err("invalid_toolchain");
        }
        let argv = recipe.argv(role)?;
        let name = match role {
            Role::Model => MODEL.into(),
            Role::SelfTest => format!("{}-test-v2", recipe.name()),
            Role::Verify => format!("{}-verify-v2", recipe.name()),
            Role::Build => format!("{}-build-v2", recipe.name()),
        };
        let implementation_sha256 = digest_version(
            "processor",
            &(
                role,
                recipe,
                argv,
                "linux-amd64",
                "fixed_v2",
                &image_digest,
                recipe.prepare(),
                recipe.test_entry(role),
                if role == Role::Model {
                    vec![]
                } else {
                    recipe.environment()
                },
                if recipe.pooled() {
                    "rust-cli-pool-v1:4096m-96p-2cpu-tmp2048-90s-guard14"
                } else {
                    "readonly-768m-96p-1cpu-tmp64"
                },
            ),
            2,
        )?;
        Ok(Self {
            role,
            id: name.try_into()?,
            version: 2,
            recipe,
            implementation_sha256,
            image_digest,
            parameter_schema: "fixed_v2".to_owned().try_into()?,
        })
    }
    pub fn check(&self, role: Role) -> Validation {
        if self != &Self::bind(role, self.recipe, self.image_digest.clone())? {
            return Err("unsupported_handler");
        }
        Ok(())
    }
    pub fn component(&self) -> Component {
        Component {
            id: self.id.clone(),
            version: self.version,
            digest: self.implementation_sha256.clone(),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Range {
    pub path: String,
    pub start: usize,
    pub end: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    pub window: usize,
    pub output: usize,
    pub total_output: usize,
    pub actions: usize,
    pub tests: usize,
    pub fee_micros: u64,
    pub step_ms: u32,
    pub log_bytes: usize,
}
impl Budget {
    pub fn validate(&self) -> Validation {
        if self.output.saturating_add(1024) >= self.window
            || !(1..=65536).contains(&self.window)
            || !(1..=524288).contains(&self.output)
            || !(self.output..=4194304).contains(&self.total_output)
            || !(3..=512).contains(&self.actions)
            || !(1..=8).contains(&self.tests)
            || self.fee_micros != 0
            || !(7000..=20000).contains(&self.step_ms)
            || !(1..=524288).contains(&self.log_bytes)
        {
            return Err("invalid_budget");
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Suite {
    pub schema: u8,
    pub model: ProcessorRef,
    pub test: ProcessorRef,
    pub verify: ProcessorRef,
    pub build: ProcessorRef,
    pub compile: Vec<String>,
    pub required_code: Vec<Range>,
    pub limits: Budget,
}
impl Suite {
    pub fn test_ms(&self) -> u32 {
        self.test.recipe.timeout(&self.limits)
    }
    pub fn fingerprint(&self) -> Validation<String> {
        digest_version("processors", self, 2)
    }
    pub fn components(&self) -> Vec<Component> {
        let mut v = [&self.model, &self.test, &self.verify, &self.build].map(|p| p.component());
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v.to_vec()
    }
    pub fn check(&self) -> Validation {
        self.model.check(Role::Model)?;
        self.test.check(Role::SelfTest)?;
        self.verify.check(Role::Verify)?;
        self.build.check(Role::Build)?;
        self.limits.validate()?;
        if self.schema != 2
            || self.verify.recipe != self.test.recipe
            || (self.build.recipe != self.test.recipe
                && !(self.build.recipe == Recipe::RustCliArtifact
                    && self.test.recipe == Recipe::RustCliPool
                    && self.build.image_digest == self.test.image_digest
                    && self.verify.image_digest == self.test.image_digest))
            || [&self.test, &self.verify, &self.build]
                .iter()
                .any(|p| p.image_digest == self.model.image_digest)
            || !ordered(&self.compile, 1024, |p| p)
            || self.compile.iter().any(|p| !portable(p))
            || self.required_code.len() > 32
            || !self.required_code.windows(2).all(|w| {
                w[0].path < w[1].path || (w[0].path == w[1].path && w[0].end <= w[1].start)
            })
            || self
                .required_code
                .iter()
                .any(|r| !portable(&r.path) || r.start >= r.end || r.end - r.start > 4096)
        {
            return Err("invalid_processors");
        }
        Ok(())
    }
    pub fn tools(&self, t: &Toolchain) -> Validation {
        self.check()?;
        if self.test.recipe == Recipe::TypeScript && !self.compile.iter().any(|p| p == "test.cjs") {
            return Err("invalid_toolchain");
        }
        if t.image_digest != self.test.image_digest
            || t.tools != self.components()
            || self
                .test
                .recipe
                .locks()
                .iter()
                .any(|p| !t.lock_inputs.iter().any(|l| l.path == *p))
            || t.lock_inputs
                .iter()
                .any(|l| !self.compile.contains(&l.path))
        {
            return Err("invalid_toolchain");
        }
        Ok(())
    }
    pub fn validate(&self, c: &Capabilities) -> Validation {
        self.tools(&c.toolchain)?;
        if c.project_root != "."
            || c.targets
                .iter()
                .any(|t| t.platform.as_str() != "linux-amd64")
            || self.test_ms() > c.budgets.seconds * 1000
            || self
                .required_code
                .iter()
                .any(|r| !covers(&c.read_rules, &r.path))
            || !c.required_checks.contains(&self.test.id)
            || !c.handlers.iter().any(|h| h.stage == Stage::Candidate)
        {
            return Err("invalid_processors");
        }
        for h in &c.handlers {
            let p = match h.stage {
                Stage::Candidate | Stage::Pr => &self.verify,
                Stage::Build => &self.build,
                _ => continue,
            };
            if h.component != p.component()
                || !h.params.is_empty()
                || h.parameter_schema != p.parameter_schema
            {
                return Err("unsupported_handler");
            }
        }
        Ok(())
    }
    pub fn check_plan(&self, plan: &EditPlan, s: &Baseline) -> Validation {
        self.tools(&plan.toolchain)?;
        if plan.model_image != self.model.image_digest
            || self.compile.iter().any(|path| {
                !s.files.iter().any(|f| f.path == *path)
                    && !plan.writes.iter().any(|w| w.path == *path)
            })
            || plan.writes.iter().any(|w| !self.compile.contains(&w.path))
        {
            return Err("invalid_checkout");
        }
        for r in &self.required_code {
            if !covers(&plan.allowed_reads, &r.path)
                || !s
                    .files
                    .iter()
                    .any(|f| f.path == r.path && f.text.get(r.start..r.end).is_some())
            {
                return Err("invalid_range");
            }
        }
        Ok(())
    }
}

pub fn manifest(files: &[Upload]) -> Validation<String> {
    if !ordered(files, 1024, |f| &f.path)
        || files
            .iter()
            .any(|f| !portable(&f.path) || !sha256(&f.sha256))
    {
        return Err("invalid_manifest");
    }
    digest_version("compile_input", &files, 2)
}
pub fn projected(s: &Suite, b: &Baseline, edits: &[Upload]) -> Validation<String> {
    let mut map = BTreeMap::new();
    for f in &b.files {
        if s.compile.contains(&f.path) {
            map.insert(f.path.clone(), Upload::from(f));
        }
    }
    for f in edits {
        if !s.compile.contains(&f.path) {
            return Err("path_denied");
        }
        map.insert(f.path.clone(), f.clone());
    }
    manifest(&map.into_values().collect::<Vec<_>>())
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Pass,
    CompileFailed,
    TestFailed,
    Timeout,
    ResourceExhausted,
    InfraError,
    Cancelled,
    Unknown,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub schema: u8,
    pub invocation: String,
    pub processor: ProcessorRef,
    pub draft_or_commit: String,
    pub input_manifest_digest: String,
    pub check_id: EventId,
    pub attempt: i64,
    pub started: u64,
    pub ended: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
    pub reason: Reason,
    pub log_ref: String,
    pub log_sha256: String,
    pub truncated: bool,
}
impl Observation {
    pub fn valid(&self, suite: &Suite) -> bool {
        self.schema == 2
            && self.processor == suite.test
            && self.check_id == suite.test.id
            && self.attempt > 0
            && self.started <= self.ended
            && self.ended <= super::SAFE_INTEGER
            && [
                &self.invocation,
                &self.draft_or_commit,
                &self.input_manifest_digest,
                &self.log_ref,
                &self.log_sha256,
            ]
            .iter()
            .all(|s| sha256(s))
            && !(self.signal.is_some() && self.exit.is_some())
            && self.exit.is_none_or(|n| (0..=255).contains(&n))
            && self.signal.is_none_or(|v| (1..=64).contains(&v))
            && self.log_ref == hash(self.invocation.as_bytes())
            && (self.reason != Reason::Pass
                || (self.exit == Some(0) && self.signal.is_none() && !self.truncated))
    }
}

impl Budget {
    /// Bytes/v1 includes framing. Leave 1024 units for the fixed adapter.
    pub fn input_window(&self) -> Validation<usize> {
        self.validate()?;
        Ok(self.window - self.output - 1024)
    }
}

/// Short-lived dispatch envelope. This is authenticated with the specific
/// checker transport identity, never the evidence-signing key or a device key.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CheckGrant {
    /// External, read-only integration test, staged only after validating H.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub black_box: Option<String>,
    pub invocation: String,
    pub principal: EventId,
    pub grant: String,
    pub plan_digest: String,
    pub profile: Reference,
    pub acceptance: Reference,
    pub head: GitOid,
    pub tree: GitOid,
    pub commit_sha256: String,
    pub manifest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub assertions: std::collections::BTreeMap<String, String>,
    pub issued_ms: u64,
    pub deadline_ms: u64,
}
impl CheckGrant {
    fn mac(&self, key: &[u8]) -> Validation<hmac::Hmac<sha2::Sha256>> {
        use hmac::{KeyInit, Mac};
        if key.len() < 32
            || self
                .black_box
                .as_ref()
                .is_some_and(|h| !sha256(h) || self.diff.is_none())
            || !sha256(&self.grant)
            || !sha256(&self.invocation)
            || !sha256(&self.manifest)
            || self.diff.as_ref().is_some_and(|v| !sha256(v))
            || (!self.assertions.is_empty() && self.diff.is_none())
            || !sha256(&self.commit_sha256)
            || !sha256(&self.plan_digest)
            || self.issued_ms >= self.deadline_ms
        {
            return Err("invalid_grant");
        }
        let mut m = hmac::Hmac::<sha2::Sha256>::new_from_slice(key).map_err(|_| "invalid_grant")?;
        m.update(&super::canonical_version(
            if self.black_box.is_some() {
                "experiment_check"
            } else {
                "verification_grant"
            },
            self,
            2,
        )?);
        Ok(m)
    }
    pub fn tag(&self, key: &[u8]) -> Validation<[u8; 32]> {
        use hmac::Mac;
        Ok(self.mac(key)?.finalize().into_bytes().into())
    }
    pub fn authenticate(&self, key: &[u8], tag: &[u8], now: u64) -> Validation {
        use hmac::Mac;
        if now < self.issued_ms || now >= self.deadline_ms {
            return Err("stale_verification");
        }
        self.mac(key)?
            .verify_slice(tag)
            .map_err(|_| "invalid_grant")
    }
    pub fn target(&self) -> Validation<String> {
        digest_version(
            "checked_commit",
            &(&self.head, &self.tree, &self.commit_sha256),
            2,
        )
    }
}
impl Observation {
    pub fn verifies(&self, g: &CheckGrant, suite: &Suite) -> bool {
        self.schema == 2
            && self.invocation == g.invocation
            && self.processor == suite.verify
            && self.check_id == suite.test.id
            && self.attempt == 1
            && self.started >= g.issued_ms
            && self.ended >= self.started
            && self.ended < g.deadline_ms
            && self.reason == Reason::Pass
            && self.exit == Some(0)
            && self.signal.is_none()
            && !self.truncated
            && self.input_manifest_digest == g.manifest
            && g.target().is_ok_and(|t| self.draft_or_commit == t)
            && self.log_ref == hash(g.invocation.as_bytes())
            && sha256(&self.log_sha256)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typescript_test_output_cannot_relabel_the_completed_typecheck() {
        let output = b"example of error TS2322: permission denied";
        for (exit, expected) in [
            (3, Reason::TestFailed),
            (0, Reason::Pass),
            (125, Reason::Unknown),
            (126, Reason::Unknown),
            (127, Reason::Unknown),
        ] {
            assert_eq!(
                classify(
                    Recipe::TypeScript,
                    Role::Verify,
                    Some(exit),
                    Some(0),
                    output,
                    b""
                ),
                expected
            );
        }
        for code in [None, Some(2)] {
            assert_eq!(
                classify(Recipe::TypeScript, Role::Verify, Some(0), code, b"", b""),
                Reason::Unknown
            );
        }
        assert_eq!(
            classify(
                Recipe::TypeScript,
                Role::Verify,
                Some(2),
                Some(2),
                b"error TS sample.ts(1,5): error TS2322: Type 'permission denied' is not assignable to type 'out of memory'.",
                b""
            ),
            Reason::CompileFailed
        );
    }

    #[test]
    fn role_image_recipe_and_digest_are_one_binding() {
        for recipe in [
            Recipe::RustCli,
            Recipe::RustCliPool,
            Recipe::RustWorkspace,
            Recipe::Go,
            Recipe::TypeScript,
        ] {
            let digest = hash(b"tool");
            let valid = ProcessorRef::bind(Role::SelfTest, recipe, digest.clone()).unwrap();
            assert_eq!(valid.check(Role::SelfTest), Ok(()));
            assert_eq!(valid.check(Role::Verify), Err("unsupported_handler"));
            assert!(ProcessorRef::bind(Role::Model, recipe, digest).is_err());
            let mut forged = valid.clone();
            forged.image_digest = hash(b"other");
            assert!(forged.check(Role::SelfTest).is_err());
            let mut forged = valid.clone();
            forged.implementation_sha256 = hash(b"wrong");
            assert!(forged.check(Role::SelfTest).is_err());
            let mut raw = serde_json::json!(valid);
            raw["args"] = serde_json::json!(["--free"]);
            assert!(serde_json::from_value::<ProcessorRef>(raw).is_err());
            assert_ne!(
                recipe.argv(Role::SelfTest).unwrap(),
                recipe.argv(Role::Build).unwrap()
            );
        }
    }
    #[test]
    fn stripped_artifact_is_an_explicit_build_only_binding() {
        let old = ProcessorRef::bind(Role::Build, Recipe::RustCliPool, hash(b"img")).unwrap();
        let new = ProcessorRef::bind(Role::Build, Recipe::RustCliArtifact, hash(b"img")).unwrap();
        new.check(Role::Build).unwrap();
        assert_ne!(old.implementation_sha256, new.implementation_sha256);
        assert!(
            new.recipe
                .environment()
                .contains(&"CARGO_PROFILE_DEV_STRIP=symbols")
        );
        assert!(
            !old.recipe
                .environment()
                .contains(&"CARGO_PROFILE_DEV_STRIP=symbols")
        );
        assert_eq!(old.recipe.argv(Role::Build), new.recipe.argv(Role::Build));
        for role in [Role::Model, Role::SelfTest, Role::Verify] {
            assert!(ProcessorRef::bind(role, new.recipe, hash(b"img")).is_err());
        }
    }
    #[test]
    fn fixed_offline_meter_reserves_response_space() {
        let mut b = Budget {
            window: 32768,
            output: 32768,
            total_output: 65536,
            actions: 5,
            tests: 2,
            fee_micros: 0,
            step_ms: 20000,
            log_bytes: 4096,
        };
        assert!(b.validate().is_err());
        b.output = 8192;
        assert_eq!(b.input_window(), Ok(23552));
        b.fee_micros = 1;
        assert!(b.validate().is_err());
    }
}

/// The first line is a host-produced, bounded envelope, not test stdout.
/// It is followed by the two original streams, in stdout/stderr order.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogHeader {
    pub schema: u8,
    pub instance: String,
    pub container: String,
    pub processor: ProcessorRef,
    pub reason: Reason,
    pub exit: Option<i32>,
    /// For the two-process TS recipe, only an observed zero allows the test.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub typecheck_exit: Option<i32>,
    pub signal: Option<i32>,
    pub truncated: bool,
    pub memory_peak: Option<u64>,
    pub pids_peak: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_usec: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scratch_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scratch_sampled_max_bytes: Option<u64>,
    pub oom_kill: Option<u64>,
    pub stdout_bytes: usize,
    pub stderr_bytes: usize,
}
pub fn classify(
    recipe: Recipe,
    role: Role,
    exit: Option<i32>,
    typecheck_exit: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
) -> Reason {
    let Some(code) = exit else {
        return Reason::Unknown;
    };
    if !recipe.test_entry(role).is_empty() {
        match typecheck_exit {
            // The host observed a successful tsc and dispatched the second
            // process. Its untrusted output is not a compiler diagnostic.
            Some(0) => {
                return match code {
                    0 => Reason::Pass,
                    // docker exec and a started test can both return these.
                    125..=127 => Reason::Unknown,
                    _ => Reason::TestFailed,
                };
            }
            Some(failed) if failed == code => {}
            _ => return Reason::Unknown,
        }
    } else if typecheck_exit.is_some() {
        return Reason::Unknown;
    }
    if matches!(code, 125..=127) {
        return Reason::InfraError;
    }
    let stderr = String::from_utf8_lossy(stderr);
    let stdout = String::from_utf8_lossy(stdout);
    let contains = |s: &str| stderr.contains(s) || stdout.contains(s);
    // Type error messages may quote arbitrary source literals. The host
    // independently overrides the result for truncation and cgroup OOM.
    if recipe == Recipe::TypeScript
        && stdout.lines().chain(stderr.lines()).any(|line| {
            line.split("error TS").skip(1).any(|trailing| {
                trailing
                    .split_once(':')
                    .is_some_and(|(id, _)| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
            })
        })
    {
        return if code == 0 {
            Reason::Unknown
        } else {
            Reason::CompileFailed
        };
    }
    let mut compiler = false;
    let mut tests = false;
    let mut ok = false;
    let mut rust_built = false;
    for line in stdout.lines() {
        // Cargo emits its JSON records before libtest. Quoted source in a
        // compiler diagnostic does not count as a test summary.
        if rust_built {
            tests |= line.starts_with("test result: FAILED.");
            ok |= line.starts_with("test result: ok.");
            continue;
        }
        if let Ok(e) = serde_json::from_str::<Value>(line) {
            match recipe {
                Recipe::RustCli
                | Recipe::RustCliPool
                | Recipe::RustCliArtifact
                | Recipe::RustWorkspace => {
                    compiler |=
                        e["reason"] == "compiler-message" && e["message"]["level"] == "error";
                    rust_built = e["reason"] == "build-finished" && e["success"] == true;
                }
                Recipe::Go => {
                    compiler |= e["Action"] == "build-fail" || e.get("FailedBuild").is_some();
                    tests |= e["Action"] == "fail" && e["Test"].is_string();
                    ok |= e["Action"] == "pass" && e["Test"].is_string();
                }
                _ => {}
            }
        }
    }
    match recipe {
        Recipe::TypeScript => {
            compiler = contains("error TS");
            ok = true;
        }
        Recipe::RustCli | Recipe::RustCliPool | Recipe::RustCliArtifact | Recipe::RustWorkspace
            if role == Role::Build =>
        {
            ok = rust_built
        }
        Recipe::Go if role == Role::Build => ok = true,
        _ => {}
    }
    // Structured outcomes take precedence over quoted OS errors in arbitrary
    // tool output. The host still overrides for OOM and truncated streams.
    if code != 0 && tests && !compiler {
        Reason::TestFailed
    } else if code != 0 && compiler {
        Reason::CompileFailed
    } else if code == 0 && ok && !compiler && !tests {
        Reason::Pass
    } else if contains("no space left on device")
        || contains("No space left on device")
        || contains("out of memory")
    {
        Reason::ResourceExhausted
    } else if contains("offline mode")
        || contains("module lookup disabled")
        || contains("read-only file system")
        || contains("permission denied")
        || contains("executable file not found")
    {
        Reason::InfraError
    } else {
        Reason::Unknown
    }
}

impl LogHeader {
    pub fn validate(raw: &[u8], o: &Observation, max: usize) -> Validation {
        let newline = raw
            .iter()
            .position(|&x| x == b'\n')
            .filter(|&n| n < 4096)
            .ok_or("invalid_provenance")?;
        let header: Self =
            serde_json::from_slice(&raw[..newline]).map_err(|_| "invalid_provenance")?;
        let size = raw.len() - newline - 1;
        if header.schema != 2
            || header.instance.len() != 36
            || !header.instance.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
            || !sha256(&header.container)
            || header.processor != o.processor
            || header.exit != o.exit
            || header.signal != o.signal
            || header.reason != o.reason
            || header.truncated != o.truncated
            || header.stdout_bytes.checked_add(header.stderr_bytes) != Some(size)
            || size > max
            || o.log_sha256 != hash(raw)
            || (o.reason == Reason::Pass
                && (header.oom_kill != Some(0)
                    || !header.memory_peak.is_some_and(|n| {
                        n > 0
                            && n <= if o.processor.recipe.pooled() {
                                4096u64 << 20
                            } else {
                                768 << 20
                            }
                    })
                    || o.processor.recipe.pooled()
                        && (header.cpu_usec.unwrap_or_default() == 0
                            || !matches!((header.scratch_bytes,header.scratch_sampled_max_bytes),(Some(end),Some(high)) if end<=high && high<=2048u64<<20))
                    || !header.pids_peak.is_some_and(|n| (1..=96).contains(&n))))
        {
            return Err("invalid_provenance");
        }
        let (stdout, stderr) = raw[newline + 1..].split_at(header.stdout_bytes);
        if o.reason == Reason::Pass
            && classify(
                o.processor.recipe,
                o.processor.role,
                o.exit,
                header.typecheck_exit,
                stdout,
                stderr,
            ) != Reason::Pass
        {
            return Err("invalid_provenance");
        }
        Ok(())
    }
}
