use crate::{Context, Error, Result, Task, decode, model::Content, refuse, sql_number};
use clade_engine::{
    CommitId, Delivery, DocumentId, DocumentRef, Event, EventId, Log, Manifest, Outcome, Phase,
    Report, RoleId, RunId, SCHEMA, SourceId,
    fixed::{Binding, Run},
    replay,
};
use serde_json::{Value, json};
use std::num::NonZeroU64;

pub(crate) fn report(run: &Run) -> Result<Report> {
    replay(&run.log).map_err(|_| Error::CorruptData)
}

impl Context<'_, '_> {
    /// Single-design proofs remain withdrawn even if a conflicting rule moves away.
    pub(crate) fn withdraw_overlaps(
        &mut self,
        design: &DocumentId,
        repository: &clade_engine::RepositoryId,
        paths: &[String],
    ) -> Result<()> {
        let ws = self.workspace.as_str();
        let params: &[&(dyn postgres::types::ToSql + Sync)] =
            &[&ws, &design.as_str(), &repository.as_str()];
        let orders = self.tx.query(
            "SELECT digest,bundle->'paths' FROM clade.work_orders o
            WHERE workspace=$1 AND action='develop' AND bundle#>>'{binding,design,id}'<>$2
            AND bundle->>'repository'=$3 AND NOT EXISTS (SELECT 1 FROM clade.work_withdrawals x
              WHERE x.workspace=o.workspace AND x.digest=o.digest)",
            params,
        )?;
        for row in orders {
            let writes: Vec<String> = decode(row.get(1))?;
            if writes.iter().any(|p| clade_engine::fixed::covers(paths, p)) {
                self.tx.execute("INSERT INTO clade.work_withdrawals(workspace,digest,reason)
                    SELECT workspace,digest,'path_overlap' FROM clade.work_orders WHERE workspace=$1 AND (digest=$2 OR bundle->>'development_digest'=$2)
                    ON CONFLICT DO NOTHING",&[&ws,&row.get::<_,&str>(0)])?;
            }
        }
        let affected=self.tx.query("SELECT snapshot FROM clade.runs
            WHERE workspace=$1 AND design<>$2 AND snapshot#>>'{log,manifest,repository}'=$3 ORDER BY run",params)?;
        for row in affected {
            let mut run: Run = decode(row.get(0))?;
            if clade_engine::fixed::covers(paths, &run.path)
                && !matches!(
                    report(&run)?.state,
                    Phase::Stopped { .. } | Phase::Succeeded { .. }
                )
            {
                self.record(&mut run, RoleId::Coordinator, Event::Cancel {})?;
            }
        }
        let cards = self.tx.query(
            "SELECT DISTINCT ON (plan) plan,serial,bundle#>>'{target,path}'
            FROM clade.cards WHERE workspace=$1 AND bundle#>>'{binding,design,id}'<>$2
            AND bundle->>'repository'=$3 ORDER BY plan,serial DESC",
            params,
        )?;
        for row in cards {
            if clade_engine::fixed::covers(paths, row.get(2)) {
                self.tx.execute(
                    "INSERT INTO clade.withdrawals VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING",
                    &[
                        &ws,
                        &row.get::<_, String>(0),
                        &row.get::<_, i64>(1),
                        &self.request,
                    ],
                )?;
            }
        }
        Ok(())
    }

    pub fn start(
        &mut self,
        run: RunId,
        plan: DocumentRef,
        path: String,
        base: CommitId,
        pr: NonZeroU64,
        executor: SourceId,
    ) -> Result<Value> {
        sql_number(pr.get())?;
        let Content::Plan {
            design, generation, ..
        } = self.current(&plan)?.content
        else {
            return refuse("wrong_document_kind");
        };
        let binding = Binding {
            design,
            plan,
            generation,
        };
        let repository = self.authorized(&binding, &path)?;
        let manifest = Manifest {
            workspace: self.workspace.clone(),
            run,
            definition: 1,
            engine: 1,
            policy: 1,
            design: binding.design,
            generation,
            plan: binding.plan,
            repository,
            pr,
        };
        let run = Run {
            log: Log {
                schema: SCHEMA.into(),
                manifest,
                events: vec![],
            },
            path,
            base,
            executor,
            proof: None,
        };
        let m = &run.log.manifest;
        if self.tx.execute(
            "INSERT INTO clade.runs VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING",
            &[
                &self.workspace.as_str(),
                &m.run.as_str(),
                &m.plan.id.as_str(),
                &sql_number(m.plan.revision.0.get())?,
                &m.design.id.as_str(),
                &sql_number(m.design.revision.0.get())?,
                &json!(run),
            ],
        )? != 1
        {
            return refuse("run_exists");
        }
        self.enqueue(Task::Execute { run: m.run.clone() })?;
        Ok(json!({"manifest":m,"status":"ready"}))
    }

    pub fn load(&mut self, id: &RunId) -> Result<Run> {
        let Some(row) = self.tx.query_opt(
            "SELECT snapshot FROM clade.runs WHERE workspace=$1 AND run=$2",
            &[&self.workspace.as_str(), &id.as_str()],
        )?
        else {
            return refuse("not_found");
        };
        let run: Run = decode(row.get(0))?;
        if run.id() != id || run.log.manifest.workspace != *self.workspace {
            return Err(Error::CorruptData);
        }
        Ok(run)
    }

    pub fn inspect(&mut self, id: &RunId) -> Result<Value> {
        let run = self.load(id)?;
        let report = report(&run)?;
        let binding = run.binding();
        let approval = self.tx.query_one(
            "SELECT CASE WHEN rc.serial IS NULL THEN to_jsonb(a)
                ELSE to_jsonb(a) || jsonb_build_object('reviewer',p.account,'approved_at',v.recorded,
                     'serial',rc.serial,'bundle',c.bundle,'digest',c.digest,'expires',c.expires,
                     'ceremony',v.ceremony) END
             FROM clade.approvals a
             LEFT JOIN clade.run_cards rc ON rc.workspace=a.workspace AND rc.plan=a.plan AND rc.run=$4
             LEFT JOIN clade.cards c ON (c.workspace,c.plan,c.serial)=(rc.workspace,rc.plan,rc.serial)
             LEFT JOIN clade.reviews v ON (v.workspace,v.plan,v.serial)=(c.workspace,c.plan,c.serial)
                  AND v.event#>>'{decision,action}'='approve'
             LEFT JOIN clade.people p ON p.workspace=v.workspace AND p.handle=v.actor
             WHERE a.workspace=$1 AND a.plan=$2 AND a.rev=$3",
            &[
                &self.workspace.as_str(),
                &binding.plan.id.as_str(),
                &sql_number(binding.plan.revision.0.get())?,
                &id.as_str(),
            ],
        )?;
        let current = match self
            .authorized(&binding, &run.path)
            .and_then(|_| self.check_run_card(id, &binding.plan.id))
        {
            Ok(_) => json!({"current":true}),
            Err(Error::Refused(v)) => v,
            Err(e) => return Err(e),
        };
        let verified = matches!(&report.state,Phase::Submitted{head} if run.verified(head));
        Ok(json!({"run":run, "report":report, "binding":current,
            "approval":approval.get::<_,Value>(0),"can_dispatch":verified && current["current"]==true}))
    }

    pub fn reconcile(&mut self, run: RunId) -> Result<Value> {
        let snapshot = self.load(&run)?;
        if snapshot.log.schema == clade_engine::NETWORK_SCHEMA {
            return refuse("use_delivery_check");
        }
        if report(&snapshot)?.pending.is_none() {
            return refuse("not_pending");
        }
        self.enqueue_once(Task::Check { run })?;
        Ok(json!({"queued":"check"}))
    }

    pub fn reclaim(&mut self, run: RunId) -> Result<Value> {
        let snapshot = self.load(&run)?;
        if snapshot.log.schema == clade_engine::NETWORK_SCHEMA {
            return refuse("use_device_control");
        }
        self.check_run_card(&run, &snapshot.log.manifest.plan.id)?;
        self.authorized(&snapshot.binding(), &snapshot.path)?;
        let Phase::Leased { until, .. } = report(&snapshot)?.state else {
            return refuse("invalid_transition");
        };
        if self.now()? < until {
            return refuse("lease_busy");
        }
        self.enqueue_once(Task::Execute { run })?;
        Ok(json!({"queued":"execute"}))
    }

    fn enqueue_once(&mut self, task: Task) -> Result<()> {
        if self
            .tx
            .query_opt(
                "SELECT 1 FROM clade.outbox WHERE workspace=$1 AND task=$2 AND result IS NULL",
                &[&self.workspace.as_str(), &json!(task)],
            )?
            .is_none()
        {
            self.enqueue(task)?;
        }
        Ok(())
    }

    /// Design amendments change the generation; plan replacements withdraw
    /// authority without inventing a new design generation.
    pub fn retire(&mut self, doc: &DocumentId, generation: Option<NonZeroU64>) -> Result<()> {
        let rows = self.tx.query(
            "SELECT snapshot FROM clade.runs WHERE workspace=$1 AND (design=$2 OR plan=$2) ORDER BY run",
            &[&self.workspace.as_str(), &doc.as_str()],
        )?;
        for row in rows {
            let mut run: Run = decode(row.get(0))?;
            if !matches!(
                report(&run)?.state,
                Phase::Succeeded { .. } | Phase::Stopped { .. }
            ) {
                self.record(
                    &mut run,
                    RoleId::Coordinator,
                    generation.map_or(Event::Cancel {}, |generation| Event::Invalidate {
                        generation,
                    }),
                )?;
            }
        }
        Ok(())
    }

    pub fn save(&mut self, run: &Run) -> Result<()> {
        if self.tx.execute(
            "UPDATE clade.runs SET snapshot=$3 WHERE workspace=$1 AND run=$2",
            &[&self.workspace.as_str(), &run.id().as_str(), &json!(run)],
        )? != 1
        {
            return Err(Error::CorruptData);
        }
        Ok(())
    }

    pub fn now(&mut self) -> Result<u64> {
        let row = self.tx.query_one(
            "SELECT floor(extract(epoch FROM clock_timestamp())*1000)::bigint",
            &[],
        )?;
        u64::try_from(row.get::<_, i64>(0)).map_err(|_| Error::CorruptData)
    }

    pub fn record(&mut self, run: &mut Run, role: RoleId, event: Event) -> Result<Report> {
        let source = match role {
            RoleId::Executor => run.executor.as_str(),
            RoleId::Provider if run.log.schema == clade_engine::NETWORK_SCHEMA => "github",
            RoleId::Provider => "simulated-provider",
            RoleId::Coordinator => "controller",
        };
        let expected_seq = report(run)?.seq;
        let key = if run.log.schema == clade_engine::NETWORK_SCHEMA {
            format!(
                "net-{expected_seq}-{}",
                crate::knowledge::hash(self.request.as_bytes())
            )
        } else {
            self.request.to_owned()
        };
        let id: EventId = key.try_into().map_err(|_| Error::CorruptData)?;
        let at = self.now()?;
        let delivery = Delivery {
            at,
            source: source
                .to_owned()
                .try_into()
                .map_err(|_| Error::CorruptData)?,
            id,
            role,
            expected_seq,
            event,
        };
        run.log.events.push(delivery);
        let next = report(run)?;
        match next.decisions.last().map(|d| d.outcome) {
            Some(Outcome::Accepted) => {
                self.save(run)?;
                if run.log.schema == clade_engine::NETWORK_SCHEMA
                    && matches!(next.state, Phase::Stopped { .. })
                {
                    self.stop_job(run.id())?;
                }
                Ok(next)
            }
            Some(Outcome::Rejected(reason)) => Err(Error::Refused(json!({"error":reason}))),
            _ => Err(Error::CorruptData),
        }
    }
}
