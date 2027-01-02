//! Work-order leases serve signed context. An explicitly bound editor may
//! also upload bytes, never an approval or an independent test verdict.
mod agent;
mod candidate;
mod lease;
mod sources;
mod tests_run;
mod turns;
use super::*;
use crate::{
    Store, audit, contains_nul, has_holds, knowledge::hash, lock_workspace, search::Nominations,
};
use clade_engine::{
    SourceId,
    device::{
        Capability, Fence,
        context::{MAX_PIECE, Operation, Part, Reader, Request, Selection, WINDOW, assemble},
    },
};
pub(in crate::project) use lease::Command;
use uuid::Uuid;

struct Lease {
    bundle: Value,
    hash: String,
    reader: Reader,
    device: SourceId,
    fence: Fence,
    progress: i64,
    deadline: i64,
    expires: i64,
}
impl Lease {
    fn scope(&self) -> &Value {
        &self.bundle["scope"]
    }
}
#[derive(Default, Serialize, Deserialize, Clone)]
struct Usage {
    #[serde(default, skip_serializing_if = "zero")]
    actions: usize,
    #[serde(default, skip_serializing_if = "zero")]
    tests: usize,
    #[serde(default, skip_serializing_if = "zero")]
    output_reserved: usize,
    bytes: usize,
    reads: usize,
    tokens: usize,
    turns: u8,
    searches: usize,
}
fn zero(n: &usize) -> bool {
    *n == 0
}
struct Limits(Usage);
impl Limits {
    fn from_scope(scope: &Value, turns: u8) -> Result<Self> {
        let b = &scope["context_budget"];
        Ok(Self(Usage {
            bytes: decode(b["bytes"].clone())?,
            reads: decode(b["reads"].clone())?,
            tokens: decode(b["tokens"].clone())?,
            turns,
            searches: 8,
            actions: b["processor"]["actions"].as_u64().unwrap_or(0) as usize,
            tests: b["processor"]["tests"].as_u64().unwrap_or(0) as usize,
            output_reserved: b["processor"]["total_output"].as_u64().unwrap_or(0) as usize,
        }))
    }
    fn check(&self, u: &Usage) -> Result<()> {
        let cap = &self.0;
        if u.bytes > cap.bytes
            || u.reads > cap.reads
            || u.tokens > cap.tokens
            || u.turns > cap.turns
            || u.searches > cap.searches
            || u.actions > cap.actions
            || u.tests > cap.tests
            || u.output_reserved > cap.output_reserved
        {
            return refuse("context_overflow");
        }
        Ok(())
    }
}

