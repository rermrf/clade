//! All device commands share the workspace authority lock with approvals and
//! revisions. A device never receives database, browser or provider credentials.
use crate::{
    Context, Error, Result, Store, Task, audit, contains_nul, decode, has_holds, knowledge::hash,
    lock_workspace, refuse, runs::report, sql_number,
};
use clade_engine::{
    AttemptId, CommitId, Event, NETWORK_SCHEMA, Phase, RoleId, RunId, SourceId,
    device::{Capability, Change, Control, Fence, Grant, Mode, Operation, Request, Tool, oid},
    fixed::Run,
};
use serde_json::{Value, json};
use std::num::NonZeroU64;
use uuid::Uuid;

pub(crate) const LEASE: i64 = 30_000;
pub(crate) const STALL: i64 = 90_000;

fn number(n: i64) -> Result<NonZeroU64> {
    u64::try_from(n)
        .ok()
        .and_then(NonZeroU64::new)
        .ok_or(Error::CorruptData)
}

impl Store {
    pub fn add_device(&mut self, device: SourceId, capability: Capability) -> Result<Value> {
        if self.simulation {
            return Err(Error::ProfileMismatch);
        }
        if !capability.valid() {
            return refuse("invalid_capability");
        }
        let mut tx = Self::transaction(&mut self.client)?;
        let ws = self.workspace.as_str();
        lock_workspace(&mut tx, ws, false)?;
        if has_holds(&mut tx, ws)? {
            return Err(Error::Unauthorized);
        }
        let key = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        if tx.execute(
            "INSERT INTO clade.devices(workspace,device,capability,fingerprint)
            VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING",
            &[
                &ws,
                &device.as_str(),
                &json!(capability),
                &hash(key.as_bytes()),
            ],
        )? != 1
        {
            return refuse("device_exists");
        }
        audit(
            &mut tx,
            ws,
            &Uuid::new_v4().to_string(),
            &json!({"register":device}),
            &json!(capability),
        )?;
        tx.commit()?;
        Ok(json!({"device":device,"token":key}))
    }

    pub fn device(&mut self, token: &str, request: Request) -> Result<Value> {
        if self.simulation || token.len() != 64 || contains_nul(&json!(request)) {
            return Err(Error::Unauthorized);
        }
        let ws = self.workspace.as_str();
        let mut tx = Self::transaction(&mut self.client)?;
        lock_workspace(&mut tx, ws, false)?;
        if has_holds(&mut tx, ws)? {
            return Err(Error::Unauthorized);
        }
        let Some(row) = tx.query_opt(
            "UPDATE clade.devices SET heartbeat=clock_timestamp()
            WHERE workspace=$1 AND fingerprint=$2 AND NOT revoked RETURNING device,capability",
            &[&ws, &hash(token.as_bytes())],
        )?
        else {
            return Err(Error::Unauthorized);
        };
        let device: SourceId = decode(json!(row.get::<_, String>(0)))?;
        let cap: Capability = decode(row.get(1))?;
        let id = request.id.as_str();
        let internal = Uuid::new_v4().to_string();
        let payload = json!(request.command);
        let mut ctx = Context {
            tx: &mut tx,
            workspace: &self.workspace,
            request: &internal,
        };
        let cached = ctx.tx.query_opt(
            "SELECT payload,result FROM clade.device_requests
            WHERE workspace=$1 AND device=$2 AND request=$3",
            &[&ws, &device.as_str(), &id],
        )?;
        if let Some(row) = cached {
            if row.get::<_, Value>(0) != payload {
                let conflict = json!({"error":"request_id_conflict"});
                audit(
                    ctx.tx,
                    ws,
                    &internal,
                    &json!({"device":device,"id":id,
                    "conflict_sha256":hash(payload.to_string().as_bytes())}),
                    &conflict,
                )?;
                tx.commit()?;
                return Ok(conflict);
            }
            let mut result: Value = row.get(1);
            // A cached lease or heartbeat is not proof of current ownership.
            if let Some(key) = result.get("fence") {
                let fence: Fence = decode(key.clone())?;
                let active = ctx.live_lease(&device, &fence)?;
                result["remaining_ms"] = json!(active.remaining);
            }
            tx.commit()?;
            return Ok(result);
        }
        ctx.tx.batch_execute("SAVEPOINT operation")?;
        let result = match ctx.handle(&device, &cap, request.command) {
            Ok(result) => result,
            Err(Error::Refused(reason)) => {
                ctx.tx.batch_execute("ROLLBACK TO SAVEPOINT operation")?;
                reason
            }
            Err(e) => return Err(e),
        };
        tx.execute(
            "INSERT INTO clade.device_requests VALUES($1,$2,$3,$4,$5)",
            &[&ws, &device.as_str(), &id, &payload, &result],
        )?;
        let mut summary = result.clone();
        if let Some(map) = summary.as_object_mut() {
            map.remove("instruction");
        }
        audit(
            &mut tx,
            ws,
            &internal,
            &json!({"device":device,"id":id,"operation":payload}),
            &summary,
        )?;
        tx.commit()?;
        Ok(result)
    }
}

