//! A dispatch marker commits before provider I/O. Neither a retry nor a
//! reconciler holding an existing marker can ever issue another PUT.
mod provider;
mod release;
use crate::{
    Context, Error, Result, Store, audit, decode, has_holds, knowledge::hash, lock_gate,
    model::Content, refuse, runs::report, sql_number,
};
use clade_engine::{
    Event, EventId, Phase, RoleId, RunId, Target,
    delivery::{MergeContract, Operation, Receipt},
    device::oid,
    fixed::Run,
};
use provider::{Policy, Remote};
pub use release::Vote;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Merge {
        run: RunId,
        delivery: EventId,
    },
    Stage {
        run: RunId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_of: Option<EventId>,
    },
    Deploy {
        intent: EventId,
        artifact: String,
        environment: EventId,
    },
    Check {
        intent: EventId,
    },
}

fn failure(code: &str) -> Error {
    Error::Refused(json!({"error":code}))
}
fn require(ok: bool, code: &str) -> Result<()> {
    if ok { Ok(()) } else { refuse(code) }
}
fn digest(value: &Value) -> String {
    hash(value.to_string().as_bytes())
}
fn new_id() -> Result<EventId> {
    decode(json!(Uuid::new_v4().to_string()))
}

#[derive(Serialize, Deserialize)]
struct Intent {
    id: EventId,
    run: RunId,
    action: String,
    contract: MergeContract,
    evidence: Value,
    operation: Option<Operation>,
    retry_of: Option<EventId>,
    comparison: Option<Value>,
}
impl Intent {
    fn target(&self) -> Result<Target> {
        Ok(Target {
            action: decode(json!(self.id))?,
            repository: self.contract.repository.clone(),
            pr: self
                .contract
                .number
                .try_into()
                .map_err(|_| Error::CorruptData)?,
            head: self.contract.head.clone(),
        })
    }
    fn operation(&self) -> Result<&Operation> {
        self.operation.as_ref().ok_or(Error::CorruptData)
    }
}

enum Observation {
    NotApplied,
    Merge(String),
    Deployment(Box<Receipt>),
}

impl Store {
    fn delivery_tx<T>(
        &mut self,
        policy: &Policy,
        event: &Value,
        work: impl FnOnce(&mut Context<'_, '_>) -> Result<T>,
    ) -> Result<T> {
        if self.simulation {
            return Err(Error::ProfileMismatch);
        }
        let mut tx = Self::transaction(&mut self.client)?;
        let ws = self.workspace.as_str();
        let check_only = event["delivery"]["op"] == "check" || event["sent"] == false;
        lock_gate(&mut tx, ws, false, check_only)?;
        if has_holds(&mut tx, ws)? {
            return Err(Error::Unauthorized);
        }
        if policy.lab_port.is_some() {
            let data: String = tx.query_one("SHOW data_directory", &[])?.get(0);
            if !data.starts_with("/var/lib/postgresql/data/clade-pg-")
                || data != crate::setting("CLADE_M1_TEST_DATA")?
            {
                return Err(Error::ProfileMismatch);
            }
        }
        if event.get("github").is_some() {
            tx.execute(
                "INSERT INTO clade.delivery_policy VALUES ($1,$2,$3) ON CONFLICT DO NOTHING",
                &[&ws, &json!(policy), &policy.repository_id],
            )?;
        }
        require(
            tx.query_opt(
                "SELECT 1 FROM clade.delivery_policy WHERE workspace=$1 AND policy=$2",
                &[&ws, &json!(policy)],
            )?
            .is_some(),
            "delivery_policy_mismatch",
        )?;
        let request = Uuid::new_v4().to_string();
        tx.batch_execute("SAVEPOINT delivery")?;
        let result = work(&mut Context {
            tx: &mut tx,
            workspace: &self.workspace,
            request: &request,
        });
        if let Err(Error::Refused(reason)) = &result {
            tx.batch_execute("ROLLBACK TO SAVEPOINT delivery")?;
            audit(&mut tx, ws, &request, event, reason)?;
        } else if result.is_err() {
            return result;
        }
        tx.commit()?;
        result
    }

