//! Compiled only with `simulation`. Jobs are local and bounded; the simulated
//! remote uses a separate commit after the dispatch transaction has ended.
use crate::{Context, Error, Result, Task, model::Content, refuse, runs::report, sql_number};
use clade_engine::{
    AttemptId, CommitId, Event, Phase, RoleId, RunId, Target,
    fixed::{Binding, Evidence, Run, Scope},
};
use postgres::Client;
use serde_json::{Value, json};
use std::num::NonZeroU64;

fn export(scope: &Scope) -> String {
    // Two pages, one filtered-out row, private notes never part of the CSV.
    let rows = [
        (1, true, "alpha", "open", "private"),
        (1, false, "hidden", "done", "private"),
        (2, true, "beta", "open", "private"),
    ];
    let mut csv = String::from("title,status\n");
    for (page, included, title, status, _) in rows {
        if included && (page == 1 || *scope == Scope::AllFiltered) {
            csv.push_str(&format!("{title},{status}\n"));
        }
    }
    csv
}

fn check_output(scope: &Scope, csv: &str) -> (bool, bool) {
    let expected = match scope {
        Scope::CurrentPage => "title,status\nalpha,open\n",
        Scope::AllFiltered => "title,status\nalpha,open\nbeta,open\n",
    };
    let private_excluded = csv.lines().next() == Some("title,status")
        && csv.lines().all(|line| line.split(',').count() == 2)
        && !csv.contains("private");
    (csv == expected, private_excluded)
}

impl Context<'_, '_> {
    pub fn process(&mut self, task: Task, job: i64, send: &mut Option<Target>) -> Result<Value> {
        match task {
            Task::Review { binding } => self.review(binding),
            Task::Execute { run } => self.execute(run, job),
            Task::Submit {
                run,
                head,
                owner,
                attempt,
                epoch,
                binding,
            } => {
                let mut snapshot = self.live(&run)?;
                if owner != snapshot.executor {
                    return refuse("stale_attempt");
                }
                if binding != snapshot.binding() {
                    return refuse("stale_binding");
                }
                let receipt = Event::Submit {
                    attempt,
                    epoch,
                    design: binding.design,
                    generation: binding.generation,
                    head: head.clone(),
                };
                let next = self.record(&mut snapshot, RoleId::Executor, receipt)?;
                let Content::Design { draft, .. } =
                    self.current(&snapshot.log.manifest.design)?.content
                else {
                    return Err(Error::CorruptData);
                };
                self.enqueue(Task::Verify {
                    run,
                    head,
                    csv: export(&draft.scope),
                })?;
                Ok(json!({"submission":next.state}))
            }
            Task::Verify { run, head, csv } => self.verify(run, head, csv),
            Task::Dispatch { run } => self.dispatch(run, send),
            Task::Lost { run } => self.lost(run),
            Task::Check { run } => self.check(run),
        }
    }