struct Active {
    run: Run,
    details: Value,
    head: CommitId,
    deadline: i64,
    remaining: i64,
    progress: i64,
    now: i64,
}

impl Context<'_, '_> {
    pub(crate) fn authority(&mut self, run: &Run) -> Result<()> {
        self.check_run_card(run.id(), &run.log.manifest.plan.id)?;
        if self.authorized(&run.binding(), &run.path)? != run.log.manifest.repository {
            return refuse("stale_binding");
        }
        Ok(())
    }

    pub fn schedule(
        &mut self,
        id: RunId,
        cap: Capability,
        budget: u32,
        attempts: u8,
    ) -> Result<Value> {
        let ws = self.workspace.as_str();
        let mut run = self.load(&id)?;
        self.authority(&run)?;
        if matches!(
            cap.model.as_str(),
            clade_engine::project::candidate::EDITOR | clade_engine::project::processor::MODEL
        ) {
            return refuse("invalid_capability");
        }
        if !cap.valid() || cap.repository != run.log.manifest.repository || cap.pool != run.executor
        {
            return refuse("invalid_capability");
        }
        if !(10..=3600).contains(&budget) || !(1..=8).contains(&attempts) {
            return refuse("invalid_budget");
        }
        let Some(r) = self.tx.query_opt(
            "SELECT c.bundle#>>'{target,head}' FROM clade.run_cards rc
            JOIN clade.cards c USING(workspace,plan,serial) WHERE workspace=$1 AND run=$2",
            &[&ws, &id.as_str()],
        )?
        else {
            return refuse("approval_required");
        };
        let head: &str = r.get(0);
        if !oid(head) || !oid(run.base.as_str()) || head.len() != run.base.as_str().len() {
            return refuse("invalid_git_oid");
        }
        if !matches!(report(&run)?.state, Phase::Ready) || !run.log.events.is_empty() {
            return refuse("not_ready");
        }
        let Some(row) = self.tx.query_opt(
            "UPDATE clade.outbox SET result=$3,completed_by=$4
            WHERE workspace=$1 AND task=$2 AND result IS NULL RETURNING id",
            &[
                &ws,
                &json!(Task::Execute { run: id.clone() }),
                &json!({"scheduled":id}),
                &self.request,
            ],
        )?
        else {
            return refuse("not_ready");
        };
        let deadline = sql_number(self.now()?)? + i64::from(budget) * 1000;
        self.tx.execute("INSERT INTO clade.jobs(workspace,run,capability,expected_head,queued,deadline,attempts,status)
            VALUES($1,$2,$3,$4,$5,$6,$7,'queued')", &[&ws,&id.as_str(),&json!(cap),&head,&row.get::<_,i64>(0),&deadline,&i32::from(attempts)])?;
        run.log.schema = NETWORK_SCHEMA.into();
        run.log.manifest.engine = 2;
        self.save(&run)?;
        Ok(json!({"run":id,"deadline":deadline,"status":"queued"}))
    }

    pub fn devices(&mut self, after: Option<SourceId>) -> Result<Value> {
        let rows = self.tx.query(
            "SELECT device,capability,revoked,heartbeat::text FROM clade.devices
            WHERE workspace=$1 AND device>$2 ORDER BY device LIMIT 101",
            &[
                &self.workspace.as_str(),
                &after.as_ref().map_or("", SourceId::as_str),
            ],
        )?;
        let devices = rows
            .iter()
            .take(100)
            .map(|r| {
                json!({"device":r.get::<_,String>(0),"capability":r.get::<_,Value>(1),
            "revoked":r.get::<_,bool>(2),"heartbeat":r.get::<_,Option<String>>(3)})
            })
            .collect::<Vec<_>>();
        let more = rows.len() > 100;
        Ok(
            json!({"devices":devices,"more":more,"after":more.then(||devices[99]["device"].clone())}),
        )
    }

    pub fn execution_status(&mut self, id: &RunId) -> Result<Value> {
        let ws = self.workspace.as_str();
        let Some(job) = self.tx.query_opt(
            "SELECT to_jsonb(j) FROM clade.jobs j WHERE workspace=$1 AND run=$2",
            &[&ws, &id.as_str()],
        )?
        else {
            return refuse("not_found");
        };
        let mut result: Value = job.get(0);
        let rows=self.tx.query("SELECT to_jsonb(e) FROM clade.executions e WHERE workspace=$1 AND run=$2 ORDER BY epoch",&[&ws,&id.as_str()])?;
        result["history"] = json!(
            rows.iter()
                .map(|r| r.get::<_, Value>(0))
                .collect::<Vec<_>>()
        );
        let now = sql_number(self.now()?)?;
        result["now"] = json!(now);
        let attempts = result["attempts"].as_i64().ok_or(Error::CorruptData)?;
        let epoch = result["epoch"].as_i64().ok_or(Error::CorruptData)?;
        let end = result["deadline"].as_i64().ok_or(Error::CorruptData)?;
        let live = result["history"]
            .as_array()
            .and_then(|list| list.last())
            .is_some_and(|h| {
                h["ended"].is_null()
                    && h["deadline"].as_i64().is_some_and(|t| t > now)
                    && h["progress"].as_i64().is_some_and(|t| t + STALL > now)
            });
        result["lease_live"] = json!(live && now < end);
        result["budget_exhausted"] = json!(now >= end || (epoch >= attempts && !live));
        let run = self.load(id)?;
        result["binding"] = match self.authority(&run) {
            Ok(()) => json!({"current":true}),
            Err(Error::Refused(v)) => v,
            Err(e) => return Err(e),
        };
        Ok(result)
    }

    pub fn disable_device(&mut self, device: &SourceId) -> Result<Value> {
        let ws = self.workspace.as_str();
        if self.tx.execute("UPDATE clade.devices SET revoked=true WHERE workspace=$1 AND device=$2 AND NOT revoked",&[&ws,&device.as_str()])?==0{return refuse("inactive_device");}
        for row in self.tx.query("SELECT run,epoch FROM clade.executions WHERE workspace=$1 AND device=$2 AND ended IS NULL",&[&ws,&device.as_str()])? {
            let id:RunId=decode(json!(row.get::<_,String>(0)))?;
            self.control(&id,row.get(1),Control::Pause)?;
        }
        Ok(json!({"revoked":device}))
    }

    pub fn stop_job(&mut self, id: &RunId) -> Result<()> {
        let ws = self.workspace.as_str();
        self.tx.execute(
            "UPDATE clade.jobs SET status='cancelled' WHERE workspace=$1 AND run=$2",
            &[&ws, &id.as_str()],
        )?;
        self.tx.execute("UPDATE clade.executions SET ended='cancelled' WHERE workspace=$1 AND run=$2 AND ended IS NULL",&[&ws,&id.as_str()])?;
        Ok(())
    }

    pub fn control(&mut self, id: &RunId, epoch: i64, action: Control) -> Result<Value> {
        let ws = self.workspace.as_str();
        let Some(r) = self.tx.query_opt(
            "SELECT status,deadline,attempts FROM clade.jobs WHERE workspace=$1 AND run=$2 AND epoch=$3",
            &[&ws, &id.as_str(), &epoch],
        )?
        else {
            return refuse("stale_attempt");
        };
        let mut run = self.load(id)?;
        let status: &str = r.get(0);
        let next = match (status, action) {
            ("queued" | "active", Control::Pause) => "paused",
            ("paused", Control::Resume) | ("active", Control::Takeover) => {
                self.authority(&run)?;
                if epoch >= i64::from(r.get::<_, i32>(2))
                    || sql_number(self.now()?)? >= r.get::<_, i64>(1)
                {
                    return refuse("budget_exhausted");
                }
                "queued"
            }
            ("active" | "paused" | "queued", Control::Cancel) => {
                self.record(&mut run, RoleId::Coordinator, Event::Cancel {})?;
                return Ok(json!({"status":"cancelled","epoch":epoch}));
            }
            _ => return refuse("invalid_transition"),
        };
        if status == "active" {
            self.record(
                &mut run,
                RoleId::Coordinator,
                Event::Release {
                    epoch: number(epoch)?,
                },
            )?;
            self.tx.execute(
                "UPDATE clade.executions SET ended=$4 WHERE workspace=$1 AND run=$2 AND epoch=$3",
                &[&ws, &id.as_str(), &epoch, &next],
            )?;
        }
        self.tx.execute(
            "UPDATE clade.jobs SET status=$3 WHERE workspace=$1 AND run=$2",
            &[&ws, &id.as_str(), &next],
        )?;
        Ok(json!({"status":next,"epoch":epoch}))
    }

    pub(crate) fn available(&mut self, device: &SourceId) -> Result<()> {
        let ws = self.workspace.as_str();
        let now = sql_number(self.now()?)?;
        if self.tx.query_opt("SELECT 1 FROM clade.executions WHERE workspace=$1 AND device=$2 AND ended IS NULL AND deadline>$3 AND progress>$4",
            &[&ws,&device.as_str(),&now,&(now-STALL)])?.is_some(){return refuse("device_busy");}
        if self.tx.query_opt("SELECT 1 FROM clade.work_attempts WHERE workspace=$1 AND device=$2 AND status='leased' AND deadline>$3 AND progress>$4",
            &[&ws,&device.as_str(),&now,&(now-STALL)])?.is_some(){return refuse("device_busy");}
        Ok(())
    }
    fn poll(&mut self, device: &SourceId, cap: &Capability) -> Result<Value> {
        self.available(device)?;
        let ws = self.workspace.as_str();
        let now = sql_number(self.now()?)?;
        let rows=self.tx.query("SELECT j.run,j.epoch,j.deadline,j.expected_head FROM clade.jobs j
            LEFT JOIN clade.executions e USING(workspace,run,epoch)
            WHERE j.workspace=$1 AND j.capability=$2 AND j.deadline>$3 AND j.epoch<j.attempts
            AND (j.status='queued' OR (j.status='active' AND (e.deadline<=$3 OR e.progress<=$4))) ORDER BY queued",
            &[&ws,&json!(cap),&now,&(now-STALL)])?;
        for row in rows {
            let id: RunId = decode(json!(row.get::<_, String>(0)))?;
            let mut run = self.load(&id)?;
            match self.authority(&run) {
                Ok(()) => {}
                Err(Error::Refused(_)) => continue,
                Err(e) => return Err(e),
            }
            let prior: i64 = row.get(1);
            let epoch = prior + 1;
            let end: i64 = row.get(2);
            let now = sql_number(self.now()?)?;
            if now >= end {
                continue;
            }
            let deadline = end.min(now + LEASE);
            if let Phase::Leased { until, .. } = report(&run)?.state {
                self.tx.execute("UPDATE clade.executions SET ended='expired' WHERE workspace=$1 AND run=$2 AND epoch=$3",&[&ws,&id.as_str(),&prior])?;
                if until > now as u64 {
                    self.record(
                        &mut run,
                        RoleId::Coordinator,
                        Event::Release {
                            epoch: number(prior)?,
                        },
                    )?;
                }
            }
            run.executor = device.clone();
            self.record(
                &mut run,
                RoleId::Executor,
                Event::Claim {
                    attempt: AttemptId(number(epoch)?),
                    epoch: number(epoch)?,
                    until: deadline as u64,
                },
            )?;
            let instance = Uuid::new_v4().to_string();
            self.tx.execute(
                "UPDATE clade.jobs SET epoch=$3,status='active' WHERE workspace=$1 AND run=$2",
                &[&ws, &id.as_str(), &epoch],
            )?;
            self.tx.execute("INSERT INTO clade.executions(workspace,run,epoch,device,instance,deadline,progress,details)
                VALUES($1,$2,$3,$4,$5,$6,$7,'{}')",&[&ws,&id.as_str(),&epoch,&device.as_str(),&instance,&deadline,&now])?;
            let design = self.current(&run.log.manifest.design)?.content;
            let plan = self.current(&run.log.manifest.plan)?.content;
            let instruction = format!("Design:\n{}\nPlan:\n{}", design.body(), plan.body());
            let grant = Grant {
                fence: Fence {
                    run: id,
                    epoch,
                    instance: instance.try_into().map_err(|_| Error::CorruptData)?,
                },
                capability: cap.clone(),
                base: run.base,
                head: decode(json!(row.get::<_, String>(3)))?,
                path: run.path,
                instruction,
                remaining_ms: (end - now) as u64,
            };
            return Ok(json!(grant));
        }
        Ok(json!({"idle":true}))
    }

    fn live_lease(&mut self, device: &SourceId, f: &Fence) -> Result<Active> {
        let ws = self.workspace.as_str();
        let Some(row)=self.tx.query_opt("SELECT e.details,j.expected_head,e.deadline,e.progress,j.deadline
            FROM clade.executions e JOIN clade.jobs j USING(workspace,run,epoch)
            WHERE workspace=$1 AND run=$2 AND epoch=$3 AND e.instance=$4 AND device=$5 AND ended IS NULL AND status='active'",
            &[&ws,&f.run.as_str(),&f.epoch,&f.instance.as_str(),&device.as_str()])? else{return refuse("stale_attempt")};
        let run = self.load(&f.run)?;
        self.authority(&run)?;
        let now = sql_number(self.now()?)?;
        let deadline: i64 = row.get(2);
        let progress: i64 = row.get(3);
        let remaining = row.get::<_, i64>(4) - now;
        if now >= deadline || remaining <= 0 || now >= progress + STALL {
            return refuse("lease_expired");
        }
        Ok(Active {
            run,
            details: row.get(0),
            head: decode(json!(row.get::<_, String>(1)))?,
            deadline,
            progress,
            now,
            remaining,
        })
    }

    fn handle(&mut self, device: &SourceId, cap: &Capability, op: Operation) -> Result<Value> {
        let Operation::Update { fence: f, change } = op else {
            if !matches!(op,Operation::Poll{capability} if &capability==cap) {
                return refuse("capability_mismatch");
            }
            return self.poll(device, cap);
        };
        let ws = self.workspace.as_str();
        let mut a = self.live_lease(device, &f)?;
        let epoch = number(f.epoch)?;
        let details = &mut a.details;
        let mut ended = None;
        let mut advance = true;
        match change {
            Change::Recover {} => {
                return Ok(json!({"fence":f,"remaining_ms":a.remaining,"details":details}));
            }
            Change::Heartbeat {} => {
                advance = false;
                let until = a.now + LEASE.min(a.remaining);
                if until >= a.deadline + 1000 {
                    self.record(
                        &mut a.run,
                        RoleId::Executor,
                        Event::Renew {
                            attempt: AttemptId(epoch),
                            epoch,
                            until: until as u64,
                        },
                    )?;
                    a.deadline = until;
                }
            }
            Change::Prepared { tree, head }
                if head == a.head && tree == f.instance && details["tree"].is_null() =>
            {
                details["tree"] = json!(tree);
            }
            Change::Thread { thread }
                if cap.tool == Tool::Codex
                    && details["tree"].is_string()
                    && details["thread"].is_null() =>
            {
                details["thread"] = json!(thread);
            }
            Change::Turn { turn } if details["thread"].is_string() && details["turn"].is_null() => {
                details["turn"] = json!(turn);
            }
            Change::Progress { item } if details["turn"].is_string() => {
                if details["items"].is_null() {
                    details["items"] = json!([]);
                }
                let items = details["items"].as_array_mut().ok_or(Error::CorruptData)?;
                if items.contains(&json!(item)) {
                    advance = false;
                } else if items.len() >= 128 {
                    return refuse("item_budget");
                } else {
                    items.push(json!(item));
                }
            }
            Change::Failed { reason } => {
                details["failure"] = json!(reason);
                self.record(&mut a.run, RoleId::Coordinator, Event::Release { epoch })?;
                ended = Some("paused");
            }
            Change::Submit {
                head,
                digest,
                changed,
                report,
            } => {
                if head != a.head
                    || digest.len() != 64
                    || !oid(&digest)
                    || report.len() > 4096
                    || report.trim().is_empty()
                    || details["tree"].is_null()
                    || (cap.tool == Tool::Codex && details["turn"].is_null())
                    || (cap.mode == Mode::Review && changed)
                {
                    return refuse("invalid_receipt");
                }
                details["receipt"] = json!({"input_head":head,"candidate_sha256":digest,"changed":changed,"report":report});
                // A changed file is only a candidate, never a verified commit.
                let output = if changed {
                    format!("candidate-{digest}")
                        .try_into()
                        .map_err(|_| Error::CorruptData)?
                } else {
                    head
                };
                let design = a.run.log.manifest.design.clone();
                let generation = a.run.log.manifest.generation;
                self.record(
                    &mut a.run,
                    RoleId::Executor,
                    Event::Submit {
                        attempt: AttemptId(epoch),
                        epoch,
                        design,
                        generation,
                        head: output,
                    },
                )?;
                ended = Some("submitted");
            }
            _ => return refuse("invalid_transition"),
        }
        if advance {
            a.progress = a.now;
        }
        self.tx.execute("UPDATE clade.executions SET details=$4,progress=$5,deadline=$6,ended=$7 WHERE workspace=$1 AND run=$2 AND epoch=$3",
            &[&ws,&f.run.as_str(),&f.epoch,&*details,&a.progress,&a.deadline,&ended])?;
        if let Some(status) = ended {
            self.tx.execute(
                "UPDATE clade.jobs SET status=$3 WHERE workspace=$1 AND run=$2",
                &[&ws, &f.run.as_str(), &status],
            )?;
            return Ok(json!({"status":status}));
        }
        Ok(json!({"fence":f,"deadline":a.deadline,"remaining_ms":a.remaining}))
    }
}