    pub fn github(&mut self, delivery: &str, signature: &str, body: &[u8]) -> Result<Value> {
        let id = Uuid::parse_str(delivery)
            .map_err(|_| failure("invalid_delivery"))?
            .to_string();
        if let Some(result) = self.publication_hook(&id, signature, body)? {
            return Ok(result);
        }
        let policy = Policy::load(self.workspace.as_str())?;
        let (pr, head) = policy.webhook(signature, body)?;
        let fingerprint = hash(body);
        let event = json!({"github":id,"sha256":fingerprint});
        self.delivery_tx(&policy, &event, |ctx| {
            let ws = ctx.workspace.as_str();
            let result = json!({"delivery":id,"pr":pr,"head":head});
            if let Some(row) = ctx.tx.query_opt(
                "SELECT payload_sha256 FROM clade.github_deliveries WHERE workspace=$1 AND
                 delivery=$2",
                &[&ws, &id],
            )? {
                require(row.get::<_, &str>(0) == fingerprint, "delivery_conflict")?;
            } else {
                ctx.tx.execute(
                    "INSERT INTO clade.github_deliveries(workspace,delivery,pr,head,payload_sha256)
                     VALUES ($1,$2,$3,$4,$5)",
                    &[&ws, &id, &pr, &head, &fingerprint],
                )?;
                audit(ctx.tx, ws, ctx.request, &event, &result)?;
            }
            Ok(result)
        })
    }

