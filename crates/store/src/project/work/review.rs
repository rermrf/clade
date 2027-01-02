use super::*;
use crate::model::Content;
use clade_engine::{Revision, fixed::Binding};
use std::num::NonZeroU64;

pub(super) struct Card {
    pub(super) bundle: Value,
    pub(super) serial: i64,
    pub(super) hash: String,
    graph: Graph,
    action: Purpose,
    state: State,
    events: Vec<Event>,
    pub(super) consumed: Vec<String>,
    stale: Option<String>,
    expired: bool,
    timed_out: bool,
}
fn corrupt(_: &str) -> Error {
    Error::CorruptData
}

impl Card {
    fn step(&self) -> Result<Step> {
        if self.action.reviewed() {
            return self.graph.step(&self.state).cloned().map_err(corrupt);
        }
        Ok(match self.state.node.as_str() {
            "eligible" => Step::Human {
                approve: "accepted".into(),
                reject: "denied".into(),
            },
            "accepted" => Step::Approved {},
            "denied" => Step::Rejected {},
            _ => return Err(Error::CorruptData),
        })
    }
    fn advance(&self, event: &Event) -> Result<State> {
        // Never let a new account or a retry round change a person's duty.
        if self
            .events
            .iter()
            .any(|e| e.actor == event.actor && e.role != event.role)
        {
            return refuse("not_independent");
        }
        if self.action.reviewed() {
            return self.graph.advance(&self.state, event).map_err(invalid);
        }
        let Step::Human { approve, reject } = self.step()? else {
            return refuse("already_decided");
        };
        let node = match &event.decision {
            Action::Approve {} => approve,
            Action::Reject { reason } if !reason.trim().is_empty() && reason.len() <= 1024 => {
                reject
            }
            _ => return refuse("action_not_allowed"),
        };
        Ok(State {
            node,
            ..self.state.clone()
        })
    }
    pub(super) fn signer(&self) -> Option<&str> {
        self.events
            .last()
            .filter(|e| matches!(e.decision, Action::Approve {}))
            .map(|e| e.actor.as_str())
    }
    pub(super) fn replaceable(&self) -> Result<bool> {
        Ok(self.expired || self.stale.is_some() || matches!(self.step()?, Step::Rejected { .. }))
    }
    pub(super) fn approved(&self) -> Result<bool> {
        Ok(!self.expired && self.accepted()?)
    }
    // Natural expiry ends new work. It does not erase a completed decision.
    pub(super) fn accepted(&self) -> Result<bool> {
        Ok(self.stale.is_none() && matches!(self.step()?, Step::Approved {}))
    }
    fn status(&self) -> Result<&'static str> {
        if self.stale.is_some() || self.expired {
            return Ok("blocked");
        }
        Ok(match self.step()? {
            Step::Approved {}
                if self.action == Purpose::Develop && self.bundle.get("restricted").is_some() =>
            {
                "forensics_only"
            }
            Step::Approved {} if self.action == Purpose::Develop => "queued",
            Step::Approved {} if self.bundle.get("publication").is_some() => "signed",
            Step::Approved {} => "trial_only",
            Step::Rejected {} => "rejected",
            Step::Human { .. } => "eligible",
            _ if self.events.is_empty() => "proposed",
            _ => "reviewing",
        })
    }
}
impl Context<'_, '_> {
    fn check_work_inputs(&mut self, c: &Card, flow: i64) -> Result<()> {
        let b = &c.bundle;
        let start = decode(b["not_before"].clone())?;
        if self.now()? < start {
            return refuse("approval_expired");
        }
        let expected = if c.action == Purpose::Develop {
            let proposal = Proposal {
                order: decode(b["order"].clone())?,
                plan: decode(b["binding"]["plan"].clone())?,
                profile: decode(b["profile"].clone())?,
                spec: decode(b["acceptance"].clone())?,
                base: decode(b["base"].clone())?,
                paths: decode(b["paths"].clone())?,
                risk: decode(b["risk"].clone())?,
                cost: decode(b["cost"].clone())?,
            };
            let expected = self.development(&proposal, c.serial, start, flow)?;
            if let Some(restriction) = b.get("restricted") {
                self.restricted_bundle(expected, restriction)?
            } else {
                expected
            }
        } else if b["post_merge"].is_object() {
            self.renewal_bundle(
                &decode(b["order"].clone())?,
                b["publication"].as_str().ok_or(Error::CorruptData)?,
                &b["post_merge"],
                c.serial,
                start,
            )?
        } else if b["shipment"].is_object() {
            self.shipment_bundle(
                &decode(b["order"].clone())?,
                b["publication"].as_str().ok_or(Error::CorruptData)?,
                c.action,
                c.serial,
                start,
            )?
        } else if let Some(reference) = b["publication"].as_str() {
            self.publication_bundle(
                &decode(b["order"].clone())?,
                reference,
                c.action,
                c.serial,
                start,
            )?
        } else {
            self.trial_bundle(
                &TrialRequest {
                    order: decode(b["order"].clone())?,
                    action: c.action,
                    id: decode(b["trial"].clone())?,
                },
                c.serial,
                start,
            )?
        };
        if expected != *b {
            return refuse("stale_card");
        }
        if c.accepted()? && c.action == Purpose::Develop {
            let binding: Binding = decode(b["binding"].clone())?;
            for doc in [&binding.design, &binding.plan] {
                if self.current(doc)?.effective != Some(sql_number(doc.revision.0.get())?) {
                    return refuse("stale_binding");
                }
            }
        }
        Ok(())
    }
    pub(super) fn work_card(
        &mut self,
        order: &RunId,
        action: Purpose,
        serial: Option<i64>,
    ) -> Result<Card> {
        let ws = self.workspace.as_str();
        if crate::has_holds(self.tx, ws)? {
            return Err(Error::Unauthorized);
        }
        let row=self.tx.query_opt("SELECT w.bundle,w.digest,w.serial,w.flow,f.graph,f.digest,f.interpreter,f.policy,x.reason,
            coalesce((SELECT floor(extract(epoch FROM max(recorded))*1000)::bigint FROM clade.work_reviews r
             WHERE r.workspace=w.workspace AND r.digest=w.digest AND event#>>'{decision,action}'='retry'),(w.bundle->>'not_before')::bigint)
            FROM clade.work_orders w JOIN clade.flows f ON f.workspace=w.workspace AND f.revision=w.flow
            LEFT JOIN clade.work_withdrawals x ON x.workspace=w.workspace AND x.digest=w.digest
            WHERE w.workspace=$1 AND work_order=$2 AND action=$3 AND ($4::bigint IS NULL OR serial=$4) ORDER BY serial DESC LIMIT 1",
            &[&ws,&order.as_str(),&action.name(),&serial])?.ok_or_else(||invalid("not_found"))?;
        let b: Value = row.get(0);
        let hash: String = row.get(1);
        let serial: i64 = row.get(2);
        let flow: i64 = row.get(3);
        if b["workspace"] != ws
            || b["order"] != order.as_str()
            || b["serial"] != serial
            || b["action"] != action.name()
            || b["flow_ref"]["revision"] != flow
            || b["flow_ref"]["digest"] != row.get::<_, &str>(5)
            || row.get::<_, i32>(6) != 1
            || row.get::<_, i32>(7) != POLICY as i32
            || digest_version("approval", &b, work_version(&b)?).map_err(corrupt)? != hash
        {
            return Err(Error::CorruptData);
        }
        let graph: Graph = decode(row.get(4))?;
        let mut state = graph.replay(&[]).map_err(corrupt)?;
        if !action.reviewed() {
            state.node = "eligible".into();
        }
        let authority = self
            .work_authority(
                &decode(b["repo_id"].clone())?,
                Some(decode(b["authority_rev"].clone())?),
            )?
            .2;
        let mut c = Card {
            bundle: b,
            serial,
            hash,
            graph,
            action,
            state,
            events: vec![],
            consumed: vec![],
            stale: row.get(8),
            timed_out: false,
            expired: false,
        };
        for r in self.tx.query("SELECT seq,event,state,r.account,duty,revoked,passkey IS NOT NULL FROM clade.work_reviews r JOIN clade.people USING(workspace,account)
            WHERE workspace=$1 AND digest=$2 ORDER BY seq",&[&ws,&c.hash])? {
            let e:Event=decode(r.get(1))?;
            if authority.principal(r.get(3),e.role,action).map(EventId::as_str)!=Some(&e.actor) || r.get::<_,i32>(0)!=c.events.len() as i32+1 {return Err(Error::CorruptData);}
            c.state=c.advance(&e).map_err(|_|Error::CorruptData)?;
            if r.get::<_,Value>(2)!=json!(c.state){return Err(Error::CorruptData);}
            if r.get::<_,bool>(5) || !r.get::<_,bool>(6) || json!(e.role)!=r.get::<_,&str>(4){c.stale=Some("role_revoked".into());}
            c.events.push(e);
        }
        let key = if action == Purpose::Develop {
            &c.hash
        } else {
            c.bundle["target_key"].as_str().ok_or(Error::CorruptData)?
        };
        let effects = if matches!(c.step()?, Step::Approved {}) {
            if c.bundle.get("restricted").is_some() {
                &["forensics"]
            } else if c.bundle.get("confirmed_ref").is_some() {
                &["create_pr"]
            } else {
                action.effects()
            }
        } else {
            &[]
        };
        for row in self.tx.query(
            "SELECT effect,target_key,seq FROM clade.work_grants WHERE workspace=$1 AND digest=$2
             UNION ALL SELECT 'merge',w.bundle->>'target_key',i.seq FROM clade.permit_issues i JOIN clade.work_orders w ON w.workspace=i.workspace AND w.digest=i.approval
             WHERE i.workspace=$1 AND i.approval=$2 AND NOT i.legacy",
            &[&ws, &c.hash],
        )? {
            if key != row.get::<_, &str>(1) || row.get::<_, i32>(2) != c.events.len() as i32 {
                return Err(Error::CorruptData);
            }
            c.consumed.push(row.get(0));
        }
        c.consumed
            .sort_by_key(|k| effects.iter().position(|e| e == k));
        if !effects.starts_with(&c.consumed.iter().map(String::as_str).collect::<Vec<_>>())
            || (action == Purpose::Develop && c.consumed.len() != effects.len())
        {
            return Err(Error::CorruptData);
        }
        if c.stale.is_none() {
            match self.check_work_inputs(&c, flow) {
                Err(Error::Refused(reason)) => c.stale = Some(decode(reason["error"].clone())?),
                other => other?,
            }
        }
        c.expired = self.now()? >= decode::<u64>(c.bundle["expires_at"].clone())?;
        c.timed_out = matches!(c.step()?, Step::Debate { .. })
            && self.now()? >= row.get::<_, i64>(9) as u64 + 7_200_000;
        Ok(c)
    }
    fn actor(&mut self, b: &Value, action: Purpose, account: &str, role: Role) -> Result<EventId> {
        let (rev, _, a) = self.work_authority(&decode(b["repo_id"].clone())?, None)?;
        if b["authority_rev"] != rev {
            return refuse("stale_card");
        }
        let principal = a
            .principal(account, role, action)
            .ok_or_else(|| invalid("permission_denied"))?;
        if action != Purpose::Develop {
            let target: TrialTarget = decode(b["target"].clone())?;
            validate_target(b, &target, Some(principal))?;
            if role==Role::Release && self.tx.query_opt("SELECT 1 FROM clade.work_reviews r JOIN clade.work_orders w USING(workspace,digest)
                WHERE workspace=$1 AND work_order=$2 AND action IN ('develop','submit_pr','merge') AND event->>'actor'=$3 LIMIT 1",
                &[&self.workspace.as_str(),&b["order"].as_str(),&principal.as_str()])?.is_some(){return refuse("not_independent");}
        }
        Ok(principal.clone())
    }

    pub(crate) fn work_list(
        &mut self,
        account: &str,
        role: Role,
        after: Option<RunId>,
    ) -> Result<Value> {
        // Page only authorized rows. In particular, a cursor must never
        // disclose the name of an order hidden from this account.
        let ws = self.workspace.as_str();
        let mut repos = Vec::<String>::new();
        let mut actions = Vec::<String>::new();
        for row in self.tx.query(
            "SELECT DISTINCT repo_id FROM clade.work_orders WHERE workspace=$1",
            &[&ws],
        )? {
            let repo = decode(json!(row.get::<_, &str>(0)))?;
            let a = match self.work_authority(&repo, None) {
                Ok((_, _, a)) => a,
                Err(Error::Refused(_)) => continue,
                Err(e) => return Err(e),
            };
            for action in [
                Purpose::Develop,
                Purpose::SubmitPr,
                Purpose::Merge,
                Purpose::Promote,
                Purpose::Rollback,
            ] {
                if a.principal(account, role, action).is_some() {
                    repos.push(repo.as_str().into());
                    actions.push(action.name().into());
                }
            }
        }
        let rows=self.tx.query("WITH visible AS (
                SELECT DISTINCT ON(work_order,action) work_order,action,bundle ? 'restricted' AS restricted,bundle ? 'confirmed_ref' AS pr_only,bundle ? 'post_merge' AS renewal FROM clade.work_orders
                WHERE workspace=$1 AND work_order>$2 AND (repo_id,action) IN
                  (SELECT * FROM unnest($3::text[], $4::text[])) ORDER BY work_order,action,serial DESC)
            SELECT work_order,action,restricted,pr_only,renewal FROM visible JOIN
              (SELECT DISTINCT work_order FROM visible ORDER BY work_order LIMIT 51) page USING(work_order)
            ORDER BY work_order,action",&[&ws,&after.as_ref().map_or("",RunId::as_str),&repos,&actions])?;
        let mut cards = Vec::new();
        let mut orders = 0;
        let mut last = "";
        for row in &rows {
            let id: &str = row.get(0);
            if last != id {
                orders += 1;
            }
            if orders > 50 {
                break;
            }
            last = id;
            let mut entry = json!({"order":id,"action":row.get::<_,&str>(1)});
            if row.get::<_, bool>(2) {
                entry["restricted"] = json!(true);
            }
            if row.get::<_, bool>(3) {
                entry["confirmed_ref"] = json!(true);
            }
            if row.get::<_, bool>(4) {
                entry["post_merge"] = json!(true);
            }
            cards.push(entry);
        }
        Ok(json!({"cards":cards,"more":orders>50,"last":last}))
    }
    pub(crate) fn work_status(
        &mut self,
        order: &RunId,
        action: Purpose,
        serial: Option<i64>,
        who: Option<(&str, Role)>,
    ) -> Result<Value> {
        let c = self.work_card(order, action, serial)?;
        let b = &c.bundle;
        let step = c.step()?;
        let reason = c
            .stale
            .as_deref()
            .or(c.expired.then_some("approval_expired"));
        let mut result = json!({"bundle":b,"digest":c.hash,"current":reason.is_none(),"reason":reason,
            "consumed":c.consumed,"status":c.status()?,"approved":c.approved()?,"outbound":false,"step":step,"round":c.state.round,"rounds":c.graph.rounds,
            "seq":c.events.len(),"slots":c.state.slots.keys().collect::<Vec<_>>(),"timed_out":c.timed_out});
        if action == Purpose::Develop
            && b.get("restricted").is_none()
            && b["scope"]["reader"].is_object()
        {
            self.reader_status(&c.hash, &mut result, who.is_none())?;
        }
        if let Some(reference) = b["publication"].as_str() {
            if action == Purpose::Merge
                && let Some(p) = self.permit_status(reference, Some(&c.hash))?
            {
                result["permit"] = p;
            }
            let rows=self.tx.query("SELECT i.action,r.intent IS NOT NULL FROM clade.publication_intents i LEFT JOIN clade.publication_receipts r USING(workspace,intent) WHERE workspace=$1 AND i.reference=$2 AND i.action IN ('publish_ref','create_pr') ORDER BY i.sent_at",&[&self.workspace.as_str(),&reference])?;
            result["publication_steps"] = Value::Array(
                rows.iter()
                    .map(|r| json!({"action":r.get::<_,&str>(0),"confirmed":r.get::<_,bool>(1)}))
                    .collect(),
            );
        }
        if let Some((account, role)) = who {
            let a = self.work_authority(&decode(b["repo_id"].clone())?, None)?.2;
            if a.principal(account, role, action).is_none() {
                return Err(Error::Unauthorized);
            }
            result["can_vote"] = json!(match self.actor(b, action, account, role) {
                Ok(id) => !c
                    .events
                    .iter()
                    .any(|e| e.actor == id.as_str() && e.role != role),
                Err(Error::Refused(_)) => false,
                Err(e) => return Err(e),
            });
            let binding: Binding = decode(b["binding"].clone())?;
            for (key, doc) in [("design", binding.design), ("plan", binding.plan)] {
                result[key] = self.show(&doc)?["content"].clone();
                if let Some(rev) = NonZeroU64::new(doc.revision.0.get() - 1) {
                    result[format!("old_{key}")] = self.show(&DocumentRef {
                        id: doc.id,
                        revision: Revision(rev),
                    })?["content"]
                        .clone();
                }
            }
            result["sources"] = Value::Array(
                b["scope"]["mandatory"]
                    .as_array()
                    .ok_or(Error::CorruptData)?
                    .iter()
                    .filter(|x| matches!(x["reason"].as_str(), Some("policy" | "requirement")))
                    .map(|x| {
                        let mut shown = self.show(&decode(x["revision"]["doc"].clone())?)?;
                        shown["content"] = super::super::contracts::signed_content(&decode(
                            shown["content"].take(),
                        )?);
                        Ok(shown)
                    })
                    .collect::<Result<Vec<_>>>()?,
            );
            result["profile"] = self.get_profile(&decode(b["profile"].clone())?)?["record"].clone();
            result["acceptance"] =
                self.get_acceptance(&decode(b["acceptance"].clone())?)?["record"].clone();
        }
        if !matches!(step, Step::Debate { .. }) && who.is_none_or(|(_, r)| r == Role::Approver) {
            result["events"] = json!(c.events);
        }
        Ok(result)
    }

    pub(crate) fn work_vote(
        &mut self,
        v: &Vote,
        account: &str,
        role: Role,
        ceremony: Option<&str>,
    ) -> Result<Value> {
        let c = self.work_card(&v.order, v.action, None)?;
        let b = &c.bundle;
        // Only independent reports commute, never decisions or other rounds.
        let concurrent = matches!(v.decision, Action::Report { .. })
            && c.events.get(v.seq..).is_some_and(|tail| {
                tail.iter()
                    .all(|e| matches!(e.decision, Action::Report { .. }))
            });
        if c.hash != v.digest
            || c.serial != v.serial
            || b["expires_at"] != v.expires_at
            || c.expired
            || c.stale.is_some()
            || c.state.round != v.round
            || (c.events.len() != v.seq && !concurrent)
        {
            return refuse("stale_card");
        }
        if c.timed_out != matches!(v.decision, Action::Escalate {}) {
            return refuse("round_deadline");
        }
        if v.action == Purpose::Develop && matches!(v.decision, Action::Approve {}) {
            self.iteration_base(b)?;
        }
        if v.action != Purpose::Develop && matches!(v.decision, Action::Approve {}) {
            publication::inspection::display(&c)?;
            self.unused_trial(b)?;
        }
        let actor = self.actor(b, v.action, account, role)?;
        let event = Event {
            actor: actor.as_str().into(),
            role,
            decision: v.decision.clone(),
        };
        let next = c.advance(&event)?;
        let binding: Binding = decode(b["binding"].clone())?;
        if let Action::Report { findings } = &v.decision {
            for f in findings {
                if f.document != binding.design && f.document != binding.plan
                    || !self
                        .current(&f.document)?
                        .content
                        .body()
                        .get(f.offset..)
                        .is_some_and(|s| s.starts_with(&f.quote))
                {
                    return refuse("invalid_evidence");
                }
            }
        }
        if matches!(event.decision, Action::Approve {})
            && v.action == Purpose::Develop
            && b["scope"]["mode"] == "local"
            && b.get("restricted").is_none()
        {
            self.model_authorized(b, &c.hash)?;
        }
        let Some(id) = ceremony else {
            return Ok(json!({"ready":true}));
        };
        let ws = self.workspace.as_str();
        let seq = (c.events.len() + 1) as i32;
        self.tx.execute("INSERT INTO clade.work_reviews(workspace,digest,seq,event,state,ceremony,account) VALUES($1,$2,$3,$4,$5,$6,$7)",
            &[&ws,&c.hash,&seq,&json!(event),&json!(next),&id,&account])?;
        if matches!(event.decision, Action::Approve {})
            && v.action == Purpose::Develop
            && b.get("restricted").is_some()
        {
            self.tx.execute("INSERT INTO clade.work_grants(workspace,digest,effect,seq,target_key) VALUES($1,$2,'forensics',$3,$2)",&[&ws,&c.hash,&seq])?;
        } else if matches!(event.decision, Action::Approve {}) && v.action == Purpose::Develop {
            for doc in [&binding.design, &binding.plan] {
                if self.tx.execute("UPDATE clade.documents SET effective=head WHERE workspace=$1 AND doc=$2 AND head=$3",&[&ws,&doc.id.as_str(),&sql_number(doc.revision.0.get())?])?!=1{return Err(Error::CorruptData);}
            }
            let Content::ProjectDesignV1 {
                repository, draft, ..
            } = self.current(&binding.design)?.content
            else {
                return Err(Error::CorruptData);
            };
            self.withdraw_overlaps(&binding.design.id, &repository, &draft.paths)?;
            self.tx.execute("INSERT INTO clade.work_grants(workspace,digest,effect,seq,target_key) VALUES($1,$2,'activate',$3,$2)", &[&ws,&c.hash,&seq])?;
            if b["scope"]["reader"].is_object() {
                self.queue_reader(&c.hash, b)?;
            }
        }
        if self.now()? >= v.expires_at as u64 {
            return refuse("approval_expired");
        }
        Ok(
            json!({"order":v.order,"action":v.action,"serial":v.serial,"digest":c.hash,"seq":seq,"node":next.node,"origin":b["origin"],"outbound":false}),
        )
    }
}

impl Context<'_, '_> {
    pub(super) fn unused_trial(&mut self, b: &Value) -> Result<()> {
        if b["action"] == "merge" && b["publication"].is_string() && !b["post_merge"].is_object() {
            return self.open_slot(b);
        }
        let key = b["target_key"].as_str().ok_or(Error::CorruptData)?;
        if self
            .tx
            .query_opt(
                "SELECT 1 FROM clade.work_grants WHERE workspace=$1 AND target_key=$2 LIMIT 1",
                &[&self.workspace.as_str(), &key],
            )?
            .is_some()
        {
            return refuse("approval_used");
        }
        Ok(())
    }
    // This is a local observation of the consumption gate, never an outbox
    // producer. A project request cannot sign a decision or supply a target.
    pub(in crate::project) fn consume_trial(
        &mut self,
        r: Consumption,
        serial: u64,
    ) -> Result<Value> {
        if r.action == Purpose::Develop || self.simulated()? {
            return refuse("not_ready");
        }
        let c = self.work_card(&r.order, r.action, None)?;
        if c.bundle.get("publication").is_some() {
            return refuse("not_approved");
        }
        if c.hash != r.digest || c.serial != sql_number(serial)? {
            return refuse("target_mismatch");
        }
        if !c.approved()? || c.bundle["origin"] != "fixture" {
            return refuse("not_approved");
        }
        if c.consumed.is_empty() {
            self.unused_trial(&c.bundle)?;
        }
        let effect = r.effect.as_str();
        if c.consumed.iter().any(|k| k == effect) {
            return refuse("approval_used");
        }
        if r.action.effects().get(c.consumed.len()) != Some(&effect) {
            return refuse("action_not_allowed");
        }
        let key = c.bundle["target_key"].as_str().ok_or(Error::CorruptData)?;
        let ws = self.workspace.as_str();
        let seq = c.events.len() as i32;
        if r.action==Purpose::Merge && !self.tx.query_one("SELECT recorded+interval '900 seconds'>clock_timestamp() FROM clade.work_reviews WHERE workspace=$1 AND digest=$2 AND seq=$3", &[&ws,&r.digest,&seq])?.get::<_,bool>(0){return refuse("approval_expired");}
        if self.tx.execute("INSERT INTO clade.work_grants(workspace,digest,effect,seq,target_key) VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",&[&ws,&r.digest,&effect,&seq,&key])?!=1{return refuse("approval_used");}
        if self.now()? >= decode::<u64>(c.bundle["expires_at"].clone())? {
            return refuse("approval_expired");
        }
        Ok(
            json!({"action":r.action,"digest":r.digest,"effect":effect,"origin":"fixture","outbound":false}),
        )
    }
}