    fn review(&mut self, b: Binding) -> Result<Value> {
        let design = self.current(&b.design)?;
        let plan = self.current(&b.plan)?;
        let Content::Plan {
            design: expected,
            generation,
            ..
        } = plan.content
        else {
            return Err(Error::CorruptData);
        };
        if design.generation != b.generation || b.design != expected || b.generation != generation {
            return refuse("stale_binding");
        }
        let ws = self.workspace.as_str();
        let Content::Design {
            draft, repository, ..
        } = design.content
        else {
            return Err(Error::CorruptData);
        };
        self.tx.execute(
            "INSERT INTO clade.approvals(workspace,plan,rev,design,design_rev,generation,reviewer)
            VALUES($1,$2,$3,$4,$5,$6,'simulated-reviewer-v1')",
            &[
                &ws,
                &b.plan.id.as_str(),
                &sql_number(b.plan.revision.0.get())?,
                &b.design.id.as_str(),
                &sql_number(b.design.revision.0.get())?,
                &sql_number(b.generation.get())?,
            ],
        )?;
        for doc in [&b.design, &b.plan] {
            if self.tx.execute("UPDATE clade.documents SET effective=head WHERE workspace=$1 AND doc=$2 AND head=$3",
                &[&ws,&doc.id.as_str(),&sql_number(doc.revision.0.get())?])? != 1 {
                return Err(Error::CorruptData);
            }
        }
        // A newly effective overlapping rule cannot be silently left out of
        // the old single-design proof, even if that rule is later superseded.
        let affected = self.tx.query("SELECT snapshot FROM clade.runs
            WHERE workspace=$1 AND design<>$2 AND snapshot#>>'{log,manifest,repository}'=$3 ORDER BY run",
            &[&ws,&b.design.id.as_str(),&repository.as_str()])?;
        for row in affected {
            let mut run: Run = crate::decode(row.get(0))?;
            if clade_engine::fixed::covers(&draft.paths, &run.path)
                && !matches!(
                    report(&run)?.state,
                    Phase::Stopped { .. } | Phase::Succeeded { .. }
                )
            {
                self.record(&mut run, RoleId::Coordinator, Event::Cancel {})?;
            }
        }
        Ok(json!({"simulated_approval":b,"reviewed_scope":draft.scope,"paths":draft.paths}))
    }

    fn live(&mut self, id: &RunId) -> Result<Run> {
        let run = self.load(id)?;
        if self.authorized(&run.binding(), &run.path)? != run.log.manifest.repository {
            return refuse("stale_binding");
        }
        Ok(run)
    }

    fn execute(&mut self, id: RunId, job: i64) -> Result<Value> {
        let mut run = self.live(&id)?;
        let epoch = NonZeroU64::new(job.try_into().map_err(|_| Error::CorruptData)?)
            .ok_or(Error::CorruptData)?;
        let until = self.now()?.checked_add(300_000).ok_or(Error::CorruptData)?;
        let claim = Event::Claim {
            attempt: AttemptId(epoch),
            epoch,
            until,
        };
        let next = self.record(&mut run, RoleId::Executor, claim)?;
        let head: CommitId = format!("h-{job}")
            .try_into()
            .map_err(|_| Error::CorruptData)?;
        self.enqueue(Task::Submit {
            run: id,
            head: head.clone(),
            owner: run.executor.clone(),
            attempt: AttemptId(epoch),
            epoch,
            binding: run.binding(),
        })?;
        Ok(json!({"lease":next.state,"simulated_head":head}))
    }

    fn verify(&mut self, id: RunId, head: CommitId, csv: String) -> Result<Value> {
        let mut run = self.live(&id)?;
        let Phase::Submitted { head: current } = report(&run)?.state else {
            return refuse("invalid_transition");
        };
        if head != current {
            return refuse("target_mismatch");
        }
        let Content::Design { draft, .. } = self.current(&run.log.manifest.design)?.content else {
            return Err(Error::CorruptData);
        };
        let (scope_ok, privacy_ok) = check_output(&draft.scope, &csv);
        // Separate fixture verifier; the executor cannot supply passing flags.
        let proof = Evidence {
            manifest: run.log.manifest.clone(),
            base: run.base.clone(),
            head: head.clone(),
            path: run.path.clone(),
            scope_ok,
            privacy_ok,
            review_ok: scope_ok && privacy_ok && head != run.base,
        };
        run.proof = Some(proof);
        self.save(&run)?;
        if !run.verified(&head) {
            return Ok(json!({"error":"missing_evidence","evidence":run.proof}));
        }
        self.enqueue(Task::Dispatch { run: id })?;
        Ok(json!({"simulated_evidence":run.proof}))
    }

