//! A fixed, isolated process per invocation. Device logs never become model text.
use super::*;
use clade_engine::{
    EventId,
    device::context::{MAX_PIECE, Selection},
    project::{
        candidate::File,
        processor::{Budget, Observation, ProcessorRef, Reason, Role, Suite, classify},
    },
};
use serde::Deserialize;
use std::io::Write;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    index: usize,
    offset: usize,
    limit: usize,
}
// 14s initial watchdog plus Docker's four-second launch allowance. A
// renewable lease limits pulses, not the whole signed compiler step.
fn pool_deadline(now: Instant, renewed: Instant, end: Instant) -> Instant {
    if renewed.saturating_duration_since(now) < Duration::from_secs(18) {
        renewed.min(end)
    } else {
        end
    }
}
impl Session<'_> {
    pub(super) async fn read_sources(
        &mut self,
        grant: &Value,
        parts: &mut Vec<Part>,
        reads: &mut Vec<EventId>,
    ) -> Result<()> {
        // The trusted one-shot driver asks only for explicit positions in the
        // signed selection list, never a device path, URL or search program.
        let raw = std::env::var("CLADE_SOURCE_REQUESTS").unwrap_or_else(|_| "[]".into());
        if raw.len() > 16384 {
            return Err("invalid_range");
        }
        let list: Vec<Read> = serde_json::from_str(&raw).map_err(|_| "invalid_range")?;
        if list.len() > 128 {
            return Err("invalid_range");
        }
        for r in list {
            if !(1..=MAX_PIECE).contains(&r.limit) {
                return Err("invalid_range");
            }
            let source: Selection =
                serde_json::from_value(grant["optional"][r.index]["source"].clone())
                    .map_err(|_| "source_denied")?;
            if self.until.saturating_duration_since(Instant::now()) < Duration::from_secs(12) {
                self.renew().await?;
            }
            let client = self.client.clone();
            let fence = self.fence.clone();
            let end = self.until;
            let op = Operation::Read {
                fence,
                source: source.clone(),
                offset: r.offset,
                limit: r.limit,
            };
            let (id, reply) = tokio::task::spawn_blocking(move || client.context_call(op, end))
                .await
                .map_err(|_| "client_failed")??;
            let part: Part =
                serde_json::from_value(reply["parts"][0].clone()).map_err(|_| "invalid_input")?;
            if part.reference != reply["reference"]
                || part.reference["source"] != json!(source)
                || part.reference["sha256"] != hash(part.text.as_bytes())
                || part.text.len() > r.limit
                || part.reference["byte_range"] != json!([r.offset, r.offset + part.text.len()])
            {
                return Err("invalid_input");
            }
            reads.push(id);
            parts.push(part);
        }
        Ok(())
    }
    pub(super) async fn test(
        &mut self,
        suite: &Suite,
        tree: &checkout::Snapshot,
        root: &Path,
        draft: &str,
        files: &[File],
    ) -> Result<Observation> {
        self.renew().await?;
        let reply = self
            .call(Operation::TestRequest {
                fence: self.fence.clone(),
                check_id: suite.test.id.clone(),
                draft_ref: draft.into(),
                files: files.iter().map(Upload::from).collect(),
            })
            .await?;
        let invocation = reply["invocation"]
            .as_str()
            .filter(|s| sha256(s))
            .ok_or("invalid_grant")?
            .to_owned();
        let manifest = tree.manifest()?;
        if reply["manifest"] != manifest
            || reply["draft_ref"] != draft
            || reply["check_id"] != suite.test.id.as_str()
        {
            return Err("input_mismatch");
        }
        let before_running = Instant::now();
        let running = self
            .call(Operation::TestRunning {
                fence: self.fence.clone(),
                invocation: invocation.clone(),
            })
            .await?;
        let started = running["started"].as_u64().ok_or("invalid_grant")?;
        // The pool has a separate signed step deadline. A 14s watchdog
        // requires a fresh lease before each pulse, even during a long build.
        let until = if suite.test.recipe.pooled() {
            let left = running["expires"]
                .as_u64()
                .ok_or("invalid_grant")?
                .saturating_sub(started);
            let end = before_running + Duration::from_millis(left.min(u64::from(suite.test_ms())));
            // A short final lease is still valid. Bound even the initial
            // watchdog by it and report a timeout if cleanup cannot fit.
            if self.until.saturating_duration_since(Instant::now()) < Duration::from_secs(18) {
                self.renew().await?;
            }
            pool_deadline(Instant::now(), self.until, end)
        } else {
            self.until
        };
        let start = Instant::now();
        let instance = self.fence.instance.clone();
        let result = execute(
            self.host,
            instance.as_str(),
            &tree.dir,
            &suite.test,
            &suite.limits,
            until,
            Some(Owner::Device(self)),
        )
        .await?;
        if tree.manifest()? != manifest {
            return Err("unexpected_changes");
        }
        let log_ref = hash(invocation.as_bytes());
        save_log(root, &log_ref, &result.log)?;
        let observation = Observation {
            schema: 2,
            invocation,
            processor: suite.test.clone(),
            draft_or_commit: draft.into(),
            input_manifest_digest: manifest,
            check_id: suite.test.id.clone(),
            attempt: self.fence.epoch,
            started,
            ended: started + start.elapsed().as_millis() as u64,
            exit: result.exit,
            signal: result.signal,
            reason: result.reason,
            log_ref,
            log_sha256: hash(&result.log),
            truncated: result.truncated,
        };
        use clade_engine::device::context::agent::{self, v2};
        let codex = std::env::var("CLADE_AGENT_ADAPTER").as_deref() == Ok(v2::PROTOCOL);
        if codex
            && self.client.experiment
            && observation.reason == Reason::Pass
            && !v2::experiment::suite_ran(&result.log, false)
        {
            return Err("protected_check_missing");
        }
        let location = if codex && observation.reason == Reason::CompileFailed {
            v2::Location::extract(&result.log, files)
        } else {
            None
        };
        let witness = if codex {
            let permit = std::env::var("CLADE_MODEL_PERMIT").map_err(|_| "invalid_grant")?;
            let key = std::env::var("CLADE_MODEL_RECEIPT_KEY").map_err(|_| "invalid_grant")?;
            Some(agent::tag(
                key.as_bytes(),
                &permit,
                &observation.invocation,
                &json!([v2::PROTOCOL, observation, location]),
                0,
            )?)
        } else {
            None
        };
        self.call(Operation::Observed {
            fence: self.fence.clone(),
            observation: Box::new(observation.clone()),
            location,
            witness,
        })
        .await?;
        Ok(observation)
    }
}
fn save_log(root: &Path, key: &str, bytes: &[u8]) -> Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
        .open(root.join(format!("test-{key}.log")))
        .and_then(|mut f| {
            f.write_all(bytes)?;
            f.sync_all()
        })
        .map_err(|_| "log_unavailable")
}