impl Store {
    pub fn context_device(&mut self, token: &str, request: Request) -> Result<Value> {
        if self.simulation || token.len() != 64 || contains_nul(&json!(request)) {
            return Err(Error::Unauthorized);
        }
        let native = matches!(request.schema, clade_engine::device::context::Schema::V3);
        if native
            && matches!(
                request.command,
                Operation::Poll { .. } | Operation::Finish { .. }
            )
        {
            return refuse("invalid_input");
        }
        let fingerprint = hash(&serde_json::to_vec(&request).map_err(|_| Error::CorruptData)?);
        let ws = self.workspace.as_str();
        let internal = Uuid::new_v4().to_string();
        let mut nominations = None;
        let mut prepared = None;
        let mut preview = None;
        // At most one bounded lookup. Re-enter through the very same auth,
        // deduplication and lease gates after releasing the lock for Lance.
        loop {
            let mut tx = Self::transaction(&mut self.client)?;
            lock_workspace(&mut tx, ws, false)?;
            if has_holds(&mut tx, ws)? {
                return Err(Error::Unauthorized);
            }
            let row=tx.query_opt("UPDATE clade.devices SET heartbeat=clock_timestamp() WHERE workspace=$1 AND fingerprint=$2 AND NOT revoked RETURNING device,capability",&[&ws,&hash(token.as_bytes())])?.ok_or(Error::Unauthorized)?;
            let device: SourceId = decode(json!(row.get::<_, &str>(0)))?;
            let cap: Capability = decode(row.get(1))?;
            let id = request.id.as_str();
            let mut ctx = Context {
                tx: &mut tx,
                workspace: &self.workspace,
                request: &internal,
            };
            // A search reservation is a separate append-only row. A concurrent
            // retry can never start a second SDK request or refresh its quota.
            let cached=ctx.tx.query_opt("SELECT fingerprint,result,reserved,recorded+interval '6 seconds'>clock_timestamp()
                FROM clade.context_requests WHERE workspace=$1 AND device=$2 AND request=$3 ORDER BY reserved LIMIT 1",
                &[&ws,&device.as_str(),&id])?;
            if let Some(row) = cached {
                if row.get::<_, &str>(0) != fingerprint {
                    return refuse("request_id_conflict");
                }
                if !row.get::<_, bool>(2) {
                    let result = ctx.disclose(&device, &cap, row.get(1))?;
                    tx.commit()?;
                    return Ok(result);
                }
                if nominations.is_none() {
                    if row.get::<_, bool>(3) {
                        return refuse("busy");
                    }
                    nominations = Some(Nominations::interrupted());
                }
            }
            if let Some(f)=request.command.fence() && let Some(r)=ctx.tx.query_opt("SELECT w.bundle->>'schema' FROM clade.work_attempts a JOIN clade.work_orders w USING(workspace,digest) WHERE workspace=$1 AND device=$2 AND instance=$3",&[&ws,&device.as_str(),&f.instance.as_str()])? && (r.get::<_,&str>(0)=="clade.work.v2")!=native {return refuse("capability_mismatch");}
            if let Operation::Search { fence } = &request.command
                && nominations.is_none()
            {
                let l = ctx.live_reader(&device, &cap, fence)?;
                if l.agent() {
                    return refuse("invalid_transition");
                }
                if ctx.edit_record(&l)?.is_some() {
                    return refuse("already_collecting");
                }
                let paths: Vec<String> = decode(l.bundle["paths"].clone())?;
                let table = ctx.section_index()?;
                let millis = l
                    .remaining(sql_number(ctx.now()?)?)?
                    .saturating_sub(500)
                    .clamp(0, 2500);
                let deadline =
                    std::time::Instant::now() + std::time::Duration::from_millis(millis as u64);
                let count:i64=ctx.tx.query_one("SELECT count(*) FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND reserved",&[&ws,&l.hash])?.get(0);
                if count >= decode::<i64>(l.scope()["context_budget"]["searches"].clone())? {
                    return refuse("context_overflow");
                }
                if let Some(max) = l.scope()["context_budget"]["processor"]["actions"].as_u64()
                    && ctx.reader_usage(&l.hash)?.actions as u64 + count as u64 + 4 > max
                {
                    return refuse("context_overflow");
                }
                ctx.tx.execute("INSERT INTO clade.context_requests(workspace,device,request,fingerprint,digest,epoch,result,reserved) VALUES($1,$2,$3,$4,$5,$6,$7,true)",
                    &[&ws,&device.as_str(),&id,&fingerprint,&l.hash,&l.fence.epoch,&json!({"kind":"reserved","fence":l.fence})])?;
                tx.commit()?;
                nominations = Some(Nominations::query(table, &paths, deadline));
                continue;
            }
            if let Operation::Agent { fence, step } = &request.command
                && let clade_engine::device::context::agent::Step::Request {
                    files, previous, ..
                } = step.as_ref()
                && preview.is_none()
                && let Ok(l) = ctx.live_reader(&device, &cap, fence)
                && l.agent()
                && let Some(material) = ctx.agent_preview(&l, files, previous)?
            {
                tx.commit()?;
                preview = Some(material.preview());
                continue;
            }
            if matches!(
                request.command,
                Operation::ProcessorPoll { .. } | Operation::AgentPoll { .. }
            ) {
                ctx.settle_tests()?;
                if let Operation::AgentPoll { permit, .. } = &request.command {
                    ctx.reconcile_agent(permit)?;
                }
            }
            ctx.tx.batch_execute("SAVEPOINT reading")?;
            let outcome = if let Operation::Seal { fence, consumed } = &request.command
                && prepared.is_none()
            {
                match ctx
                    .live_reader(&device, &cap, fence)
                    .and_then(|l| ctx.snapshot(&l, consumed).map(|s| (l, s)))
                {
                    Ok((l, snapshot)) => {
                        tx.commit()?;
                        prepared = Some(
                            snapshot
                                .verify_preview()
                                .and_then(|_| snapshot.build(&l.bundle, &device)),
                        );
                        continue;
                    }
                    Err(e) => Err(e),
                }
            } else {
                ctx.process_reader(&device, &cap, &request, nominations, prepared, preview)
            };
            let (mut summary, parts) = match outcome {
                Ok(reply) => reply,
                Err(Error::Refused(reason)) => {
                    ctx.tx.batch_execute("ROLLBACK TO SAVEPOINT reading")?;
                    (reason, vec![])
                }
                Err(e) => return Err(e),
            };
            let digest = summary["development"].as_str();
            let epoch = summary["fence"]["epoch"].as_i64();
            ctx.tx.execute("INSERT INTO clade.context_requests(workspace,device,request,fingerprint,digest,epoch,result) VALUES($1,$2,$3,$4,$5,$6,$7)",
                &[&ws,&device.as_str(),&id,&fingerprint,&digest,&epoch,&summary])?;
            audit(
                ctx.tx,
                ws,
                &internal,
                &json!({"protocol":request.schema,"device":device,"request_sha256":fingerprint}),
                &json!({"kind":summary["kind"],"error":summary["error"],"development":digest,"epoch":epoch,"consumed":summary["consumed"]}),
            )?;
            if !parts.is_empty() {
                summary["parts"] = json!(parts);
            }
            if let Some(deadline) = summary["deadline"].as_i64() {
                let remaining = deadline - sql_number(ctx.now()?)?;
                if remaining <= 0 {
                    return refuse("lease_expired");
                }
                summary["remaining_ms"] = json!(remaining);
            }
            tx.commit()?;
            if summary["kind"] == "codex_sent" {
                let guard = |release: &mut dyn FnMut() -> Result<()>| -> Result<()> {
                    let mut tx = Self::transaction(&mut self.client)?;
                    lock_workspace(&mut tx, ws, false)?;
                    if has_holds(&mut tx,ws)? || tx.query_opt("SELECT 1 FROM clade.devices WHERE workspace=$1 AND fingerprint=$2 AND device=$3 AND capability=$4 AND NOT revoked FOR SHARE", &[&ws,&hash(token.as_bytes()),&device.as_str(),&json!(cap)])?.is_none(){
                        return Err(Error::Unauthorized)
                    }
                    let mut ctx = Context {
                        tx: &mut tx,
                        workspace: &self.workspace,
                        request: &internal,
                    };
                    let l = ctx.live_reader(
                        &device,
                        &cap,
                        request.command.fence().ok_or(Error::CorruptData)?,
                    )?;
                    ctx.agent_permit(&l)?;
                    release()?;
                    tx.commit()?;
                    Ok(())
                };
                agent::codex::send(&mut summary, guard)?;
                // Execution and accounting survive lost ACKs, bad output, lease
                // loss and revocation. Only a later Complete may change a draft.
                let mut tx = Self::transaction(&mut self.client)?;
                lock_workspace(&mut tx, ws, false)?;
                let mut ctx = Context {
                    tx: &mut tx,
                    workspace: &self.workspace,
                    request: &internal,
                };
                ctx.observe_codex(&device, &summary)?;
                tx.commit()?;
            }
            return Ok(summary);
        }
    }
}

