//! Local checker worker. Inputs are supplied by the independent checker,
//! never by the candidate, model, or a command string from a request.
use super::setting;
use clade_engine::project::{
    AcceptanceSpec, ProjectProfile, Record, Registry,
    candidate::{EditPlan, hex},
    processor::{Budget, CheckGrant, ProcessorRef, Recipe, Role, Suite},
};
use clade_runner::{IndependentCheck, VerifierLedger};
use serde::Deserialize;
use serde_json::json;
use std::{io::Read, path::PathBuf};

pub fn processors(image: String) -> Result<(), &'static str> {
    let suite = Suite {
        schema: 2,
        model: ProcessorRef::bind(
            Role::Model,
            Recipe::Structured,
            clade_engine::device::context::agent::v2::IMAGE.into(),
        )?,
        test: ProcessorRef::bind(Role::SelfTest, Recipe::RustWorkspace, image.clone())?,
        verify: ProcessorRef::bind(Role::Verify, Recipe::RustWorkspace, image.clone())?,
        build: ProcessorRef::bind(Role::Build, Recipe::RustWorkspace, image.clone())?,
        compile: [
            "Cargo.lock",
            "Cargo.toml",
            "src/lib.rs",
            "src/normalize.rs",
            "src/types.rs",
            "tests/protected.rs",
        ]
        .map(String::from)
        .to_vec(),
        required_code: vec![],
        limits: Budget {
            window: 65536,
            output: 16384,
            total_output: 196608,
            tests: 3,
            actions: 64,
            fee_micros: 0,
            step_ms: 20000,
            log_bytes: 65536,
        },
    };
    suite.check()?;
    println!(
        "{}",
        json!({"processors":suite,"fingerprint":suite.fingerprint()?,"tools":suite.components(),"image_digest":image,"timeout_ms":suite.test_ms()})
    );
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    registry: Record<Registry>,
    profile: Record<ProjectProfile>,
    acceptance: Record<AcceptanceSpec>,
    plan: EditPlan,
    repo: PathBuf,
    scratch: PathBuf,
    ledger: PathBuf,
    active: PathBuf,
    black_box: Option<String>,
    grant: CheckGrant,
    dispatch_mac: String,
}
pub async fn verify(delivery: bool) -> Result<(), &'static str> {
    let mut bytes = vec![];
    std::io::stdin()
        .take(524289)
        .read_to_end(&mut bytes)
        .map_err(|_| "invalid_job")?;
    if bytes.len() > 524288 {
        return Err("invalid_job");
    }
    let job: Job = serde_json::from_slice(&bytes).map_err(|_| "invalid_job")?;
    let key = setting("CLADE_PUBLICATION_VERIFY")?;
    let grant = &job.grant;
    let tag = grant.tag(key.as_bytes())?;
    if hex(&tag) != job.dispatch_mac
        || grant.black_box.is_none() != delivery
        || job.black_box.is_none() != delivery
        || grant.diff.is_none()
        || job.registry.origin != job.profile.origin
        || job.registry.origin != job.acceptance.origin
    {
        return Err("invalid_grant");
    }
    let ledger = VerifierLedger::open(&job.ledger)?;
    let check = IndependentCheck {
        ledger: &ledger,
        registry: &job.registry,
        profile: &job.profile,
        acceptance: &job.acceptance,
        plan: &job.plan,
        head: &grant.head,
        tree: &grant.tree,
        commit_sha256: &grant.commit_sha256,
        manifest: &grant.manifest,
        invocation: &grant.invocation,
        principal: &job.registry.body.issuer,
        authorization: grant,
        mac: &tag,
    };
    let active = || {
        std::fs::symlink_metadata(&job.active).is_ok_and(|m| m.is_file() && m.len() == 64)
            && std::fs::read_to_string(&job.active).is_ok_and(|id| id == grant.grant)
    };
    let observation = check
        .verify_with_suite(
            &job.repo,
            &job.scratch,
            &setting("CLADE_DOCKER_ENDPOINT")?,
            key.as_bytes(),
            job.black_box.as_deref(),
            active,
        )
        .await?;
    let log = std::fs::read(job.ledger.join(format!("test-{}.log", observation.log_ref)))
        .map_err(|_| "log_unavailable")?;
    println!(
        "{}",
        json!({"observation":observation,"processor_log_hex":hex(&log)})
    );
    Ok(())
}