struct Outcome {
    reason: Reason,
    exit: Option<i32>,
    signal: Option<i32>,
    log: Vec<u8>,
    truncated: bool,
}
impl Outcome {
    fn interrupted(reason: Reason) -> Self {
        Self {
            reason,
            exit: None,
            signal: None,
            log: vec![],
            truncated: false,
        }
    }
}
async fn capture(
    container: &Container,
    argv: &[&str],
    max: usize,
) -> Result<(Option<i32>, Option<i32>, Vec<u8>, Vec<u8>)> {
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let exit = capture_into(container, argv, max, &mut stdout, &mut stderr).await?;
    Ok((exit, None, stdout, stderr))
}
async fn capture_into(
    container: &Container,
    argv: &[&str],
    max: usize,
    stdout: &mut Vec<u8>,
    stderr: &mut Vec<u8>,
) -> Result<Option<i32>> {
    let mut child = container.process(argv)?;
    let mut out = child.stdout.take().ok_or("stdio")?;
    let mut err = child.stderr.take().ok_or("stdio")?;
    let (mut a, mut b) = ([0u8; 4096], [0u8; 4096]);
    let (mut end_out, mut end_err) = (false, false);
    while !end_out || !end_err {
        let left = max.saturating_sub(stdout.len() + stderr.len());
        tokio::select! {
            n=out.read(&mut a),if !end_out=>{let n=n.map_err(|_|"stdio")?;end_out=n==0;stdout.extend_from_slice(&a[..n.min(left+1)]);},
            n=err.read(&mut b),if !end_err=>{let n=n.map_err(|_|"stdio")?;end_err=n==0;stderr.extend_from_slice(&b[..n.min(left+1)]);},
        }
        // Stop reading on the first extra byte. The owner closes the entire
        // instance, not just the docker client or one full pipe.
        if stdout.len() + stderr.len() > max {
            return Ok(None);
        }
    }
    let status = child.wait().await.map_err(|_| "stdio")?;
    // A signal delivered to the Docker CLI is NOT the guest's signal.
    Ok(status.code())
}
async fn disk_used(container: &Container) -> Option<u64> {
    let (df, _, out, _) = capture(
        container,
        &["/bin/df", "-B1", "--output=used", "/tmp"],
        1024,
    )
    .await
    .ok()?;
    if df != Some(0) {
        return None;
    }
    String::from_utf8_lossy(&out)
        .lines()
        .last()?
        .trim()
        .parse()
        .ok()
}
enum Owner<'a, 'b> {
    Device(&'a mut Session<'b>),
    Verifier(&'a mut dyn FnMut() -> bool),
}
async fn execute(
    host: &str,
    instance: &str,
    dir: &Path,
    processor: &ProcessorRef,
    limits: &Budget,
    until: Instant,
    owner: Option<Owner<'_, '_>>,
) -> Result<Outcome> {
    processor.check(processor.role)?;
    limits.validate()?;
    if processor.role == Role::Model {
        return Err("test_denied");
    }
    let args = processor.recipe.argv(processor.role)?;
    // Leave time before the independent PID-1 deadline for terminal cleanup.
    let remaining = until.saturating_duration_since(Instant::now());
    if remaining <= Duration::from_secs(6) {
        return Ok(Outcome::interrupted(Reason::Timeout));
    }
    let deadline = (until - Duration::from_secs(6))
        .min(Instant::now() + Duration::from_millis(processor.recipe.timeout(limits).into()));
    let container = match Container::launch_isolated(
        host,
        &processor.image_digest,
        instance,
        Some(dir),
        until,
        Some(processor.recipe),
    )
    .await
    {
        Ok(c) => c,
        Err("cleanup_failed") => return Err("cleanup_failed"),
        Err("timeout") => return Ok(Outcome::interrupted(Reason::Timeout)),
        Err(_) => return Ok(Outcome::interrupted(Reason::InfraError)),
    };
    if Instant::now() >= deadline {
        container.close().await.map_err(|_| "cleanup_failed")?;
        return Ok(Outcome::interrupted(Reason::Timeout));
    }
    // Confirm the lease after launch and before starting any guest process.
    // Subsequent renewals race the running job, never its initial authorization.
    let (ready, authorized) = tokio::sync::oneshot::channel();
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let sampled = std::cell::Cell::new(None::<u64>);
    let sampler = async {
        if !processor.recipe.pooled() {
            std::future::pending::<()>().await;
        }
        loop {
            tokio::time::sleep(Duration::from_secs(3)).await;
            if let Some(bytes) = disk_used(&container).await {
                sampled.set(sampled.get().max(Some(bytes)));
            }
        }
    };
    let task = async {
        authorized.await.map_err(|_| "lease_lost")?;
        if !processor.recipe.prepare().is_empty() {
            let (exit, _, _, _) = capture(&container, processor.recipe.prepare(), 4096).await?;
            if exit != Some(0) {
                return Err("missing_cache");
            }
        }
        let max = limits.log_bytes;
        let mut exit = capture_into(&container, args, max, &mut stdout, &mut stderr).await?;
        let signal = None;
        let entry = processor.recipe.test_entry(processor.role);
        let typecheck_exit = if entry.is_empty() { None } else { exit };
        if typecheck_exit == Some(0) && stdout.len() + stderr.len() <= max {
            exit = capture_into(&container, entry, max, &mut stdout, &mut stderr).await?;
        }
        let truncated = stdout.len() + stderr.len() > max;
        let mut reason = classify(
            processor.recipe,
            processor.role,
            exit,
            typecheck_exit,
            &stdout,
            &stderr,
        );
        let mut cpu_usec = None;
        let mut scratch_bytes = None;
        let (memory_peak, pids_peak, oom_kill) = if truncated {
            reason = Reason::ResourceExhausted;
            (None, None, None)
        } else {
            let (code, _, stats, _) = capture(
                &container,
                &[
                    "/bin/cat",
                    "/sys/fs/cgroup/memory.peak",
                    "/sys/fs/cgroup/memory.events",
                    "/sys/fs/cgroup/cpu.stat",
                    "/sys/fs/cgroup/pids.peak",
                ],
                4096,
            )
            .await?;
            let monitor = String::from_utf8_lossy(&stats);
            cpu_usec = monitor
                .lines()
                .find_map(|s| s.strip_prefix("usage_usec ")?.parse().ok());
            if processor.recipe == clade_engine::project::processor::Recipe::RustCli
                || processor.recipe.pooled()
            {
                scratch_bytes = disk_used(&container).await;
            }
            let kills = monitor
                .lines()
                .find_map(|s| s.strip_prefix("oom_kill ")?.parse::<u64>().ok());
            let mem = monitor.lines().next().and_then(|s| s.parse::<u64>().ok());
            let pids = monitor.lines().last().and_then(|s| s.parse::<u64>().ok());
            if kills.is_some_and(|v| v > 0) {
                reason = Reason::ResourceExhausted;
            } else if reason == Reason::Pass
                && (code != Some(0)
                    || kills.is_none()
                    || mem.is_none()
                    || pids.is_none()
                    || processor.recipe.pooled() && (scratch_bytes.is_none() || cpu_usec.is_none()))
            {
                reason = Reason::InfraError;
            }
            (mem, pids, kills)
        };
        stdout.truncate(max);
        stderr.truncate(max - stdout.len());
        let header = clade_engine::project::processor::LogHeader {
            schema: 2,
            instance: instance.into(),
            container: container.identity().into(),
            processor: processor.clone(),
            reason,
            exit,
            typecheck_exit,
            signal,
            truncated,
            memory_peak,
            pids_peak,
            cpu_usec,
            scratch_bytes,
            scratch_sampled_max_bytes: sampled.get().max(scratch_bytes),
            oom_kill,
            stdout_bytes: stdout.len(),
            stderr_bytes: stderr.len(),
        };
        let mut log = serde_json::to_vec(&header).map_err(|_| "invalid_provenance")?;
        log.push(b'\n');
        log.extend_from_slice(&stdout);
        log.extend_from_slice(&stderr);
        Ok::<_, &'static str>(Outcome {
            exit,
            signal,
            log,
            truncated,
            reason,
        })
    };
    let heartbeat = async {
        let mut owner = owner;
        let mut ready = Some(ready);
        loop {
            let mut lease = until;
            match owner.as_mut() {
                Some(Owner::Device(s)) => {
                    s.renew().await?;
                    lease = lease.min(s.until);
                }
                Some(Owner::Verifier(check)) => {
                    if !check() {
                        return Err("stale_verification");
                    }
                }
                None => {}
            }
            container.pulse(lease).await?;
            if let Some(tx) = ready.take() {
                tx.send(()).map_err(|_| "lease_lost")?;
            }
            tokio::time::sleep(Duration::from_secs(6)).await;
        }
    };
    let mut result = tokio::select! {
        biased;
        _=tokio::signal::ctrl_c()=>Ok(Outcome::interrupted(Reason::Cancelled)),
        _=tokio::time::sleep_until(deadline.into())=>Ok(Outcome::interrupted(Reason::Timeout)),
        failure=heartbeat=>failure,
        out=task=>Ok(out.unwrap_or_else(|_|Outcome::interrupted(Reason::InfraError))),
        _=sampler=>unreachable!(),
    };
    container.close().await.map_err(|_| "cleanup_failed")?;
    if let Ok(o) = &mut result
        && o.log.is_empty()
    {
        // The pipes can contain useful diagnostics even when there is no
        // observed process exit. Never expose these bytes through the wire.
        stdout.truncate(limits.log_bytes);
        stderr.truncate(limits.log_bytes - stdout.len());
        o.truncated = true;
        let header = clade_engine::project::processor::LogHeader {
            schema: 2,
            instance: instance.into(),
            container: container.identity().into(),
            processor: processor.clone(),
            reason: o.reason,
            exit: None,
            signal: None,
            typecheck_exit: None,
            truncated: true,
            memory_peak: None,
            pids_peak: None,
            cpu_usec: None,
            scratch_bytes: None,
            scratch_sampled_max_bytes: sampled.get(),
            oom_kill: None,
            stdout_bytes: stdout.len(),
            stderr_bytes: stderr.len(),
        };
        o.log = serde_json::to_vec(&header).map_err(|_| "invalid_provenance")?;
        o.log.push(b'\n');
        o.log.extend(stdout);
        o.log.extend(stderr);
    }
    result
}