    pub fn deliver(&mut self, command: Command) -> Result<Value> {
        let policy = Policy::load(self.workspace.as_str())?;
        if crate::contains_nul(&json!(command)) {
            return refuse("invalid_input");
        }
        let event = json!({"delivery":command});
        let send = !matches!(command, Command::Check { .. });
        let (intent, remote) = match command {
            Command::Merge { run, delivery } => {
                let c = self.delivery_tx(&policy, &event, |ctx| {
                    ctx.candidate(&run, &delivery, &policy)
                })?;
                let remote = Remote::new(&policy, true)?;
                let proof = remote.verify(&c);
                let intent = self.delivery_tx(&policy, &event, |ctx| {
                    let fact = proof?;
                    require(
                        ctx.candidate(&run, &delivery, &policy)? == c,
                        "stale_binding",
                    )?;
                    let mut snapshot = ctx.load(&run)?;
                    let evidence = json!({
                        "delivery":delivery,"github":fact,"manifest":snapshot.log.manifest
                    });
                    let intent = Intent {
                        id: new_id()?,
                        run,
                        action: "merge".into(),
                        contract: c,
                        evidence,
                        operation: None,
                        retry_of: None,
                        comparison: None,
                    };
                    ctx.insert_intent(&intent)?;
                    ctx.record(
                        &mut snapshot,
                        RoleId::Coordinator,
                        Event::MergeRequested {
                            target: intent.target()?,
                        },
                    )?;
                    ctx.mark(&intent)?;
                    Ok(intent)
                })?;
                (intent, remote)
            }
            Command::Stage { run, retry_of } => {
                let (commit, c) = self.delivery_tx(&policy, &event, |ctx| ctx.merged(&run))?;
                let remote = Remote::new(&policy, false)?;
                let preview = remote.preview(&commit).and_then(|p| {
                    require(
                        p.changes.len() <= 64
                            && p.changes
                                .iter()
                                .all(|v| v.len() <= 64 && !v.chars().any(char::is_control))
                            && p.artifact.len() <= 128
                            && p.commit.len() <= 128
                            && p.file_sha256.len() <= 128
                            && p.suite.len() <= 64
                            && !crate::contains_nul(&json!(p)),
                        "invalid_build",
                    )?;
                    Ok(p)
                });
                let main = Remote::new(&policy, true)?.main_at(&commit);
                let mut trace = event;
                if let Ok(p) = &preview {
                    trace["preview"] =
                        json!({"commit":commit,"log":p.log,"changes":p.changes,"exit":p.exit});
                }
                trace["recovery"] = json!("Review build and infrastructure changes before staging");
                let intent = self.delivery_tx(&policy, &trace, |ctx| {
                    let preview = preview?;
                    main?;
                    preview.validate(&c, &commit).map_err(failure)?;
                    require(
                        ctx.merged(&run)? == (commit.clone(), c.clone()),
                        "stale_binding",
                    )?;
                    if let Some(prior) = &retry_of {
                        // Includes the initial attempt. Run counts are serialised by the workspace lock.
                        let attempts: i64 = ctx
                            .tx
                            .query_one(
                                "SELECT count(*) FROM clade.delivery_intents
                             WHERE workspace=$1 AND run=$2 AND action='stage'",
                                &[&ctx.workspace.as_str(), &run.as_str()],
                            )?
                            .get(0);
                        require(attempts < 3, "stage_budget_exhausted")?;
                        let failed = ctx.intent(prior)?;
                        require(
                            failed.action == "stage"
                                && failed.run == run
                                && failed.contract == c
                                && failed.operation()?.artifact == preview.artifact,
                            "target_mismatch",
                        )?;
                        require(ctx.tx.query_opt(
                            "SELECT 1 FROM clade.delivery_receipts WHERE workspace=$1 AND intent=$2
                             AND NOT accepted AND result->>'error' IN
                             ('smoke_failed','acceptance_failed','not_applied')",
                            &[&ctx.workspace.as_str(),&prior.as_str()],
                        )?.is_some(),"retry_not_allowed")?;
                    }
                    let mut intent = ctx.deployment(run, c, "stage", json!(preview))?;
                    intent.retry_of = retry_of;
                    ctx.insert_intent(&intent)?;
                    ctx.mark(&intent)?;
                    Ok(intent)
                })?;
                (intent, remote)
            }
            Command::Deploy {
                intent,
                artifact,
                environment,
            } => {
                let remote = Remote::new(&policy, false)?;
                let entry = self.delivery_tx(&policy, &event, |ctx| {
                    let entry = ctx.intent(&intent)?;
                    require(
                        matches!(entry.action.as_str(), "promote" | "rollback"),
                        "invalid_transition",
                    )?;
                    let op = entry.operation()?;
                    require(
                        op.artifact == artifact && op.environment == environment.as_str(),
                        "target_mismatch",
                    )?;
                    ctx.check_release(&entry, release::Gate::Send)?;
                    Ok(entry)
                })?;
                let main = if entry.action == "promote" {
                    Remote::new(&policy, true)?.main_at(&entry.operation()?.commit)
                } else {
                    Ok(())
                };
                self.delivery_tx(&policy, &event, |ctx| {
                    main?;
                    ctx.check_release(&entry, release::Gate::Send)?;
                    ctx.mark(&entry)
                })?;
                (entry, remote)
            }
            Command::Check { intent } => {
                let entry = self.delivery_tx(&policy, &event, |ctx| {
                    let entry = ctx.intent(&intent)?;
                    require(ctx.pending(&entry)?, "not_pending")?;
                    Ok(entry)
                })?;
                let remote = Remote::new(&policy, entry.action == "merge")?;
                (entry, remote)
            }
        };
        let observation = if intent.action == "merge" {
            let c = &intent.contract;
            let key = intent.id.as_str();
            (|| {
                let response = send.then(|| remote.merge(c, key)).transpose()?;
                let sha = remote.confirm(c, key)?;
                require(response.is_none_or(|r| r == sha), "target_mismatch")?;
                Ok(Observation::Merge(sha))
            })()
        } else {
            remote.deploy(intent.operation()?, send)
        };
        self.delivery_tx(&policy, &json!({"intent":intent.id,"sent":send}), |ctx| {
            ctx.finish_delivery(&intent, observation, send)
        })
    }
}

