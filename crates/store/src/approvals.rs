//! Immutable proposals and signed decisions. The current card is always the
//! newest serial for the plan, even when it is expired or rejected.
use crate::{
    Context, Error, Result, decode,
    knowledge::hash,
    model::{Content, Permit, ReviewTarget},
    refuse, sql_number,
};
use clade_engine::{
    CommitId, DocumentId, DocumentRef, RepositoryId, Revision, RunId,
    fixed::{Binding, covers},
    workflow::{Action, Event, Graph, POLICY, Role, State, Step},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::num::NonZeroU64;

fn invalid(code: &str) -> Error {
    Error::Refused(json!({"error":code}))
}
fn corrupt(_: &str) -> Error {
    Error::CorruptData
}

#[derive(Serialize, Deserialize)]
struct Bundle {
    workspace: String,
    binding: Binding,
    repository: RepositoryId,
    target: ReviewTarget,
    flow: i64,
    definition: String,
    policy: u32,
    serial: i64,
    design_digest: String,
    plan_digest: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    pub plan: DocumentId,
    pub serial: i64,
    pub seq: usize,
    pub round: u8,
    pub digest: String,
    pub decision: Action,
}

struct Card {
    bundle: Bundle,
    digest: String,
    graph: Graph,
    state: State,
    events: Vec<Event>,
    valid: bool,
    timed_out: bool,
    expires: String,
}

impl Card {
    fn approved(&self) -> Result<bool> {
        Ok(self.valid
            && matches!(
                self.graph.step(&self.state).map_err(corrupt)?,
                Step::Approved {}
            ))
    }
    fn projection(&self, role: Option<Role>) -> Result<Value> {
        let step = self.graph.step(&self.state).map_err(corrupt)?;
        let mut value = json!({"bundle":self.bundle,"digest":self.digest,"node":self.state.node,
            "round":self.state.round,"rounds":self.graph.rounds,"seq":self.events.len(),
            "step":step,"expires":self.expires,"current":self.valid,"approved":self.approved()?,"timed_out":self.timed_out,
            "slots":self.state.slots.keys().collect::<Vec<_>>()});
        // No findings from another branch are visible before the join.
        if !matches!(step, Step::Debate { .. }) && (role.is_none() || role == Some(Role::Approver))
        {
            value["events"] = json!(self.events);
        }
        Ok(value)
    }
}

impl Context<'_, '_> {
    pub(crate) fn simulated(&mut self) -> Result<bool> {
        Ok(self
            .tx
            .query_one(
                "SELECT simulation FROM clade.installation WHERE singleton",
                &[],
            )?
            .get(0))
    }
    pub fn publish(&mut self, base: u64, yaml: String) -> Result<Value> {
        if self.simulated()? {
            return Err(Error::ProfileMismatch);
        }
        let graph = Graph::parse(&yaml).map_err(invalid)?;
        let ws = self.workspace.as_str();
        let latest: i64 = self
            .tx
            .query_one(
                "SELECT coalesce(max(revision),0) FROM clade.flows WHERE workspace=$1",
                &[&ws],
            )?
            .get(0);
        if latest != sql_number(base)? {
            return refuse("revision_conflict");
        }
        let revision = latest.checked_add(1).ok_or(Error::CorruptData)?;
        let digest = hash(yaml.as_bytes());
        self.tx.execute(
            "INSERT INTO clade.flows VALUES($1,$2,$3,$4,$5,1,$6)",
            &[
                &ws,
                &revision,
                &yaml,
                &digest,
                &json!(graph),
                &(POLICY as i32),
            ],
        )?;
        Ok(json!({"flow":revision,"digest":digest,"interpreter":1,"policy":POLICY}))
    }

    pub fn propose(
        &mut self,
        plan: DocumentRef,
        previous: u64,
        target: ReviewTarget,
    ) -> Result<Value> {
        if self.simulated()? {
            return Err(Error::ProfileMismatch);
        }
        let ws = self.workspace.as_str();
        let rev = sql_number(plan.revision.0.get())?;
        sql_number(target.pr.get())?;
        let Some(flow)=self.tx.query_opt("SELECT revision,digest FROM clade.flows WHERE workspace=$1 ORDER BY revision DESC LIMIT 1",&[&ws])? else{return refuse("missing_workflow")};
        let last: i64 = self
            .tx
            .query_one(
                "SELECT coalesce(max(serial),0) FROM clade.cards WHERE workspace=$1 AND plan=$2",
                &[&ws, &plan.id.as_str()],
            )?
            .get(0);
        if last != sql_number(previous)? {
            return refuse("stale_card");
        }
        let serial = last.checked_add(1).ok_or(Error::CorruptData)?;
        let content = self.current(&plan)?.content;
        let Content::Plan {
            design, generation, ..
        } = &content
        else {
            return refuse("wrong_document_kind");
        };
        let head = self.current(design)?;
        let Content::Design {
            repository, draft, ..
        } = &head.content
        else {
            return Err(Error::CorruptData);
        };
        if head.generation != *generation || !covers(&draft.paths, &target.path) {
            return refuse("stale_binding");
        }
        if target.head == target.base
            || [&target.risk, &target.cost]
                .iter()
                .any(|s| s.trim().is_empty() || s.len() > 1024)
        {
            return refuse("invalid_target");
        }
        let bundle = Bundle {
            workspace: ws.into(),
            binding: Binding {
                plan: plan.clone(),
                design: design.clone(),
                generation: *generation,
            },
            repository: repository.clone(),
            target,
            serial,
            flow: flow.get(0),
            definition: flow.get(1),
            policy: POLICY,
            design_digest: hash(head.content.body().as_bytes()),
            plan_digest: hash(content.body().as_bytes()),
        };
        let digest = hash(json!(bundle).to_string().as_bytes());
        if last != 0 {
            self.retire(&plan.id, None)?;
        }
        self.tx.execute(
            "INSERT INTO clade.cards
            SELECT workspace,$2,$3,$4,$5,access_epoch,$6,$7,clock_timestamp()+interval '24 hours'
            FROM clade.workspaces WHERE workspace=$1",
            &[
                &ws,
                &plan.id.as_str(),
                &serial,
                &rev,
                &bundle.flow,
                &json!(bundle),
                &digest,
            ],
        )?;
        self.tx.execute(
            "UPDATE clade.outbox SET result=$3,completed_by=$4
            WHERE workspace=$1 AND task=$2 AND result IS NULL",
            &[
                &ws,
                &json!(crate::Task::Review {
                    binding: bundle.binding
                }),
                &json!({"card":serial}),
                &self.request,
            ],
        )?;
        Ok(json!({"plan":plan,"serial":serial,"flow":bundle.flow,"digest":digest}))
    }

    fn card(&mut self, plan: &DocumentId) -> Result<Card> {
        let ws = self.workspace.as_str();
        let row = self
            .tx
            .query_opt(
                "SELECT bundle,c.digest,graph,f.digest,interpreter,policy,
            c.access_epoch=w.access_epoch AND expires>clock_timestamp()
              AND NOT EXISTS (SELECT 1 FROM clade.withdrawals x WHERE (x.workspace,x.plan,x.serial)=(c.workspace,c.plan,c.serial)),
            expires::text,
            clock_timestamp() >= coalesce((SELECT max(recorded) FROM clade.reviews v
              WHERE (v.workspace,v.plan,v.serial)=(c.workspace,c.plan,c.serial)
              AND v.event#>>'{decision,action}'='retry'),expires-interval '24 hours')+interval '2 hours'
            FROM clade.cards c JOIN clade.flows f ON f.workspace=c.workspace AND f.revision=c.flow
            JOIN clade.workspaces w ON w.workspace=c.workspace
            WHERE c.workspace=$1 AND plan=$2 ORDER BY serial DESC LIMIT 1",
                &[&ws, &plan.as_str()],
            )?
            .ok_or_else(|| invalid("not_approved"))?;
        let bundle: Bundle = decode(row.get(0))?;
        let digest: String = row.get(1);
        if bundle.workspace != ws
            || bundle.binding.plan.id != *plan
            || digest != hash(json!(bundle).to_string().as_bytes())
            || row.get::<_, String>(3) != bundle.definition
            || row.get::<_, i32>(4) != 1
            || row.get::<_, i32>(5) != POLICY as i32
            || bundle.policy != POLICY
        {
            return Err(Error::CorruptData);
        }
        let graph: Graph = decode(row.get(2))?;
        let mut state = graph.replay(&[]).map_err(corrupt)?;
        let mut events = vec![];
        let mut valid = row.get::<_, bool>(6);
        for r in self.tx.query(
            "SELECT seq,event,state,revoked,duty,account FROM clade.reviews r
            JOIN clade.people p ON p.workspace=r.workspace AND p.handle=r.actor
            WHERE r.workspace=$1 AND plan=$2 AND serial=$3 ORDER BY seq",
            &[&ws, &plan.as_str(), &bundle.serial],
        )? {
            let event: Event = decode(r.get(1))?;
            state = graph.advance(&state, &event).map_err(corrupt)?;
            if r.get::<_, i32>(0) != events.len() as i32 + 1
                || r.get::<_, Value>(2) != json!(state)
                || event.actor != r.get::<_, String>(5)
            {
                return Err(Error::CorruptData);
            }
            valid &= !r.get::<_, bool>(3) && json!(event.role) == r.get::<_, String>(4);
            events.push(event);
        }
        let b = &bundle.binding;
        valid &= self.head(&b.plan.id)?.is_some_and(|h| {
            h.reference == b.plan && hash(h.content.body().as_bytes()) == bundle.plan_digest
        });
        valid &= self.head(&b.design.id)?.is_some_and(|h| {
            h.reference == b.design
                && h.generation == b.generation
                && hash(h.content.body().as_bytes()) == bundle.design_digest
        });
        let timed_out = row.get::<_, bool>(8)
            && matches!(graph.step(&state).map_err(corrupt)?, Step::Debate { .. });
        Ok(Card {
            timed_out,
            bundle,
            digest,
            graph,
            state,
            events,
            valid,
            expires: row.get(7),
        })
    }

    pub fn review_status(&mut self, plan: &DocumentId) -> Result<Value> {
        self.card(plan)?.projection(None)
    }

    pub fn list_cards(&mut self, role: Role, after: Option<DocumentId>) -> Result<Value> {
        let rows=self.tx.query("SELECT DISTINCT plan FROM clade.cards WHERE workspace=$1 AND plan>$2 ORDER BY plan LIMIT 51",
            &[&self.workspace.as_str(),&after.as_ref().map_or("",DocumentId::as_str)])?;
        let more = rows.len() > 50;
        let mut list = vec![];
        for row in rows.into_iter().take(50) {
            let id = row
                .get::<_, String>(0)
                .try_into()
                .map_err(|_| Error::CorruptData)?;
            let c = self.card(&id)?;
            list.push(json!({"plan":id,"serial":c.bundle.serial,"current":c.valid,"step":c.graph.step(&c.state).map_err(corrupt)?,
                "timed_out":c.timed_out,"repository":c.bundle.repository,"submitted":c.state.slots.contains_key(&role)}));
        }
        Ok(json!({"cards":list,"more":more}))
    }

    pub fn details(&mut self, plan: &DocumentId, role: Role) -> Result<Value> {
        let card = self.card(plan)?;
        let mut result = card.projection(Some(role))?;
        for (key, doc) in [
            ("design", &card.bundle.binding.design),
            ("plan", &card.bundle.binding.plan),
        ] {
            let data = self.show(doc)?;
            result[key] = data["content"].clone();
            if key == "design" {
                result["design_label"] = json!(crate::legacy::design_label(&result[key])?);
            }
            if let Some(previous) = doc
                .revision
                .0
                .get()
                .checked_sub(1)
                .and_then(NonZeroU64::new)
            {
                let old = self.show(&DocumentRef {
                    id: doc.id.clone(),
                    revision: Revision(previous),
                })?;
                result[format!("old_{key}")] = old["content"].clone();
                if key == "design" {
                    result["old_design_label"] =
                        json!(crate::legacy::design_label(&old["content"])?);
                }
            }
        }
        Ok(result)
    }

    pub fn check_permit(
        &mut self,
        plan: &DocumentRef,
        path: &str,
        base: &CommitId,
        pr: NonZeroU64,
        permit: Option<Permit>,
    ) -> Result<Option<i64>> {
        if self.simulated()? {
            return if permit.is_none() {
                Ok(None)
            } else {
                Err(Error::ProfileMismatch)
            };
        }
        let card = self.card(&plan.id)?;
        if !card.approved()? {
            return refuse("not_approved");
        }
        let Some(permit) = permit else {
            return refuse("approval_required");
        };
        let t = &card.bundle.target;
        if card.bundle.binding.plan != *plan
            || sql_number(permit.serial.get())? != card.bundle.serial
            || t.head != permit.head
            || t.environment != permit.environment
            || t.base != *base
            || t.pr != pr
            || t.path != path
        {
            return refuse("target_mismatch");
        }
        if self
            .tx
            .query_opt(
                "SELECT 1 FROM clade.run_cards WHERE workspace=$1 AND plan=$2 AND serial=$3",
                &[
                    &self.workspace.as_str(),
                    &plan.id.as_str(),
                    &card.bundle.serial,
                ],
            )?
            .is_some()
        {
            return refuse("approval_used");
        }
        Ok(Some(card.bundle.serial))
    }

    pub fn check_run_card(&mut self, run: &RunId, plan: &DocumentId) -> Result<()> {
        if self.simulated()? {
            return Ok(());
        }
        let card = self.card(plan)?;
        let bound = self.tx.query_opt(
            "SELECT 1 FROM clade.run_cards WHERE workspace=$1 AND run=$2 AND plan=$3 AND serial=$4",
            &[
                &self.workspace.as_str(),
                &run.as_str(),
                &plan.as_str(),
                &card.bundle.serial,
            ],
        )?;
        if !card.approved()? || bound.is_none() {
            return refuse("not_approved");
        }
        Ok(())
    }

    pub fn decision(
        &mut self,
        request: &Decision,
        account: &str,
        role: Role,
        commit: Option<(&str, &str)>,
    ) -> Result<Value> {
        let card = self.card(&request.plan)?;
        // Independent reports commute only within the same candidate and round.
        let compatible = matches!(request.decision, Action::Report { .. })
            && card.events.get(request.seq..).is_some_and(|tail| {
                tail.iter()
                    .all(|e| matches!(e.decision, Action::Report { .. }))
            });
        if !card.valid
            || card.bundle.serial != request.serial
            || card.digest != request.digest
            || card.state.round != request.round
            || (card.events.len() != request.seq && !compatible)
        {
            return refuse("stale_card");
        }
        if card.timed_out != matches!(request.decision, Action::Escalate {}) {
            return refuse("round_deadline");
        }
        let binding = &card.bundle.binding;
        let event = Event {
            actor: account.into(),
            role,
            decision: request.decision.clone(),
        };
        let next = card.graph.advance(&card.state, &event).map_err(invalid)?;
        if let Action::Report { findings } = &event.decision {
            let design = self.current(&binding.design)?.content;
            let plan = self.current(&binding.plan)?.content;
            if findings.iter().any(|f| {
                let body = if f.document == binding.design {
                    design.body()
                } else if f.document == binding.plan {
                    plan.body()
                } else {
                    return true;
                };
                !body
                    .get(f.offset..)
                    .is_some_and(|suffix| suffix.starts_with(&f.quote))
            }) {
                return refuse("invalid_evidence");
            }
        }
        let Some((handle, ceremony)) = commit else {
            return Ok(json!({"ready":true}));
        };
        let ws = self.workspace.as_str();
        let seq = (card.events.len() + 1) as i32;
        self.tx.execute(
            "INSERT INTO clade.reviews(workspace,plan,serial,seq,event,state,ceremony,actor)
            VALUES($1,$2,$3,$4,$5,$6,$7,$8)",
            &[
                &ws,
                &request.plan.as_str(),
                &request.serial,
                &seq,
                &json!(event),
                &json!(next),
                &ceremony,
                &handle,
            ],
        )?;
        if matches!(card.graph.step(&next).map_err(corrupt)?, Step::Approved {}) {
            let rev = sql_number(binding.plan.revision.0.get())?;
            let design_rev = sql_number(binding.design.revision.0.get())?;
            // The M1 FK anchors the first approval of the plan revision. The
            // exact decision for every target is in reviews + run_cards.
            self.tx.execute("INSERT INTO clade.approvals(workspace,plan,rev,design,design_rev,generation,reviewer)
                VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING",
                &[&ws,&request.plan.as_str(),&rev,&binding.design.id.as_str(),&design_rev,&sql_number(binding.generation.get())?,&account])?;
            for doc in [&binding.design, &binding.plan] {
                if self.tx.execute("UPDATE clade.documents SET effective=head WHERE workspace=$1 AND doc=$2 AND head=$3",
                    &[&ws,&doc.id.as_str(),&sql_number(doc.revision.0.get())?])?!=1{return Err(Error::CorruptData);}
            }
            let Content::Design {
                draft, repository, ..
            } = self.current(&binding.design)?.content
            else {
                return Err(Error::CorruptData);
            };
            self.withdraw_overlaps(&binding.design.id, &repository, &draft.paths)?;
        }
        Ok(
            json!({"node":next.node,"plan":request.plan,"seq":seq,"serial":request.serial,"digest":request.digest}),
        )
    }
}