    fn dispatch(&mut self, id: RunId, send: &mut Option<Target>) -> Result<Value> {
        let mut run = self.live(&id)?;
        let Phase::Submitted { head } = report(&run)?.state else {
            return refuse("invalid_transition");
        };
        if !run.verified(&head) {
            return refuse("missing_evidence");
        }
        let m = &run.log.manifest;
        let target = Target {
            action: id
                .as_str()
                .to_owned()
                .try_into()
                .map_err(|_| Error::CorruptData)?,
            repository: m.repository.clone(),
            pr: m.pr,
            head,
        };
        if self.tx.execute(
            "INSERT INTO clade.actions(workspace,run,repository,pr,head,target)
            VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT DO NOTHING",
            &[
                &self.workspace.as_str(),
                &id.as_str(),
                &target.repository.as_str(),
                &sql_number(target.pr.get())?,
                &target.head.as_str(),
                &json!(target),
            ],
        )? != 1
        {
            return refuse("action_conflict");
        }
        self.record(
            &mut run,
            RoleId::Coordinator,
            Event::MergeRequested {
                target: target.clone(),
            },
        )?;
        self.enqueue(Task::Lost { run: id })?;
        let result = json!({"possibly_sent":target});
        *send = Some(target);
        Ok(result)
    }

    fn lost(&mut self, id: RunId) -> Result<Value> {
        let mut run = self.load(&id)?;
        let state = report(&run)?.state;
        if let Phase::Merging { target } = state {
            self.record(&mut run, RoleId::Provider, Event::ResponseLost { target })?;
        } else if state.pending().is_none() {
            return refuse("not_pending");
        }
        self.reconcile(id)
    }

    fn check(&mut self, id: RunId) -> Result<Value> {
        let mut run = self.load(&id)?;
        let before = report(&run)?;
        let Some(target) = before.pending else {
            return refuse("not_pending");
        };
        if !matches!(before.state, Phase::Stopped { .. }) {
            match self.authorized(&run.binding(), &run.path) {
                Ok(repo) if repo == target.repository && run.verified(&target.head) => {}
                Ok(_) | Err(Error::Refused(_)) => {
                    self.record(&mut run, RoleId::Coordinator, Event::Cancel {})?;
                }
                Err(e) => return Err(e),
            }
        }
        let ws = self.workspace.as_str();
        let row = self.tx.query_opt(
            "SELECT merge_commit, target FROM clade.simulated_remote
            WHERE workspace=$1 AND repository=$2 AND pr=$3",
            &[
                &ws,
                &target.repository.as_str(),
                &sql_number(target.pr.get())?,
            ],
        )?;
        let Some(row) = row else {
            return Ok(json!({"error":"outcome_unknown","expected":target}));
        };
        let observed: Value = row.get(1);
        if observed != json!(target) {
            return Ok(json!({"error":"target_mismatch","expected":target,"observed":observed}));
        }
        let commit: CommitId = row
            .get::<_, String>(0)
            .try_into()
            .map_err(|_| Error::CorruptData)?;
        if self.tx.execute(
            "UPDATE clade.actions SET confirmed=$4
            WHERE workspace=$1 AND run=$2 AND target=$3 AND confirmed IS NULL",
            &[&ws, &id.as_str(), &json!(target), &commit.as_str()],
        )? != 1
        {
            return Err(Error::CorruptData);
        }
        let next = self.record(
            &mut run,
            RoleId::Provider,
            Event::Confirmed { target, commit },
        )?;
        Ok(json!({"receipt":next.state}))
    }
}

pub fn merge(client: &mut Client, ws: &str, target: &Target) -> Result<()> {
    let commit = format!("m-{}", target.head.as_str());
    client.execute(
        "INSERT INTO clade.simulated_remote VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",
        &[
            &ws,
            &target.repository.as_str(),
            &sql_number(target.pr.get())?,
            &json!(target),
            &commit,
        ],
    )?;
    // Intentionally discard the response, even when the effect was committed.
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn simulated_checks_disallow_old_scope_and_private_columns() {
        assert_eq!(
            check_output(&Scope::AllFiltered, &export(&Scope::AllFiltered)),
            (true, true)
        );
        assert_eq!(
            check_output(&Scope::AllFiltered, &export(&Scope::CurrentPage)),
            (false, true)
        );
        assert_eq!(
            check_output(
                &Scope::CurrentPage,
                "title,status,notes\nalpha,open,private\n"
            ),
            (false, false)
        );
    }
}