/// Trusted verifier-side job, not a device command or a signing API. All
/// references come from the frozen grant and the independently recovered H.
pub struct VerifierLedger {
    root: std::path::PathBuf,
}
impl VerifierLedger {
    /// This path is fixed by the verifier service for all workers. It must be
    /// outside per-job scratch, backed up and reconciled with dispatch intents.
    pub fn open(root: &Path) -> Result<Self> {
        let root = root.canonicalize().map_err(|_| "invalid_ledger")?;
        if !root.is_dir() {
            return Err("invalid_ledger");
        }
        Ok(Self { root })
    }
    fn claim(&self, invocation: &str, grant: &str) -> Result<()> {
        if !sha256(invocation) || !sha256(grant) {
            return Err("invalid_grant");
        }
        let mut marker = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(self.root.join(format!("claim-{invocation}")))
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    "already_reserved"
                } else {
                    "log_unavailable"
                }
            })?;
        marker
            .write_all(grant.as_bytes())
            .and_then(|_| marker.sync_all())
            .map_err(|_| "log_unavailable")
    }
}
pub struct IndependentCheck<'a> {
    pub ledger: &'a VerifierLedger,
    pub registry: &'a clade_engine::project::Record<clade_engine::project::Registry>,
    pub profile: &'a clade_engine::project::Record<clade_engine::project::ProjectProfile>,
    pub acceptance: &'a clade_engine::project::Record<clade_engine::project::AcceptanceSpec>,
    pub plan: &'a EditPlan,
    pub head: &'a clade_engine::project::GitOid,
    pub tree: &'a clade_engine::project::GitOid,
    pub commit_sha256: &'a str,
    pub manifest: &'a str,
    pub invocation: &'a str,
    pub principal: &'a EventId,
    pub authorization: &'a clade_engine::project::processor::CheckGrant,
    pub mac: &'a [u8],
}
impl IndependentCheck<'_> {
    pub async fn verify(
        &self,
        repo: &Path,
        root: &Path,
        host: &str,
        service_key: &[u8],
        authorized: impl FnMut() -> bool,
    ) -> Result<Observation> {
        self.verify_with_suite(repo, root, host, service_key, None, authorized)
            .await
    }
    pub async fn verify_with_suite(
        &self,
        repo: &Path,
        root: &Path,
        host: &str,
        service_key: &[u8],
        external: Option<&str>,
        mut authorized: impl FnMut() -> bool,
    ) -> Result<Observation> {
        if external.map(|text| hash(text.as_bytes())) != self.authorization.black_box {
            return Err("invalid_suite");
        }
        let clock = || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .map_err(|_| "invalid_time")
        };
        let grant = self.authorization;
        let anchor = Instant::now();
        let ts = clock()?;
        grant.authenticate(service_key, self.mac, ts)?;
        if !authorized()
            || grant.invocation != self.invocation
            || grant.principal != *self.principal
            || grant.profile != self.profile.reference()?
            || grant.acceptance != self.acceptance.reference()?
            || grant.head != *self.head
            || grant.tree != *self.tree
            || grant.commit_sha256 != self.commit_sha256
            || grant.manifest != self.manifest
            || grant.plan_digest
                != clade_engine::project::digest_version("check_plan", self.plan, 2)?
        {
            return Err("invalid_grant");
        }
        let until = anchor + Duration::from_millis((grant.deadline_ms - ts).min(90_000));
        self.acceptance.validate_spec(self.profile, self.registry)?;
        let cap = &self.profile.body.selected;
        let suite = cap
            .toolchain
            .processors
            .as_ref()
            .ok_or("unsupported_handler")?;
        let snapshot = self.plan.snapshot.as_ref().ok_or("baseline_required")?;
        if self.principal != &self.registry.body.issuer
            || self.registry.body.verifier_digest != suite.verify.implementation_sha256
            || !sha256(self.invocation)
            || snapshot.workspace != self.registry.workspace
            || snapshot.repo_id != self.registry.repo_id
            || self.plan.toolchain != cap.toolchain
            || self.plan.writes != cap.write_rules
            || self.plan.allowed_reads != cap.read_rules
        {
            return Err("invalid_grant");
        }
        if grant.deadline_ms - grant.issued_ms > u64::from(suite.test_ms()) {
            return Err("invalid_grant");
        }
        Container::require_pool(suite.verify.recipe, &suite.verify.image_digest)?;
        let instance = uuid::Uuid::new_v4().to_string();
        let mut tree = step(
            until,
            checkout::Snapshot::export(repo, root, &instance, self.plan, &[], Some(grant)),
        )
        .await?;
        if tree.manifest()? != self.manifest {
            return Err("input_mismatch");
        }
        if let Some(source) = external {
            if suite.verify.recipe != clade_engine::project::processor::Recipe::RustWorkspace {
                return Err("invalid_suite");
            }
            tree.add_black_box(source)?;
        }
        let verification_manifest = tree.manifest()?;
        // Durable, private verifier spool. A lost acknowledgement is never a second launch.
        if !authorized() || clock()? >= grant.deadline_ms {
            return Err("stale_verification");
        }
        let log_ref = hash(self.invocation.as_bytes());
        let scratch = root.canonicalize().map_err(|_| "invalid_root")?;
        if scratch.starts_with(&self.ledger.root) || self.ledger.root.starts_with(&scratch) {
            return Err("invalid_ledger");
        }
        self.ledger.claim(self.invocation, &grant.grant)?;
        if !authorized() || Instant::now() >= until || clock()? >= grant.deadline_ms {
            return Err("stale_verification");
        }
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| "invalid_time")?
            .as_millis() as u64;
        let now = Instant::now();
        let output = execute(
            host,
            &instance,
            &tree.dir,
            &suite.verify,
            &suite.limits,
            until,
            Some(Owner::Verifier(&mut authorized)),
        )
        .await?;
        if !authorized()
            || tree.manifest()? != verification_manifest
            || Instant::now() >= until
            || clock()? >= grant.deadline_ms
        {
            return Err("stale_verification");
        }
        save_log(&self.ledger.root, &log_ref, &output.log)?;
        if external.is_some()
            && !clade_engine::device::context::agent::v2::experiment::suite_ran(&output.log, true)
        {
            return Err("black_box_missing");
        }
        if clock()? >= grant.deadline_ms || Instant::now() >= until {
            return Err("stale_verification");
        }
        Ok(Observation {
            schema: 2,
            invocation: self.invocation.into(),
            processor: suite.verify.clone(),
            draft_or_commit: clade_engine::project::digest_version(
                "checked_commit",
                &(self.head, self.tree, self.commit_sha256),
                2,
            )?,
            input_manifest_digest: self.manifest.into(),
            check_id: suite.test.id.clone(),
            attempt: 1,
            started,
            ended: started + now.elapsed().as_millis() as u64,
            exit: output.exit,
            signal: output.signal,
            reason: output.reason,
            log_ref,
            log_sha256: hash(&output.log),
            truncated: output.truncated,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clade_engine::project::processor::Recipe;
    #[test]
    fn verifier_claim_is_shared_across_different_job_directories() {
        let spool = tempfile::tempdir().unwrap();
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let start = std::sync::Barrier::new(2);
        let check = |scratch: &Path| {
            let ledger = VerifierLedger::open(spool.path()).unwrap();
            assert!(!scratch.starts_with(&ledger.root));
            start.wait();
            ledger.claim(&hash(b"one invocation"), &hash(b"grant"))
        };
        let jobs = std::thread::scope(|scope| {
            let left = scope.spawn(|| check(a.path()));
            let right = scope.spawn(|| check(b.path()));
            [left.join().unwrap(), right.join().unwrap()]
        });
        assert_eq!(jobs.iter().filter(|v| v.is_ok()).count(), 1);
        assert!(jobs.contains(&Err("already_reserved")));
    }
    fn limits() -> Budget {
        Budget {
            window: 32768,
            output: 16384,
            total_output: 65536,
            actions: 32,
            tests: 2,
            fee_micros: 0,
            step_ms: 18500,
            log_bytes: 65536,
        }
    }
    #[cfg(feature = "processor-lab")]
    async fn isolated(dir: &Path, p: &ProcessorRef, b: &Budget) -> Outcome {
        let host = std::env::var("CLADE_DOCKER_ENDPOINT").unwrap();
        let instance = uuid::Uuid::new_v4().to_string();
        let started = Instant::now();
        let o = execute(
            &host,
            &instance,
            dir,
            p,
            b,
            Instant::now() + Duration::from_secs(if p.recipe.pooled() { 90 } else { 30 }),
            None,
        )
        .await
        .unwrap();
        if let Ok(header) =
            serde_json::from_slice::<Value>(o.log.split(|&b| b == 10).next().unwrap())
        {
            println!(
                "elapsed_ms={} cpu_usec={} scratch_bytes={} pids_peak={} enospc={}",
                started.elapsed().as_millis(),
                header["cpu_usec"],
                header["scratch_bytes"],
                header["pids_peak"],
                String::from_utf8_lossy(&o.log)
                    .to_ascii_lowercase()
                    .contains("no space left")
            );
        }
        println!(
            "{:?} {:?}: {:?} exit={:?}, retained={}, peak={}",
            p.recipe,
            p.role,
            o.reason,
            o.exit,
            o.log.len(),
            o.log
                .split(|b| *b == 10)
                .next()
                .and_then(|v| serde_json::from_slice::<Value>(v).ok())
                .and_then(|v| v["memory_peak"].as_u64())
                .unwrap_or(0)
        );
        o
    }
    #[test]
    fn renewed_pool_lease_preserves_the_signed_step_deadline() {
        let now = Instant::now();
        let at = |s| now + Duration::from_secs(s);
        assert_eq!(pool_deadline(now, at(30), at(90)), at(90));
        assert_eq!(pool_deadline(now, at(18), at(90)), at(90));
        assert_eq!(pool_deadline(now, at(15), at(90)), at(15));
        assert_eq!(pool_deadline(now, at(30), at(7)), at(7));
    }
    #[test]
    fn diagnostics_are_not_boolean_or_raw_output() {
        assert_eq!(
            classify(
                Recipe::Go,
                Role::Verify,
                Some(0),
                None,
                br#"{"Action":"pass","Test":"TestX","Output":"out of memory"}"#,
                b""
            ),
            Reason::Pass
        );
        assert_eq!(classify(Recipe::RustWorkspace,Role::SelfTest,Some(101),None,
            br#"{"reason":"compiler-message","message":{"level":"error","rendered":"permission denied"}}"#,b""),Reason::CompileFailed);
        for (code, text, reason) in [
            (
                101,
                "{\"reason\":\"compiler-message\",\"message\":{\"level\":\"error\"}}",
                Reason::CompileFailed,
            ),
            (
                101,
                "{\"reason\":\"build-finished\",\"success\":true}\ntest result: FAILED. private",
                Reason::TestFailed,
            ),
            (101, "missing offline mode", Reason::InfraError),
            (
                101,
                "{\"reason\":\"compiler-message\",\"message\":{\"level\":\"warning\",\"rendered\":\"test result: FAILED.\"}}\n{\"reason\":\"build-finished\",\"success\":true}\npermission denied",
                Reason::InfraError,
            ),
            (
                0,
                "{\"reason\":\"compiler-message\",\"message\":{\"level\":\"warning\",\"rendered\":\"test result: ok.\"}}\n{\"reason\":\"build-finished\",\"success\":true}",
                Reason::Unknown,
            ),
            (101, "", Reason::Unknown),
            (0, "fake pass", Reason::Unknown),
            (137, "", Reason::Unknown),
            (127, "", Reason::InfraError),
        ] {
            assert_eq!(
                classify(
                    Recipe::RustWorkspace,
                    Role::SelfTest,
                    Some(code),
                    None,
                    text.as_bytes(),
                    b""
                ),
                reason
            );
        }
    }
    #[test]
    #[cfg(feature = "processor-lab")]
    #[ignore = "trusted synthetic Cargo exit-code probes, not the device sandbox"]
    fn cargo_exit_101_from_two_real_processes() {
        // Test harness only. No checked-out or user-supplied code is executed here.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Cargo.toml"),"[package]\nname='synthetic'\nversion='0.1.0'\nedition='2024'\n[lib]\npath='probe.rs'\n").unwrap();
        for (src, expected) in [
            ("fn invalid(){let _:i32=false;}", Reason::CompileFailed),
            (
                "#[test] fn test_failure(){assert_eq!(1,2,\"permission denied\");}",
                Reason::TestFailed,
            ),
        ] {
            std::fs::write(dir.path().join("probe.rs"), src).unwrap();
            let cargo = || {
                let mut cmd = std::process::Command::new("cargo");
                cmd.current_dir(dir.path())
                    .env("CARGO_NET_OFFLINE", "true")
                    .env("CARGO_TARGET_DIR", dir.path().join("out"));
                cmd
            };
            assert!(
                cargo()
                    .args(["generate-lockfile", "--offline"])
                    .output()
                    .unwrap()
                    .status
                    .success()
            );
            let args = Recipe::RustWorkspace.argv(Role::SelfTest).unwrap();
            let output = cargo().args(&args[1..]).output().unwrap();
            assert_eq!(output.status.code(), Some(101));
            assert_eq!(
                classify(
                    Recipe::RustWorkspace,
                    Role::SelfTest,
                    output.status.code(),
                    None,
                    &output.stdout,
                    &output.stderr
                ),
                expected
            );
        }
    }
    #[tokio::test]
    async fn bad_recipe_rejected_before_docker() {
        let mut p = ProcessorRef::bind(Role::SelfTest, Recipe::Go, hash(b"image")).unwrap();
        p.version += 1;
        assert!(matches!(
            execute(
                "not-a-socket",
                "bad",
                Path::new("."),
                &p,
                &limits(),
                Instant::now(),
                None
            )
            .await,
            Err("unsupported_handler")
        ));
        let mut wrong = hash(b"unregistered");
        if std::env::var("CLADE_RUST_POOL_IMAGE").as_deref() == Ok(&wrong) {
            wrong = hash(b"another");
        }
        assert!(matches!(
            Container::launch_isolated(
                "unix:///missing",
                &wrong,
                "bad",
                None,
                Instant::now() + Duration::from_secs(60),
                Some(Recipe::RustCliPool)
            )
            .await,
            Err("pool_not_registered")
        ));
    }
    #[tokio::test]
    #[cfg(feature = "processor-lab")]
    #[ignore = "dedicated offline Linux Go and TypeScript images; no privileged services"]
    async fn isolated_compiler_matrix() {
        let go = std::env::var("CLADE_GO_IMAGE").unwrap();
        let ts = std::env::var("CLADE_TS_IMAGE").unwrap();
        let base = tempfile::tempdir().unwrap();
        let dir = base.path();
        std::fs::write(
            dir.join("go.mod"),
            "module example.invalid/app\n\ngo 1.23\n",
        )
        .unwrap();
        std::fs::write(dir.join("go.sum"), "").unwrap();
        std::fs::write(dir.join("main.go"), "package main\nfunc main(){}\n").unwrap();
        let test = ProcessorRef::bind(Role::SelfTest, Recipe::Go, go.clone()).unwrap();
        for (src, expected) in [
            ("var invalid int = false", Reason::CompileFailed),
            (
                "import \"testing\";func TestValue(t *testing.T){t.Fatal(\"private sentinel: out of memory\")}",
                Reason::TestFailed,
            ),
            (
                "import \"testing\";func TestValue(t *testing.T){}",
                Reason::Pass,
            ),
        ] {
            std::fs::write(dir.join("main_test.go"), format!("package main\n{src}\n")).unwrap();
            let o = isolated(dir, &test, &limits()).await;
            assert_eq!(o.reason, expected);
            assert_eq!(o.exit == Some(0), expected == Reason::Pass);
        }
        let build = ProcessorRef::bind(Role::Build, Recipe::Go, go).unwrap();
        assert_eq!(isolated(dir, &build, &limits()).await.reason, Reason::Pass);
        let mut cap = limits();
        cap.log_bytes = 1;
        assert_eq!(
            isolated(dir, &test, &cap).await.reason,
            Reason::ResourceExhausted
        );
        cap = limits();
        cap.step_ms = 4000;
        assert_eq!(cap.validate(), Err("invalid_budget"));
        std::fs::write(dir.join("main_test.go"),"package main\nimport (\"testing\";\"time\");func TestValue(t *testing.T){time.Sleep(30*time.Second)}").unwrap();
        cap.step_ms = 7000;
        assert_eq!(isolated(dir, &test, &cap).await.reason, Reason::Timeout);
        let missing = ProcessorRef::bind(Role::SelfTest, Recipe::Go, ts.clone()).unwrap();
        assert_eq!(
            isolated(dir, &missing, &limits()).await.reason,
            Reason::InfraError
        );
        let site = tempfile::tempdir().unwrap();
        let dir = site.path();
        for name in ["tsconfig.json", "package-lock.json", "package.json"] {
            std::fs::write(dir.join(name), "{}").unwrap();
        }
        let checker = ProcessorRef::bind(Role::Verify, Recipe::TypeScript, ts.clone()).unwrap();
        std::fs::write(
            dir.join("test.cjs"),
            "if(process.getuid()===0)process.exit(1)",
        )
        .unwrap();
        std::fs::write(
            dir.join("main.ts"),
            "let x:'out of memory'='permission denied';",
        )
        .unwrap();
        assert_eq!(
            isolated(dir, &checker, &limits()).await.reason,
            Reason::CompileFailed
        );
        std::fs::write(dir.join("main.ts"), "let x:number=42;").unwrap();
        assert_eq!(
            isolated(dir, &checker, &limits()).await.reason,
            Reason::Pass
        );
        std::fs::write(
            dir.join("test.cjs"),
            "console.error('error TS2322: permission denied');process.exit(3)",
        )
        .unwrap();
        let failed = isolated(dir, &checker, &limits()).await;
        assert_eq!(failed.reason, Reason::TestFailed);
        assert_eq!(failed.exit, Some(3));
        let header: Value =
            serde_json::from_slice(failed.log.split(|&b| b == b'\n').next().unwrap()).unwrap();
        assert_eq!(header["typecheck_exit"], 0);
        std::fs::write(dir.join("test.cjs"), "process.exit(127)").unwrap();
        let ambiguous = isolated(dir, &checker, &limits()).await;
        assert_eq!(ambiguous.exit, Some(127));
        assert_eq!(ambiguous.reason, Reason::Unknown);
        std::fs::write(
            dir.join("test.cjs"),
            "process.stdout.write('z'.repeat(4096));setTimeout(()=>{},30000)",
        )
        .unwrap();
        let mut quota = limits();
        quota.log_bytes = 64;
        let limited = isolated(dir, &checker, &quota).await;
        assert_eq!(limited.reason, Reason::ResourceExhausted);
        assert!(limited.truncated);
        std::fs::write(
            dir.join("test.cjs"),
            "const b=Buffer.alloc(820*1024*1024,1);process.exit(b.length>0?0:2)",
        )
        .unwrap();
        assert_eq!(
            isolated(dir, &checker, &limits()).await.reason,
            Reason::ResourceExhausted
        );
        let build = ProcessorRef::bind(Role::Build, Recipe::TypeScript, ts).unwrap();
        assert_eq!(isolated(dir, &build, &limits()).await.reason, Reason::Pass);
        assert!(!dir.join("main.js").exists());
    }
    // Provision a digest-pinned Linux Rust image separately. Never fall back
    // to the host toolchain, infer success from a skipped run, or fetch crates.
    #[cfg(feature = "processor-lab")]
    #[tokio::test]
    #[ignore = "offline Linux Rust toolchain and complete locked Clade cache"]
    async fn isolated_rust_checkout() {
        use crate::worktree::git;
        const BASE: &str = "cc824f5ea5e5ce45c6f0eb452f2e2fae09114da0";
        let image = std::env::var("CLADE_RUST_IMAGE").expect("provision offline image first");
        let test =
            ProcessorRef::bind(Role::SelfTest, Recipe::RustWorkspace, image.clone()).unwrap();
        let small = tempfile::tempdir().unwrap();
        let dir = small.path();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname='sample'\nversion='0.1.0'\nedition='2024'\n[lib]\npath='lib.rs'\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("Cargo.lock"),
            "version = 4\n[[package]]\nname = \"sample\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        for (code, reason) in [
            ("fn x(){let _:i32=false;}", Reason::CompileFailed),
            ("#[test] fn probe(){assert_eq!(0,1);}", Reason::TestFailed),
            ("#[test] fn probe(){assert_eq!(1,1);}", Reason::Pass),
        ] {
            std::fs::write(dir.join("lib.rs"), code).unwrap();
            let result = isolated(dir, &test, &limits()).await;
            assert_eq!(result.reason, reason);
            assert_eq!(
                result.exit,
                Some(if reason == Reason::Pass { 0 } else { 101 })
            );
        }
        let checkout = tempfile::tempdir().unwrap();
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let files = git(&source, &["ls-tree", "-rz", "--name-only", BASE])
            .await
            .unwrap();
        for name in files.split(|b| *b == 0).filter(|n| !n.is_empty()) {
            let name = std::str::from_utf8(name).unwrap();
            if name.starts_with('.') {
                continue;
            }
            assert!(clade_engine::project::candidate::portable(name));
            let target = checkout.path().join(name);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(
                target,
                git(&source, &["cat-file", "blob", &format!("{BASE}:{name}")])
                    .await
                    .unwrap(),
            )
            .unwrap();
        }
        let cli = ProcessorRef::bind(Role::Verify, Recipe::RustCliPool, image).unwrap();
        let mut budget = limits();
        budget.log_bytes = 524288;
        let result = isolated(checkout.path(), &cli, &budget).await;
        if result.reason != Reason::Pass {
            let text = String::from_utf8_lossy(&result.log).to_ascii_lowercase();
            for hint in [
                "linking with",
                "bus error",
                "signal 7",
                "undefined reference",
                "too many",
                "permission denied",
                "disk quota",
                "write failure",
                "out of space",
                "failed to write",
                "cannot find",
                "error code",
                "os error 28",
                "killed",
                "signal 9",
            ] {
                if text.contains(hint) {
                    println!("trusted fixture diagnostic category: {hint}");
                }
            }
        }
        assert_eq!(result.reason, Reason::Pass);
        assert_eq!(result.exit, Some(0));
        assert!(String::from_utf8_lossy(&result.log).contains("10 passed; 0 failed"));
        // Mutate only the disposable Git export. Every launch has a cold
        // target and a separate scratch; no failing export can be sealed.
        let root = checkout.path();
        for (path, extra, expected) in [
            (
                "Cargo.toml",
                "\n[dependencies.clade-missing-offline-probe]\nversion='=0.0.1'\n",
                Reason::InfraError,
            ),
            (
                "src/main.rs",
                "\nconst PRIVATE_COMPILER_SENTINEL: i32 = false;\n",
                Reason::CompileFailed,
            ),
            (
                "tests/cli.rs",
                "\n#[test] fn failure_probe(){panic!(\"PRIVATE-FAILURE\");}\n",
                Reason::TestFailed,
            ),
        ] {
            let path = root.join(path);
            let original = std::fs::read_to_string(&path).unwrap();
            std::fs::write(&path, format!("{original}{extra}")).unwrap();
            let o = isolated(root, &cli, &budget).await;
            std::fs::write(&path, original).unwrap();
            assert_eq!((o.reason, o.exit), (expected, Some(101)));
            let raw = String::from_utf8_lossy(&o.log);
            assert!(raw.contains(match expected {
                Reason::InfraError => "clade-missing-offline-probe",
                Reason::CompileFailed => "PRIVATE_COMPILER_SENTINEL",
                _ => "PRIVATE-FAILURE",
            }));
        }
        let host = std::env::var("CLADE_DOCKER_ENDPOINT").unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let timed = execute(
            &host,
            &id,
            root,
            &cli,
            &budget,
            Instant::now() + Duration::from_secs(15),
            None,
        )
        .await
        .unwrap();
        assert_eq!((timed.reason, timed.exit), (Reason::Timeout, None));
        assert!(timed.truncated && timed.log.len() > 1024);
        println!("PASS Clade short deadline: timeout without a fabricated exit");
    }
}
