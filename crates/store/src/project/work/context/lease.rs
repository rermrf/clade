use super::*;
use crate::devices::{LEASE, STALL};
use clade_engine::{device::Control, fixed::Binding};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::project) struct Command {
    pub(in crate::project) order: RunId,
    digest: String,
    epoch: i64,
    action: Control,
}

impl Context<'_, '_> {
    fn reader_card(
        &mut self,
        order: &RunId,
        hash: &str,
        device: &SourceId,
        cap: &Capability,
    ) -> Result<(Value, Reader)> {
        let card = self.work_card(order, Purpose::Develop, None)?;
        if card.hash != hash || !card.approved()? || !card.bundle["scope"]["reader"].is_object() {
            return refuse("not_approved");
        }
        let b = card.bundle;
        let reader: Reader = decode(b["scope"]["reader"].clone())?;
        if &reader.capability != cap || !reader.devices.contains(device) {
            return refuse("capability_mismatch");
        }
        let binding: Binding = decode(b["binding"].clone())?;
        for path in decode::<Vec<String>>(b["paths"].clone())? {
            let rules = self.rules(&cap.repository, &path)?;
            if rules.len() != 1
                || rules[0].suspended
                || rules[0].document != binding.design
                || rules[0].generation != sql_number(binding.generation.get())?
            {
                return refuse("path_binding_mismatch");
            }
        }
        Ok((b, reader))
    }

    // The total clock starts at activation, not first poll or reassignment.
    pub(in crate::project::work) fn queue_reader(&mut self, hash: &str, b: &Value) -> Result<()> {
        let ws = self.workspace.as_str();
        let start:i64=self.tx.query_one("SELECT floor(extract(epoch FROM recorded)*1000)::bigint FROM clade.work_grants WHERE workspace=$1 AND digest=$2 AND effect='activate'", &[&ws,&hash])?.get(0);
        let seconds: i64 = decode(b["scope"]["budget"]["seconds"].clone())?;
        let expires = decode::<i64>(b["expires_at"].clone())?.min(start + seconds * 1000);
        if agent::codex::enabled(&b["scope"]) {
            let scope = &b["scope"];
            let profile = clade_engine::device::context::agent::v2::experiment::profile(
                &scope["model_permit"],
            );
            let n = clade_engine::device::context::agent::v2::rounds(
                decode(profile["reads"].clone())?,
                decode(profile["edits"].clone())?,
                decode(profile["pages"].clone())?,
                8,
            )
            .map_err(invalid)?;
            let floor = agent::codex::time_floor(scope, n, decode(profile["edits"].clone())?)?;
            let end = expires.min(decode(scope["model_permit"]["expires_ms"].clone())?);
            if self.now()?.saturating_add(floor) > end as u64 {
                return refuse("model_timeout");
            }
        }
        self.tx.execute("INSERT INTO clade.work_attempts(workspace,digest,epoch,deadline,progress,expires,status) VALUES($1,$2,0,$3,$4,$3,'queued')",&[&ws,&hash,&expires,&start])?;
        Ok(())
    }