impl Context<'_, '_> {
    fn disclose(
        &mut self,
        device: &SourceId,
        cap: &Capability,
        mut summary: Value,
    ) -> Result<Value> {
        if !summary["fence"].is_object() {
            return Ok(summary);
        }
        // Losing the finish ACK must not reopen the lease. Only its exact,
        // body-free receipt can be read back from the terminal state.
        let status = if summary["kind"] == "failed" {
            "paused"
        } else if summary["kind"] == "sealed" {
            "sealed"
        } else if summary["kind"] == "context_ready" {
            "context_ready"
        } else {
            "leased"
        };
        let l = self.check_attempt(device, cap, &decode(summary["fence"].clone())?, status)?;
        if summary["development"] != l.hash {
            return refuse("stale_attempt");
        }
        if l.agent() && !matches!(summary["kind"].as_str(), Some("sealed" | "failed")) {
            self.agent_permit(&l)?;
        }
        if l.scope()["processors_digest"].is_string()
            && matches!(summary["kind"].as_str(), Some("leased" | "issued"))
            && summary["reference"]["source"]["kind"] != "draft"
            && self.edit_record(&l)?.is_some()
        {
            return refuse("already_collecting");
        }
        match summary["kind"].as_str() {
            Some("leased") => summary["parts"] = json!(self.required_parts(l.scope())?),
            Some("issued") => {
                summary["parts"] = json!([self.restore_piece(&l, &summary["reference"])?])
            }
            _ => {}
        }
        summary["deadline"] = json!(l.deadline.min(l.progress + crate::devices::STALL));
        summary["remaining_ms"] = json!(l.remaining(sql_number(self.now()?)?)?);
        Ok(summary)
    }