impl Context<'_, '_> {
    fn candidate(
        &mut self,
        id: &RunId,
        delivery: &EventId,
        policy: &Policy,
    ) -> Result<MergeContract> {
        let run = self.load(id)?;
        self.authority(&run)?;
        let Phase::Submitted { head } = report(&run)?.state else {
            return refuse("not_submitted");
        };
        require(oid(head.as_str()), "uncommitted_candidate")?;
        let m = &run.log.manifest;
        require(m.repository == policy.repository, "repository_mismatch")?;
        let row = self
            .tx
            .query_opt(
                "SELECT c.digest, e.details#>>'{receipt,candidate_sha256}'
             FROM clade.jobs j JOIN clade.executions e USING(workspace,run,epoch)
             JOIN clade.devices d USING(workspace,device) JOIN clade.run_cards rc
             USING(workspace,run)
             JOIN clade.cards c USING(workspace,plan,serial)
             JOIN clade.github_deliveries g USING(workspace)
             WHERE j.workspace=$1 AND j.run=$2 AND g.delivery=$3 AND g.pr=$4 AND g.head=$5
             AND j.status='submitted' AND j.expected_head=$5 AND e.ended='submitted' AND NOT
             d.revoked
             AND c.bundle#>>'{target,environment}'='preview' AND
             e.details#>'{receipt,changed}'='false'::jsonb",
                &[
                    &self.workspace.as_str(),
                    &id.as_str(),
                    &delivery.as_str(),
                    &sql_number(m.pr.get())?,
                    &head.as_str(),
                ],
            )?
            .ok_or_else(|| failure("target_mismatch"))?;
        let Content::Design { draft, .. } = self.current(&m.design)?.content else {
            return Err(Error::CorruptData);
        };
        Ok(crate::legacy::contract(
            run,
            head,
            policy.name(),
            policy.repository_id,
            row.get(1),
            row.get(0),
            draft,
        ))
    }

    fn current_delivery(&mut self, run: &Run) -> Result<()> {
        self.authority(run)?;
        require(
            self.tx
                .query_opt(
                    "SELECT 1 FROM clade.jobs j JOIN clade.executions USING(workspace,run,epoch)
             JOIN clade.devices USING(workspace,device) WHERE workspace=$1 AND run=$2 AND
             status='submitted' AND NOT revoked",
                    &[&self.workspace.as_str(), &run.id().as_str()],
                )?
                .is_some(),
            "stale_binding",
        )
    }

    fn merged(&mut self, id: &RunId) -> Result<(String, MergeContract)> {
        self.release_source(id, false)
    }

    fn release_source(&mut self, id: &RunId, rollback: bool) -> Result<(String, MergeContract)> {
        let run = self.load(id)?;
        if rollback {
            // A new rollback signature authorises an already delivered artifact,
            // not a new development action under its expired/superseded card.
            let m = &run.log.manifest;
            let design = self.current(&m.design)?;
            let rules = self.rules(&m.repository, &run.path)?;
            require(
                design.generation == m.generation
                    && rules.len() == 1
                    && rules[0].document == m.design
                    && !rules[0].suspended,
                "stale_binding",
            )?;
            require(self.tx.query_opt(
                "SELECT 1 FROM clade.run_cards rc JOIN clade.cards c USING(workspace,plan,serial)
                 JOIN clade.workspaces w USING(workspace) LEFT JOIN clade.withdrawals x
                 USING(workspace,plan,serial)
                 WHERE rc.workspace=$1 AND rc.run=$2 AND c.access_epoch=w.access_epoch AND x.serial
                 IS NULL",
                &[&self.workspace.as_str(),&id.as_str()],
            )?.is_some(),"stale_binding")?;
        } else {
            self.current_delivery(&run)?;
        }
        let Phase::Succeeded { commit } = report(&run)?.state else {
            return refuse("merge_required");
        };
        let row = self
            .tx
            .query_opt(
                "SELECT bundle->'contract' FROM clade.delivery_intents JOIN clade.delivery_receipts
             USING(workspace,intent)
             WHERE workspace=$1 AND run=$2 AND action='merge' AND accepted AND
             result->>'commit'=$3",
                &[&self.workspace.as_str(), &id.as_str(), &commit.as_str()],
            )?
            .ok_or_else(|| failure("merge_required"))?;
        Ok((commit.as_str().into(), decode(row.get(0))?))
    }

