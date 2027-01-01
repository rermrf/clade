//! Advisory tests have a separate journal, never a trusted verification receipt.
use super::*;
use clade_engine::project::{
    candidate::Execution,
    processor::{Reason, projected},
};
impl Context<'_, '_> {
    // Under the workspace lock. A withdrawn or expired final attempt may
    // never have a successor; settle it even when no new lease can be issued.
    pub(crate) fn settle_tests(&mut self) -> Result<()> {
        let now = sql_number(self.now()?)?;
        let rows=self.tx.query("SELECT a.digest,a.epoch,
            CASE WHEN a.status='withdrawn' THEN 'withdrawn' WHEN d.revoked THEN 'revoked' ELSE 'expired' END
            FROM clade.work_attempts a JOIN clade.devices d USING(workspace,device)
            JOIN clade.context_requests r USING(workspace,digest,epoch,device)
            WHERE a.workspace=$1 AND r.result->>'kind'='test_reserved'
              AND (a.status='withdrawn' OR d.revoked OR a.deadline<=$2 OR a.expires<=$2 OR a.progress<=$3)
              AND NOT EXISTS (SELECT FROM clade.context_requests c WHERE
                  (c.workspace,c.digest,c.epoch)=(a.workspace,a.digest,a.epoch)
                  AND (c.result->>'invocation'=r.result->>'invocation' OR c.result#>>'{observation,invocation}'=r.result->>'invocation') AND c.result->>'kind' IN ('test_interrupted','test_observed'))",
            &[&self.workspace.as_str(),&now,&(now-crate::devices::STALL)])?;
        for row in rows {
            self.interrupt_test(row.get(0), row.get(1), row.get(2))?;
        }
        Ok(())
    }
    pub(super) fn verify_test_history(
        &mut self,
        grant: &str,
        fence: &Fence,
        suite: &clade_engine::project::processor::Suite,
        base: &clade_engine::project::candidate::Baseline,
        exec: &Execution,
    ) -> Result<()> {
        let rows=self.tx.query("SELECT result FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND result->>'kind' IN ('edited','test_reserved','test_running','test_observed','collecting') ORDER BY seq",&[&self.workspace.as_str(),&grant,&fence.epoch])?;
        let events: Vec<Value> = rows.iter().map(|r| r.get(0)).collect();
        let [edited, reserved, running, result, collecting] = events.as_slice() else {
            return refuse("material_unavailable");
        };
        let o = exec
            .observation
            .as_ref()
            .ok_or_else(|| invalid("invalid_observation"))?;
        let manifest = projected(suite, base, &exec.files).map_err(invalid)?;
        let invocation = digest_version("test", &(grant, fence, edited, &suite.test, &manifest), 2)
            .map_err(invalid)?;
        let observed_ms = decode::<u64>(result["observed_ms"].clone())?;
        let previous: Usage = decode(edited["usage"].clone())?;
        let current: Usage = decode(reserved["usage"].clone())?;
        if current.tests != previous.tests + 1
            || current.actions != previous.actions + 1
            || current.output_reserved != previous.output_reserved
            || current.actions + current.searches > suite.limits.actions
            || [running, result, collecting]
                .iter()
                .any(|row| row["usage"] != reserved["usage"])
            || observed_ms < o.started
            || observed_ms - o.started > u64::from(suite.test_ms())
            || events
                .iter()
                .zip([
                    "edited",
                    "test_reserved",
                    "test_running",
                    "test_observed",
                    "collecting",
                ])
                .any(|(v, k)| {
                    v["kind"] != k || v["development"] != grant || v["fence"] != json!(fence)
                })
            || edited["consumed"] != exec.consumed
            || edited["response_sha256"] != exec.response_sha256
            || reserved["manifest"] != manifest
            || reserved["invocation"] != invocation
            || reserved["files"] != json!(exec.files)
            || reserved["check_id"] != suite.test.id.as_str()
            || reserved["draft_ref"] != exec.response_sha256
            || running["invocation"] != invocation
            || running["started"] != o.started
            || result["observation"] != json!(o)
            || o.invocation != invocation
            || o.ended > decode::<u64>(result["observed_ms"].clone())?
            || o.ended < o.started
            || o.ended - o.started > u64::from(suite.test_ms())
            || collecting["execution"] != json!(exec)
            || reserved["usage"]["tests"]
                .as_u64()
                .is_none_or(|v| v == 0 || v > suite.limits.tests as u64)
        {
            return refuse("material_unavailable");
        }
        Ok(())
    }
    // Called in the same authority transaction as a pause, cancellation or
    // replacement. No acknowledgement from the previous holder is required.
    pub(super) fn interrupt_test(&mut self, grant: &str, epoch: i64, reason: &str) -> Result<()> {
        let ws = self.workspace.as_str();
        let reserved=self.tx.query_opt("SELECT device,result FROM clade.context_requests r WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND result->>'kind'='test_reserved' AND NOT EXISTS (SELECT FROM clade.context_requests c WHERE (c.workspace,c.digest,c.epoch)=(r.workspace,r.digest,r.epoch) AND (c.result->>'invocation'=r.result->>'invocation' OR c.result#>>'{observation,invocation}'=r.result->>'invocation') AND c.result->>'kind' IN ('test_interrupted','test_observed'))",&[&ws,&grant,&epoch])?;
        if let Some(row) = reserved {
            let reservation: Value = row.get(1);
            let id = format!(
                "interrupt:{}",
                reservation["invocation"]
                    .as_str()
                    .ok_or(Error::CorruptData)?
            );
            let event = json!({"kind":"test_interrupted","invocation":reservation["invocation"],"fence":reservation["fence"],"schema":"clade.device.v3","development":grant,"usage":self.reader_usage(grant)?,"reason":reason,"advisory":true});
            self.tx.execute("INSERT INTO clade.context_requests(workspace,device,request,fingerprint,digest,epoch,result) VALUES($1,$2,$3,$4,$5,$6,$7)",&[&ws,&row.get::<_,&str>(0),&id,&hash(id.as_bytes()),&grant,&epoch,&event])?;
        }
        Ok(())
    }
    fn test_event(&mut self, l: &Lease, kind: &str) -> Result<Option<Value>> {
        Ok(self.tx.query_opt("SELECT result FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND result->>'kind'=$4 ORDER BY seq DESC LIMIT 1",&[&self.workspace.as_str(),&l.hash,&l.fence.epoch,&kind])?.map(|r|r.get(0)))
    }
    pub(super) fn test_transition(&mut self, l: &Lease, op: &Operation) -> Result<Value> {
        let plan = l.editor()?;
        let suite = plan
            .toolchain
            .processors
            .as_ref()
            .ok_or_else(|| invalid("test_denied"))?;
        let reserved = self.test_event(l, "test_reserved")?;
        let running = self.test_event(l, "test_running")?;
        match op {
            Operation::TestRequest {
                check_id,
                draft_ref,
                files,
                ..
            } => {
                let edited = if l.agent() {
                    let state = self.agent_state(l)?;
                    if state["phase"] != "test"
                        || state["files"] != json!(files)
                        || state["draft"] != *draft_ref
                    {
                        return refuse("test_denied");
                    }
                    json!({"response_sha256":draft_ref,"consumed":self.latest_turn(l)?.0})
                } else {
                    self.edit_record(l)?
                        .ok_or_else(|| invalid("edits_required"))?
                };
                if reserved
                    .as_ref()
                    .is_some_and(|v| !l.agent() || v["draft_ref"] == *draft_ref)
                    || *check_id != suite.test.id
                    || edited["response_sha256"] != *draft_ref
                {
                    return refuse("test_denied");
                }
                plan.validate(files).map_err(invalid)?;
                if l.agent() {
                    let assertions = l.scope()["local_services"]["assertions"]
                        .as_object()
                        .ok_or(Error::CorruptData)?;
                    if assertions.iter().any(|(path, expected)| {
                        !files
                            .iter()
                            .any(|f| f.path == *path && *expected == f.sha256)
                    }) {
                        return refuse("assertion_mismatch");
                    }
                }
                let raw = files.iter().map(|f| f.bytes).sum::<usize>();
                let minimal=json!({"test":check_id,"edits":files.iter().map(|f|json!({"path":f.path,"text":""})).collect::<Vec<_>>()}).to_string().len();
                if !l.agent() && raw + minimal > suite.limits.output {
                    return refuse("output_overflow");
                }
                let b = &l.bundle;
                let data = self
                    .work_authority(
                        &decode(b["repo_id"].clone())?,
                        Some(decode(b["authority_rev"].clone())?),
                    )?
                    .2
                    .into_snapshot()
                    .ok_or(Error::CorruptData)?;
                let manifest = projected(suite, &data, files).map_err(invalid)?;
                let invocation = digest_version(
                    "test",
                    &(&l.hash, &l.fence, &edited, &suite.test, &manifest),
                    2,
                )
                .map_err(invalid)?;
                Ok(
                    json!({"kind":"test_reserved","invocation":invocation,"draft_ref":draft_ref,"manifest":manifest,"files":files,"check_id":check_id}),
                )
            }
            Operation::TestRunning { invocation, .. } => {
                let reserved = reserved.ok_or_else(|| invalid("test_denied"))?;
                if running.is_some_and(|v| !l.agent() || v["invocation"] == *invocation)
                    || reserved["invocation"] != *invocation
                {
                    return refuse("test_denied");
                }
                Ok(json!({"kind":"test_running","started":self.now()?,"invocation":invocation}))
            }
            Operation::Observed {
                observation: o,
                location,
                witness,
                ..
            } => {
                let reserved = reserved.ok_or_else(|| invalid("test_denied"))?;
                let running = running.ok_or_else(|| invalid("test_denied"))?;
                let end = self.now()?;
                if self
                    .test_event(l, "test_observed")?
                    .is_some_and(|v| !l.agent() || v["observation"]["invocation"] == o.invocation)
                    || reserved["invocation"] != o.invocation
                    || !o.valid(suite)
                    || reserved["manifest"] != o.input_manifest_digest
                    || reserved["draft_ref"] != o.draft_or_commit
                    || running["invocation"] != o.invocation
                    || running["started"] != o.started
                    || o.attempt != l.fence.epoch
                    || o.ended > end
                    || (end.saturating_sub(o.started) > u64::from(suite.test_ms())
                        && o.reason == Reason::Pass)
                {
                    return refuse("invalid_observation");
                }
                let mut diagnostic = json!({"reason":o.reason,"truncated":o.truncated});
                let codex = l.scope()["model_permit"]["adapter"]
                    == clade_engine::device::context::agent::v2::PROTOCOL;
                if codex {
                    use clade_engine::device::context::agent::{self, v2};
                    let secret = std::env::var("CLADE_MODEL_RECEIPT_KEY")
                        .map_err(|_| invalid("invalid_observation"))?;
                    agent::verify(
                        secret.as_bytes(),
                        l.scope()["model_policy_ref"]
                            .as_str()
                            .ok_or(Error::CorruptData)?,
                        &o.invocation,
                        &json!([v2::PROTOCOL, o, location]),
                        0,
                        witness.as_deref().unwrap_or_default(),
                    )
                    .map_err(invalid)?;
                    diagnostic["witness"] = json!(witness);
                } else if witness.is_some() {
                    return refuse("invalid_observation");
                }
                if let Some(loc) = location {
                    if !codex
                        || !loc.valid()
                        || o.reason != Reason::CompileFailed
                        || !reserved["files"]
                            .as_array()
                            .is_some_and(|v| v.iter().any(|f| f["path"] == loc.path))
                    {
                        return refuse("invalid_observation");
                    }
                    if self.agent_state(l)?["known_files"]
                        .as_array()
                        .is_some_and(|paths| paths.iter().any(|p| p == &loc.path))
                    {
                        diagnostic["location"] = json!(loc);
                    }
                }
                if codex {
                    diagnostic["untrusted"] = json!(true);
                    diagnostic["log_sha256"] = json!(o.log_sha256);
                    diagnostic["summary"] = json!(match o.reason {
                        Reason::CompileFailed if diagnostic["location"]["code"] == "E0308" =>
                            "Rust type mismatch",
                        Reason::CompileFailed => "Compilation failed",
                        Reason::TestFailed => "Protected checks failed after compilation",
                        Reason::Pass => "All checks passed",
                        _ => "Execution stopped",
                    });
                }
                Ok(
                    json!({"kind":"test_observed","observed_ms":end,"observation":o,"advisory":true,"diagnostic":diagnostic}),
                )
            }
            _ => refuse("test_denied"),
        }
    }
    pub(super) fn check_observation(&mut self, l: &Lease, exec: &Execution) -> Result<()> {
        let plan = l.editor()?;
        match (&plan.toolchain.processors, &exec.observation) {
            (None, None) => Ok(()),
            (Some(s), Some(o)) if o.valid(s) && o.reason == Reason::Pass && exec.exit == 0 => {
                let reserved = self
                    .test_event(l, "test_reserved")?
                    .ok_or_else(|| invalid("test_denied"))?;
                let result = self
                    .test_event(l, "test_observed")?
                    .ok_or_else(|| invalid("test_denied"))?;
                if reserved["files"] != json!(exec.files)
                    || result["observation"] != json!(o)
                    || (!l.agent() && exec.response_sha256 != o.draft_or_commit)
                    || (l.agent() && self.agent_state(l)?["draft"] != o.draft_or_commit)
                {
                    return refuse("invalid_observation");
                }
                Ok(())
            }
            _ => refuse("invalid_observation"),
        }
    }
}