    fn reader_usage(&mut self, hash: &str) -> Result<Usage> {
        self.tx
            .query_opt(
                "SELECT result->'usage' FROM clade.context_requests
            WHERE workspace=$1 AND digest=$2 AND NOT reserved ORDER BY seq DESC LIMIT 1",
                &[&self.workspace.as_str(), &hash],
            )?
            .map(|r| decode(r.get(0)))
            .transpose()
            .map(Option::unwrap_or_default)
    }

    fn process_reader(
        &mut self,
        device: &SourceId,
        cap: &Capability,
        request: &Request,
        nominations: Option<Nominations>,
        prepared: Option<Result<candidate::Prepared>>,
        preview: Option<Result<(String, String)>>,
    ) -> Result<(Value, Vec<Part>)> {
        let native = matches!(request.schema, clade_engine::device::context::Schema::V3);
        let op = &request.command;
        let (mut l, mut usage, mut parts) = match op {
            Operation::Poll { capability }
            | Operation::AgentPoll { capability, .. }
            | Operation::CandidatePoll { capability, .. }
            | Operation::ProcessorPoll { capability, .. } => {
                if cap != capability {
                    return refuse("capability_mismatch");
                }
                let Some(grant) = self.claim(device, cap, op, native)? else {
                    return Ok((json!({"idle":true}), vec![]));
                };
                grant
            }
            _ => {
                let l = self.live_reader(device, cap, op.fence().ok_or(Error::CorruptData)?)?;
                let usage = self.reader_usage(&l.hash)?;
                (l, usage, vec![])
            }
        };
        usage.searches=self.tx.query_one("SELECT count(*) FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND reserved",&[&self.workspace.as_str(),&l.hash])?.get::<_,i64>(0) as usize;
        let limits = Limits::from_scope(l.scope(), l.reader.turns)?;
        if l.agent() {
            if matches!(
                op,
                Operation::Turn { .. } | Operation::Search { .. } | Operation::Finish { .. }
            ) {
                return refuse("invalid_transition");
            }
            self.gate_agent(&l, op)?;
        }
        let processor = &l.scope()["context_budget"]["processor"];
        if processor.is_object()
            && matches!(
                op,
                Operation::Read { .. }
                    | Operation::Turn { .. }
                    | Operation::Edited { .. }
                    | Operation::TestRequest { .. }
            )
        {
            usage.actions += 1;
            if matches!(op, Operation::Turn { .. }) {
                usage.output_reserved += decode::<usize>(processor["output"].clone())?;
            }
            if matches!(op, Operation::TestRequest { .. }) {
                usage.tests += 1;
            }
            let remaining = match op {
                Operation::TestRequest { .. }
                | Operation::Read {
                    source: Selection::Draft { .. },
                    ..
                } => 0,
                Operation::Edited { .. } if l.agent() => 0,
                Operation::Edited { .. } => 1,
                Operation::Turn { .. } => 2,
                _ => 3,
            };
            if usage.actions + usage.searches + remaining > limits.0.actions {
                return refuse("context_overflow");
            }
            limits.check(&usage)?;
        }
        if matches!(
            op,
            Operation::Turn { .. } | Operation::Read { .. } | Operation::Search { .. }
        ) && !matches!(
            op,
            Operation::Read {
                source: Selection::Draft { .. },
                ..
            }
        ) && self.edit_record(&l)?.is_some()
        {
            return refuse("already_collecting");
        }
        let mut event = match op {
            Operation::Agent { step, .. } => {
                self.agent_step(&l, step, &mut usage, &mut parts, preview)?
            }
            Operation::AgentPoll { .. }
            | Operation::Poll { .. }
            | Operation::CandidatePoll { .. }
            | Operation::ProcessorPoll { .. } => {
                json!({"kind":"leased","capability":cap,"scope_digest":l.bundle["scope_digest"],"origin":l.bundle["origin"],
                    "inputs":parts.iter().map(|p|&p.reference).collect::<Vec<_>>(),"optional":l.scope()["optional"],"budget":l.scope()["context_budget"]})
            }
            Operation::Heartbeat { .. } => json!({"kind":"heartbeat"}),
            Operation::Search { .. } => self.section_hits(
                nominations.ok_or(Error::CorruptData)?,
                l.scope()["optional"].as_array().ok_or(Error::CorruptData)?,
            )?,
            Operation::Read {
                source,
                offset,
                limit,
                ..
            } => {
                let (event, part) = self.issue(
                    &l,
                    source,
                    *offset,
                    *limit,
                    limits.0.bytes.saturating_sub(usage.bytes),
                    usage.reads + 1 < limits.0.reads
                        && (!processor.is_object()
                            || usage.actions
                                + usage.searches
                                + if matches!(source, Selection::Draft { .. }) {
                                    0
                                } else {
                                    3
                                }
                                < limits.0.actions),
                )?;
                usage.bytes += part.text.len();
                usage.reads += 1;
                parts.push(part);
                event
            }
            Operation::Turn {
                previous,
                reads,
                wire,
                ..
            } => {
                if processor.is_object()
                    && wire.len() > decode::<usize>(l.scope()["context_budget"]["window"].clone())?
                {
                    return refuse("context_overflow");
                }
                usage.turns += 1;
                usage.tokens += wire.len();
                limits.check(&usage)?;
                self.record_turn(&l, previous, reads, wire, &usage)?
            }
            Operation::Edited {
                consumed,
                response_sha256,
                ..
            } => self.record_edits(&l, consumed, response_sha256)?,
            Operation::TestRequest { .. }
            | Operation::TestRunning { .. }
            | Operation::Observed { .. } => self.test_transition(&l, op)?,
            Operation::Begin { execution, .. } => self.begin_upload(&l, execution)?,
            Operation::Part { chunk, .. } => self.add_part(&l, chunk)?,
            Operation::Seal { consumed, .. } => {
                self.adopt(&l, consumed, prepared.ok_or(Error::CorruptData)??)?
            }
            Operation::Failed { reason, .. } => {
                if !l.scope()["editor"].is_object() {
                    return refuse("read_only");
                }
                json!({"kind":"failed","reason":reason})
            }
            Operation::Finish { consumed, .. } => {
                if l.scope()["editor"].is_object() {
                    return refuse("candidate_required");
                }
                let (previous, round) = self.latest_turn(&l)?;
                if round == 0 || previous != *consumed {
                    return refuse("stale_context");
                }
                json!({"kind":"context_ready","consumed":consumed})
            }
        };
        if matches!(
            op,
            Operation::AgentPoll { .. }
                | Operation::Poll { .. }
                | Operation::CandidatePoll { .. }
                | Operation::ProcessorPoll { .. }
        ) && l.scope()["editor"].is_object()
        {
            event["editor"] = l.scope()["editor"].clone();
            if l.agent() {
                event["model_permit"] = l.scope()["model_permit"].clone();
                event["model_policy_ref"] = l.scope()["model_policy_ref"].clone();
            }
            if processor.is_object() {
                event["compile_manifest_digest"] = l.scope()["compile_manifest_digest"].clone();
            }
        }
        limits.check(&usage)?;
        self.advance(&mut l, op)?;
        event["schema"] = json!(if native {
            "clade.device.v3"
        } else {
            "clade.device.v2"
        });
        event["development"] = json!(l.hash);
        event["fence"] = json!(l.fence);
        event["usage"] = json!(usage);
        event["deadline"] = json!(l.deadline.min(l.progress + crate::devices::STALL));
        event["expires"] = json!(l.expires);
        Ok((event, parts))
    }
}