    fn insert_intent(&mut self, i: &Intent) -> Result<String> {
        let bundle = json!(i);
        let sum = digest(&bundle);
        require(
            self.tx.execute(
                "INSERT INTO clade.delivery_intents(workspace,intent,run,action,bundle,digest)
                VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT DO NOTHING",
                &[
                    &self.workspace.as_str(),
                    &i.id.as_str(),
                    &i.run.as_str(),
                    &i.action,
                    &bundle,
                    &sum,
                ],
            )? == 1,
            "action_conflict",
        )?;
        Ok(sum)
    }
    fn intent(&mut self, id: &EventId) -> Result<Intent> {
        let row = self
            .tx
            .query_opt(
                "SELECT bundle,digest FROM clade.delivery_intents WHERE workspace=$1 AND intent=$2",
                &[&self.workspace.as_str(), &id.as_str()],
            )?
            .ok_or_else(|| failure("not_found"))?;
        let v: Value = row.get(0);
        if digest(&v) != row.get::<_, &str>(1) {
            return Err(Error::CorruptData);
        }
        decode(v)
    }
    pub(crate) fn pending_list(&mut self, after: Option<EventId>) -> Result<Value> {
        let rows = self.tx.query(
            "SELECT intent,run,action,reference FROM (
               SELECT intent,run,action,NULL::text AS reference FROM clade.delivery_dispatches d JOIN clade.delivery_intents USING(workspace,intent)
               LEFT JOIN clade.delivery_receipts r USING(workspace,intent) WHERE workspace=$1 AND r.intent IS NULL
               UNION ALL SELECT i.intent,i.request->>'order',i.action,i.reference FROM clade.publication_intents i
               LEFT JOIN clade.publication_receipts r USING(workspace,intent) WHERE workspace=$1 AND r.intent IS NULL
               UNION ALL SELECT intent,work_order,action,reference FROM clade.open_shipments WHERE workspace=$1 AND action<>'merge'
               UNION ALL SELECT p.intent,w.work_order,'merge',p.reference FROM clade.permit_status p
               JOIN clade.work_orders w ON w.workspace=p.workspace AND w.digest=p.approval
               WHERE p.workspace=$1 AND p.intent IS NOT NULL AND (p.state='possibly_sent' OR p.frozen)
             ) active WHERE intent>$2 ORDER BY intent LIMIT 101",
            &[
                &self.workspace.as_str(),
                &after.as_ref().map_or("", EventId::as_str),
            ],
        )?;
        let items = rows
            .iter()
            .take(100)
            .map(|r| {
                let mut entry=json!({"intent":r.get::<_,&str>(0),"run":r.get::<_,&str>(1),"action":r.get::<_,&str>(2)});
                if let Some(reference)=r.get::<_,Option<&str>>(3){entry["reference"]=json!(reference);}
                entry
            })
            .collect::<Vec<_>>();
        let mut result = json!({"items":items,"more":rows.len()>100});
        if let Some(row) = self.tx.query_opt(
            "SELECT reason FROM clade.merge_quarantine WHERE workspace=$1",
            &[&self.workspace.as_str()],
        )? {
            result["merge_quarantine"] = json!(row.get::<_, &str>(0));
        }
        Ok(result)
    }

    fn pending(&mut self, i: &Intent) -> Result<bool> {
        Ok(self
            .tx
            .query_opt(
                "SELECT 1 FROM clade.delivery_dispatches d LEFT JOIN clade.delivery_receipts r
             USING(workspace,intent)
             WHERE workspace=$1 AND intent=$2 AND r.intent IS NULL",
                &[&self.workspace.as_str(), &i.id.as_str()],
            )?
            .is_some())
    }
    fn environment_clear(&mut self, environment: &str) -> Result<()> {
        let pending = self.tx.query_opt(
            "SELECT 1 FROM clade.delivery_dispatches d
             JOIN clade.delivery_intents i USING(workspace,intent)
             LEFT JOIN clade.delivery_receipts r USING(workspace,intent)
             WHERE workspace=$1 AND i.bundle#>>'{operation,environment}'=$2
             AND r.intent IS NULL LIMIT 1",
            &[&self.workspace.as_str(), &environment],
        )?;
        require(pending.is_none(), "environment_pending")
    }

    fn mark(&mut self, i: &Intent) -> Result<()> {
        let ws = self.workspace.as_str();
        if let Some(op) = &i.operation {
            self.environment_clear(&op.environment)?;
        }
        require(
            self.tx.execute(
                "INSERT INTO clade.delivery_dispatches(workspace,intent) VALUES($1,$2) ON CONFLICT
             DO NOTHING",
                &[&ws, &i.id.as_str()],
            )? == 1,
            "already_dispatched",
        )?;
        audit(
            self.tx,
            ws,
            self.request,
            &json!({"run":i.run,"action":i.action}),
            &json!({"possibly_sent":i.id}),
        )
    }

    fn finish_delivery(
        &mut self,
        i: &Intent,
        observation: Result<Observation>,
        send: bool,
    ) -> Result<Value> {
        let ws = self.workspace.as_str();
        let id = i.id.as_str();
        let event = json!({"intent":id,"run":i.run,"action":i.action,"reconciliation":!send});
        if !self.pending(i)? {
            return refuse("not_pending");
        }
        let mut run = self.load(&i.run)?;
        let observed = match observation {
            Ok(value) => value,
            Err(Error::Refused(reason)) => {
                if i.action == "merge" && matches!(report(&run)?.state, Phase::Merging { .. }) {
                    self.record(
                        &mut run,
                        RoleId::Provider,
                        Event::ResponseLost {
                            target: i.target()?,
                        },
                    )?;
                }
                let result = json!({"error":"outcome_unknown","cause":reason["error"],"intent":id,"recovery":"check_only"});
                audit(self.tx, ws, self.request, &event, &result)?;
                return Ok(result);
            }
            Err(e) => return Err(e),
        };
        let authority = if i.action == "rollback" {
            self.release_source(&i.run, true).map(|_| ())
        } else {
            self.current_delivery(&run)
        };
        let valid = match authority {
            Ok(()) => true,
            Err(Error::Refused(_)) => false,
            Err(e) => return Err(e),
        };
        let mut result = json!({"intent":id,"action":i.action});
        if !valid {
            result["error"] = json!("stale_binding");
        }
        match observed {
            Observation::NotApplied => {
                result["error"] = json!("not_applied");
                result["reason"] = json!("precondition_failed");
            }
            Observation::Merge(commit) => {
                if !valid && !matches!(report(&run)?.state, Phase::Stopped { .. }) {
                    self.record(&mut run, RoleId::Coordinator, Event::Cancel {})?;
                }
                result["commit"] = json!(commit);
                self.record(
                    &mut run,
                    RoleId::Provider,
                    Event::Confirmed {
                        target: i.target()?,
                        commit: decode(json!(commit))?,
                    },
                )?;
            }
            Observation::Deployment(receipt) => {
                let op = i.operation()?;
                let sent: i64 = self
                    .tx
                    .query_one(
                        "SELECT floor(extract(epoch FROM sent_at)*1000)::bigint
                     FROM clade.delivery_dispatches WHERE workspace=$1 AND intent=$2",
                        &[&ws, &id],
                    )?
                    .get(0);
                let verdict =
                    if receipt.applied_ms < sent as u64 || receipt.applied_ms > self.now()? {
                        Err("target_mismatch")
                    } else {
                        receipt.validate(op)
                    };
                if let Err(code) = verdict {
                    if code == "target_mismatch" {
                        // This may be another operation. Never change the local
                        // environment pointer until the intended one is proven.
                        let conflict = json!({"error":code,"intent":id,"observed_sha256":digest(&json!(receipt)),"recovery":"check_only"});
                        audit(self.tx, ws, self.request, &event, &conflict)?;
                        return Ok(conflict);
                    }
                    result["error"] = json!(code);
                }
                if valid && i.action != "stage" {
                    match self.check_release(i, release::Gate::Receipt) {
                        Err(Error::Refused(reason)) => result["error"] = reason["error"].clone(),
                        Err(e) => return Err(e),
                        Ok(()) => (),
                    }
                }
                result["receipt"] = json!(receipt);
            }
        }
        let accepted = result.get("error").is_none();
        if !accepted {
            result["recovery"] = json!(
                "Hold subsequent releases; inspect the recorded effect and logs before a new approval"
            );
        }
        self.tx.execute(
            "INSERT INTO clade.delivery_receipts(workspace,intent,result,accepted)
             VALUES($1,$2,$3,$4)",
            &[&ws, &id, &result, &accepted],
        )?;
        if let Some(op) = &i.operation
            && result["error"] != "not_applied"
        {
            // Even failed smoke or a concurrent amendment cannot undo an install.
            require(
                self.deployed(&op.environment)? == op.previous,
                "deployment_changed",
            )?;
            self.tx.execute(
                "INSERT INTO clade.deployment_state VALUES ($1,$2,$3) ON
                 CONFLICT(workspace,environment) DO UPDATE SET intent=excluded.intent",
                &[&ws, &op.environment, &id],
            )?;
            if i.action == "stage" && accepted {
                let appendix = json!({"manifest":run.log.manifest,"path":run.path,"contract":i.contract,
                    "commit":op.commit,"artifact":op.artifact,"stage":op.intent,"preview":i.evidence,"acceptance":result["receipt"],
                    "actual":crate::legacy::inferred_actual(&i.contract)});
                self.tx.execute(
                    "INSERT INTO clade.as_built VALUES($1,$2,$3,$4)",
                    &[&ws, &i.run.as_str(), &id, &appendix],
                )?;
            }
        }
        audit(self.tx, ws, self.request, &event, &result)?;
        Ok(result)
    }

    pub(crate) fn delivery_status(&mut self, run: &RunId) -> Result<Value> {
        let ws = self.workspace.as_str();
        let snapshot = self.load(run)?;
        let current = match self.current_delivery(&snapshot) {
            Ok(()) => true,
            Err(Error::Refused(_)) => false,
            Err(e) => return Err(e),
        };
        let items = self.tx.query(
            "SELECT i.bundle,i.digest,d.sent_at IS NOT NULL,r.result,r.accepted,
                    p.approved,u.account,p.ceremony
             FROM clade.delivery_intents i LEFT JOIN clade.delivery_dispatches d
             USING(workspace,intent)
             LEFT JOIN clade.delivery_receipts r USING(workspace,intent)
             LEFT JOIN clade.production_approvals p USING(workspace,intent)
             LEFT JOIN clade.people u ON u.workspace=i.workspace AND u.handle=p.actor
             WHERE i.workspace=$1 AND i.run=$2 ORDER BY i.created_at,i.intent",
            &[&ws, &run.as_str()],
        )?;
        let intents = items
            .iter()
            .map(|row| {
                let accepted: Option<bool> = row.get(4);
                json!({
                    "bundle":row.get::<_,Value>(0), "digest":row.get::<_,String>(1),
                    "pending":row.get::<_,bool>(2) && accepted.is_none(),
                    "result":row.get::<_,Option<Value>>(3), "accepted":accepted,
                    "approved":row.get::<_,Option<bool>>(5), "actor":row.get::<_,Option<String>>(6),
                    "ceremony":row.get::<_,Option<String>>(7)
                })
            })
            .collect::<Vec<_>>();
        let appendix = self
            .tx
            .query_opt(
                "SELECT appendix FROM clade.as_built WHERE workspace=$1 AND run=$2",
                &[&ws, &run.as_str()],
            )?
            .map(|r| r.get::<_, Value>(0));
        Ok(
            json!({"run":run,"current":current,"intents":intents,"appendix":appendix,"production":self.deployed("production")?}),
        )
    }

    pub(crate) fn appendices(
        &mut self,
        repository: &clade_engine::RepositoryId,
        path: &str,
    ) -> Result<Vec<Value>> {
        let rows = self.tx.query(
            "SELECT a.appendix FROM clade.as_built a JOIN clade.runs r USING(workspace,run)
             JOIN clade.documents d ON d.workspace=r.workspace AND d.doc=r.design
             JOIN clade.documents p ON p.workspace=r.workspace AND p.doc=r.plan
             WHERE a.workspace=$1 AND a.appendix#>>'{manifest,repository}'=$2 AND
             a.appendix->>'path'=$3
             AND d.head=d.effective AND d.head=r.design_rev AND p.head=p.effective AND
             p.head=r.plan_rev
             ORDER BY a.run",
            &[&self.workspace.as_str(), &repository.as_str(), &path],
        )?;
        let mut items: Vec<Value> = rows.iter().map(|r| r.get(0)).collect();
        items.extend(self.shipment_notes(repository, path, None)?);
        Ok(items)
    }
    pub(crate) fn shipment_notes(
        &mut self,
        repository: &clade_engine::RepositoryId,
        path: &str,
        order: Option<&str>,
    ) -> Result<Vec<Value>> {
        let rows=self.tx.query("SELECT n.appendix,n.digest FROM clade.shipment_notes n
            JOIN clade.documents d ON d.workspace=n.workspace AND d.doc=n.appendix#>>'{subject,binding,design,id}'
            JOIN clade.documents p ON p.workspace=n.workspace AND p.doc=n.appendix#>>'{subject,binding,plan,id}'
            JOIN clade.workspaces w ON w.workspace=n.workspace
            WHERE n.workspace=$1 AND n.repository=$2 AND $3=ANY(n.paths) AND ($4::text IS NULL OR n.appendix->>'order'=$4)
            AND d.head=d.effective AND d.head=(n.appendix#>>'{subject,binding,design,revision}')::bigint
            AND p.head=p.effective AND p.head=(n.appendix#>>'{subject,binding,plan,revision}')::bigint
            AND w.access_epoch=(n.appendix#>>'{subject,access_epoch}')::bigint
            AND NOT EXISTS(SELECT FROM clade.shipment_events e WHERE e.workspace=n.workspace AND e.reference=n.reference AND reason<>'admitted')
            AND NOT EXISTS(SELECT FROM clade.repository_holds h WHERE h.workspace=n.workspace AND h.repository=n.repository)
            AND NOT EXISTS(SELECT FROM clade.project_registry z WHERE z.workspace=n.workspace AND z.repo_id=n.appendix->>'repo_id' AND z.rev>(n.appendix#>>'{subject,policy_rev}')::bigint)
            AND NOT EXISTS(SELECT FROM clade.work_authorities a WHERE a.workspace=n.workspace AND a.repo_id=n.appendix->>'repo_id' AND a.rev>(n.appendix->>'authority_rev')::bigint)
            AND NOT EXISTS(SELECT FROM clade.work_reviews r JOIN clade.people u USING(workspace,account) WHERE r.workspace=n.workspace
            AND r.digest IN(n.appendix->>'submission',n.appendix->>'development',n.appendix->>'merge_approval',n.appendix->>'qualification') AND (u.revoked OR u.passkey IS NULL OR u.duty<>r.event->>'role'))
            ORDER BY n.reference",&[&self.workspace.as_str(),&repository.as_str(),&path,&order])?;
        rows.iter()
            .map(|row| {
                let note: Value = row.get(0);
                if clade_engine::project::service::digest("as_built", &note)
                    .map_err(|_| Error::CorruptData)?
                    != row.get::<_, &str>(1)
                {
                    return Err(Error::CorruptData);
                }
                Ok(note)
            })
            .collect()
    }
}