    pub(super) fn claim(
        &mut self,
        device: &SourceId,
        cap: &Capability,
        op: &Operation,
        native: bool,
    ) -> Result<Option<(Lease, Usage, Vec<Part>)>> {
        self.available(device)?;
        let ws = self.workspace.as_str();
        let now = sql_number(self.now()?)?;
        let rows=self.tx.query("SELECT w.work_order,w.digest,e.epoch,e.expires,
                 (SELECT count(*) FROM clade.work_attempts a WHERE a.workspace=w.workspace AND a.digest=w.digest AND a.epoch>0)
            FROM clade.work_orders w JOIN clade.work_grants g USING(workspace,digest)
            JOIN LATERAL (SELECT * FROM clade.work_attempts a WHERE a.workspace=w.workspace AND a.digest=w.digest ORDER BY epoch DESC LIMIT 1) e ON true
            WHERE w.workspace=$1 AND w.action='develop' AND g.effect='activate'
            AND w.bundle#>'{scope,reader,capability}'=$2 AND (w.bundle#>'{scope,reader,devices}') ? $3
            AND NOT EXISTS (SELECT 1 FROM clade.work_withdrawals x WHERE x.workspace=w.workspace AND x.digest=w.digest)
            AND e.expires>$4 AND (e.status='queued' OR (e.status='leased' AND (e.deadline<=$4 OR e.progress<=$5)))
            ORDER BY g.recorded,w.digest", &[&ws,&json!(cap),&device.as_str(),&now,&(now-STALL)])?;
        let mut exhausted = false;
        for row in rows {
            let expires: i64 = row.get(3);
            if expires <= now {
                continue;
            }
            let order = decode(json!(row.get::<_, &str>(0)))?;
            let hash: String = row.get(1);
            let (bundle, reader) = match self.reader_card(&order, &hash, device, cap) {
                Err(Error::Refused(_)) => continue,
                other => other?,
            };
            if (work_version(&bundle)? == 2) != native {
                continue;
            }
            let editor = &bundle["scope"]["editor"];
            match op {
                Operation::Poll { .. } if editor.is_null() => {}
                Operation::AgentPoll {
                    processors,
                    model_image,
                    test_image,
                    permit,
                    adapter,
                    ..
                } if native
                    && adapter
                        .as_deref()
                        .unwrap_or(clade_engine::device::context::agent::PROTOCOL)
                        == bundle["scope"]["model_permit"]["adapter"]
                    && bundle["scope"]["mode"] == "local"
                    && bundle["scope"]["model_policy_ref"] == *permit
                    && bundle["scope"]["processors_digest"] == *processors
                    && editor["model_image"] == *model_image
                    && editor["toolchain"]["image_digest"] == *test_image => {}
                Operation::ProcessorPoll {
                    processors,
                    model_image,
                    test_image,
                    ..
                } if native
                    && bundle["scope"]["mode"].is_null()
                    && bundle["scope"]["processors_digest"] == *processors
                    && editor["model_image"] == *model_image
                    && editor["toolchain"]["image_digest"] == *test_image => {}
                Operation::CandidatePoll {
                    model_image,
                    test_image,
                    ..
                } if editor["toolchain"].get("processors").is_none()
                    && editor["model_image"] == *model_image
                    && editor["toolchain"]["image_digest"] == *test_image => {}
                _ => continue,
            }
            if row.get::<_, i64>(4) >= decode::<i64>(bundle["scope"]["budget"]["attempts"].clone())?
            {
                continue;
            }
            let now = sql_number(self.now()?)?;
            if expires <= now {
                continue;
            }
            let epoch=self.tx.query_one("SELECT coalesce(max(epoch),0)+1 FROM clade.work_attempts JOIN clade.work_orders USING(workspace,digest)
                 WHERE workspace=$1 AND work_order=$2",&[&ws,&order.as_str()])?.get(0);
            let fence = Fence {
                run: order,
                epoch,
                instance: Uuid::new_v4().to_string().try_into().map_err(invalid)?,
            };
            let deadline = expires.min(now + LEASE);
            let lease = Lease {
                bundle,
                reader,
                hash,
                fence,
                deadline,
                expires,
                progress: now,
                device: device.clone(),
            };
            if lease.agent() {
                self.agent_permit(&lease)?;
                if !self.agent_available(&lease)? {
                    continue;
                }
            }
            // Reserve a complete first turn before touching the previous attempt.
            // A depleted order must not starve other orders on this device.
            let parts = self.required_parts(lease.scope())?;
            let mut usage = self.reader_usage(&lease.hash)?;
            usage.bytes += parts.iter().map(|p| p.text.len()).sum::<usize>();
            usage.reads += parts.len();
            let mut reserve = usage.clone();
            if lease.agent() {
                agent::minimum(lease.scope(), &parts, &mut reserve)?;
                if agent::codex::enabled(lease.scope())
                    && ((expires.min(decode::<i64>(
                        lease.scope()["model_permit"]["expires_ms"].clone(),
                    )?) - now)
                        .max(0) as u64)
                        < agent::codex::time_floor(
                            lease.scope(),
                            usize::from(reserve.turns - usage.turns),
                            reserve.tests - usage.tests,
                        )?
                {
                    exhausted = true;
                    continue;
                }
            } else {
                reserve.turns += 1;
                if let Some(output) =
                    lease.scope()["context_budget"]["processor"]["output"].as_u64()
                {
                    reserve.output_reserved += output as usize;
                    reserve.tests += 1;
                    reserve.actions += 3;
                    let pending:i64=self.tx.query_one("SELECT count(*) FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND reserved",&[&ws,&lease.hash])?.get(0);
                    reserve.actions += pending as usize;
                }
                reserve.tokens += assemble(&lease.fence, 1, &parts).map_err(invalid)?.len();
            }
            if Limits::from_scope(lease.scope(), lease.reader.turns)?
                .check(&reserve)
                .is_err()
            {
                exhausted = true;
                continue;
            }
            let prior: i64 = row.get(2);
            if prior > 0 {
                self.interrupt_test(&lease.hash, prior, "expired")?;
            }
            self.tx.execute("UPDATE clade.work_attempts SET status=CASE WHEN epoch=0 THEN 'claimed' ELSE 'expired' END WHERE workspace=$1 AND digest=$2 AND epoch=$3",&[&ws,&lease.hash,&prior])?;
            self.tx.execute(
                "INSERT INTO clade.work_attempts VALUES($1,$2,$3,$4,$5,$6,$7,$8,'leased')",
                &[
                    &ws,
                    &lease.hash,
                    &epoch,
                    &lease.fence.instance.as_str(),
                    &device.as_str(),
                    &deadline,
                    &now,
                    &expires,
                ],
            )?;
            return Ok(Some((lease, usage, parts)));
        }
        if exhausted {
            return refuse("context_overflow");
        }
        Ok(None)
    }

    pub(super) fn live_reader(
        &mut self,
        device: &SourceId,
        cap: &Capability,
        f: &Fence,
    ) -> Result<Lease> {
        self.check_attempt(device, cap, f, "leased")
    }
    pub(super) fn check_attempt(
        &mut self,
        device: &SourceId,
        cap: &Capability,
        f: &Fence,
        status: &str,
    ) -> Result<Lease> {
        let ws = self.workspace.as_str();
        let row=self.tx.query_opt("SELECT a.digest,a.deadline,a.expires,a.progress FROM clade.work_attempts a JOIN clade.work_orders w USING(workspace,digest)
            WHERE workspace=$1 AND work_order=$2 AND epoch=$3 AND instance=$4 AND device=$5 AND status=$6",
            &[&ws,&f.run.as_str(),&f.epoch,&f.instance.as_str(),&device.as_str(),&status])?.ok_or_else(||invalid("stale_attempt"))?;
        let hash: String = row.get(0);
        let (bundle, reader) = self.reader_card(&f.run, &hash, device, cap)?;
        let lease = Lease {
            bundle,
            reader,
            hash,
            fence: f.clone(),
            device: device.clone(),
            deadline: row.get(1),
            expires: row.get(2),
            progress: row.get(3),
        };
        lease.remaining(sql_number(self.now()?)?)?;
        Ok(lease)
    }
    pub(super) fn advance(&mut self, l: &mut Lease, op: &Operation) -> Result<()> {
        let now = sql_number(self.now()?)?;
        l.remaining(now)?;
        let mut status = "leased";
        match op {
            Operation::Finish { .. } => status = "context_ready",
            Operation::Seal { .. } => status = "sealed",
            Operation::Failed { .. } => status = "paused",
            Operation::Heartbeat { .. } => l.deadline = l.expires.min(now + LEASE),
            Operation::Search { .. }
            | Operation::CandidatePoll { .. }
            | Operation::AgentPoll { .. }
            | Operation::ProcessorPoll { .. }
            | Operation::Poll { .. } => {
                return Ok(());
            }
            Operation::Agent { step, .. }
                if matches!(
                    **step,
                    clade_engine::device::context::agent::Step::Lookup { .. }
                ) =>
            {
                return Ok(());
            }
            _ => l.progress = now,
        }
        if status == "paused" {
            self.interrupt_test(&l.hash, l.fence.epoch, "failure")?;
        }
        self.tx.execute("UPDATE clade.work_attempts SET status=$4,deadline=$5,progress=$6 WHERE workspace=$1 AND digest=$2 AND epoch=$3",
            &[&self.workspace.as_str(),&l.hash,&l.fence.epoch,&status,&l.deadline,&l.progress])?;
        Ok(())
    }

    pub(in crate::project) fn control_reader(
        &mut self,
        cmd: Command,
        serial: u64,
    ) -> Result<Value> {
        let card = self.work_card(&cmd.order, Purpose::Develop, None)?;
        if card.hash != cmd.digest || card.serial != sql_number(serial)? || !card.approved()? {
            return refuse("stale_card");
        }
        let ws = self.workspace.as_str();
        let row=self.tx.query_opt("SELECT epoch,status,expires,count(*) FILTER(WHERE epoch>0) OVER() FROM clade.work_attempts WHERE workspace=$1 AND digest=$2 ORDER BY epoch DESC LIMIT 1",
            &[&ws,&card.hash])?.ok_or_else(||invalid("stale_attempt"))?;
        if row.get::<_, i64>(0) != cmd.epoch {
            return refuse("stale_attempt");
        }
        let next = match (row.get::<_, &str>(1), cmd.action) {
            ("leased" | "queued", Control::Pause) => "paused",
            ("paused", Control::Resume) | ("leased", Control::Takeover) => {
                if sql_number(self.now()?)? >= row.get::<_, i64>(2)
                    || row.get::<_, i64>(3)
                        >= decode::<i64>(card.bundle["scope"]["budget"]["attempts"].clone())?
                {
                    return refuse("budget_exhausted");
                }
                "queued"
            }
            ("paused" | "queued" | "leased", Control::Cancel) => "cancelled",
            _ => return refuse("invalid_transition"),
        };
        if row.get::<_, &str>(1) == "leased" {
            self.interrupt_test(&card.hash, cmd.epoch, next)?;
        }
        self.tx.execute("UPDATE clade.work_attempts SET status=$4 WHERE workspace=$1 AND digest=$2 AND epoch=$3",&[&ws,&card.hash,&cmd.epoch,&next])?;
        Ok(json!({"status":next,"epoch":cmd.epoch}))
    }

    pub(in crate::project::work) fn reader_status(
        &mut self,
        hash: &str,
        result: &mut Value,
        history: bool,
    ) -> Result<()> {
        let ws = self.workspace.as_str();
        let Some(row)=self.tx.query_opt("SELECT epoch,status,deadline,progress,expires FROM clade.work_attempts WHERE workspace=$1 AND digest=$2 ORDER BY epoch DESC LIMIT 1", &[&ws,&hash])? else {return Ok(())};
        let now = sql_number(self.now()?)?;
        let mut status: &str = row.get(1);
        if (status == "leased"
            && (row.get::<_, i64>(2) <= now || row.get::<_, i64>(3) + STALL <= now))
            || (matches!(status, "paused" | "queued") && row.get::<_, i64>(4) <= now)
        {
            status = "expired";
        }
        if status == "leased" && result["bundle"]["scope"]["editor"].is_object() {
            let phase=self.tx.query_opt("SELECT result->>'kind' FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND result->>'kind' IN ('consumed','collecting') ORDER BY seq DESC LIMIT 1", &[&ws,&hash,&row.get::<_,i64>(0)])?;
            if let Some(r) = phase {
                status = if r.get::<_, &str>(0) == "consumed" {
                    "context_ready"
                } else {
                    "collecting"
                };
            }
        }
        if status == "sealed" {
            let r = self.tx.query_one(
                "SELECT reference,record FROM clade.change_sets WHERE workspace=$1 AND digest=$2",
                &[&ws, &hash],
            )?;
            result["change_set"] =
                json!({"digest":r.get::<_,&str>(0),"record":r.get::<_,Value>(1)});
        }
        if result["status"] == "queued" {
            result["status"] = json!(status);
        }
        result["attempt"] =
            json!({"epoch":row.get::<_,i64>(0),"status":status,"expires":row.get::<_,i64>(4)});
        if history {
            let rows=self.tx.query("SELECT device,request,result FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND result->>'kind'<>'heartbeat' ORDER BY seq",&[&ws,&hash])?;
            result["context"]=Value::Array(rows.iter().map(|r|json!({"device":r.get::<_,&str>(0),"request":r.get::<_,&str>(1),"event":r.get::<_,Value>(2)})).collect());
        }
        Ok(())
    }
}
impl Lease {
    pub(super) fn remaining(&self, now: i64) -> Result<i64> {
        let remaining = self.deadline.min(self.progress + STALL).min(self.expires) - now;
        if remaining <= 0 {
            return refuse("lease_expired");
        }
        Ok(remaining)
    }
}
