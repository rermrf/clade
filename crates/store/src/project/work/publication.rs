//! One durable marker per effect. The worker may be restarted between the
//! marker and the response; only reconciliation can fill an existing marker.
mod cards;
pub(super) mod inspection;
mod permits;
pub(super) mod route;
mod shipment;
use route::Route;
pub(super) mod git;
mod proof;
mod provider;
use super::*;
use crate::{Store, audit, knowledge::hash, lock_gate};
use clade_engine::{
    RepositoryId,
    delivery::sha256,
    project::{
        AcceptanceSpec, Inputs, ProjectProfile, Record, Reference as Ref, Registry, Stage, Subject,
    },
};
use git::Material;
use provider::Endpoint;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Command {
    pub order: RunId,
    pub reference: String,
    op: Op,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    approval: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous: Option<String>,
    #[cfg(feature = "delivery-lab")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lab: Option<permits::driver::Injection>,
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Op {
    Materialize,
    Review,
    Verify,
    PublishRef,
    CreatePr,
    Snapshot,
    Ci,
    Evidence,
    Authorize,
    Merge,
    Build,
    Stage,
    PostMerge,
    PlanPostMerge,
    PlanPromote,
    PlanRollback,
    Promote,
    Rollback,
    Reconcile,
    History,
    Check,
}
impl Op {
    fn name(self) -> &'static str {
        match self {
            Self::Materialize => "materialize",
            Self::Review => "review",
            Self::Verify => "verify",
            Self::PublishRef => "publish_ref",
            Self::CreatePr => "create_pr",
            Self::Snapshot => "snapshot",
            Self::Ci => "ci",
            Self::Evidence => "evidence",
            Self::Authorize => "authorize",
            Self::Merge => "merge",
            Self::Build => "build",
            Self::Stage => "stage",
            Self::PostMerge => "post_merge",
            Self::PlanPostMerge => "plan_post_merge",
            Self::PlanPromote => "plan_promote",
            Self::PlanRollback => "plan_rollback",
            Self::Promote => "promote",
            Self::Rollback => "rollback",
            Self::Reconcile => "reconcile",
            Self::History => "history",
            Self::Check => "check",
        }
    }
    fn purpose(self) -> Option<Purpose> {
        match self {
            Self::PublishRef | Self::CreatePr => Some(Purpose::SubmitPr),
            Self::Authorize => Some(Purpose::Merge),
            _ => None,
        }
    }
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Binding {
    repository_id: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_ref: Option<EventId>,
    installation: i64,
    owner: EventId,
    repository: RepositoryId,
    gateway: String,
    local_port: u16,
    checker_port: u16,
    author_id: u64,
    reviewer_id: u64,
    check_app: u64,
    protection: String,
    preview: EventId,
    build_policy: String,
    // SHA-256 fingerprints only. The review and verification services have
    // different credentials and never give them to the checked program.
    review_key: String,
    verify_key: String,
    read_key: String,
    ref_key: String,
    pr_key: String,
    ci_key: String,
    review_proof: String,
    verify_proof: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    merge_proof: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    merge_actor: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    delivery: Option<shipment::Services>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    live: Option<route::Trust>,
}
fn text(v: &Value) -> Result<&str> {
    v.as_str()
        .filter(|s| !s.is_empty() && !s.contains('\0'))
        .ok_or_else(|| invalid("invalid_publication"))
}
fn require(ok: bool, code: &str) -> Result<()> {
    if !ok {
        return refuse(code);
    }
    Ok(())
}
fn sum(domain: &str, v: &impl Serialize) -> Result<String> {
    digest(domain, v).map_err(invalid)
}

struct State {
    binding: Route,
    execution_end: u64,
    grant: String,
    dev: Value,
    reference: String,
    change: Value,
    material: Material,
    facts: Value,
    proposal: Option<Value>,
    evidence: Option<Value>,
    stopped: bool,
    reg: Record<Registry>,
    profile: Record<ProjectProfile>,
    spec: Record<AcceptanceSpec>,
}
impl State {
    fn fact(&self, op: Op) -> Result<&Value> {
        let v = &self.facts[op.name()];
        require(v.is_object(), "not_ready")?;
        Ok(v)
    }
    fn proposal(&self) -> Result<&Value> {
        self.proposal
            .as_ref()
            .ok_or_else(|| invalid("proposal_required"))
    }
    fn evidence(&self) -> Result<&Value> {
        self.evidence
            .as_ref()
            .ok_or_else(|| invalid("evidence_required"))
    }
    fn branch(&self) -> String {
        format!("clade/{}", self.reference)
    }
    fn round(&self) -> i64 {
        self.proposal
            .as_ref()
            .and_then(|q| q["serial"].as_i64())
            .unwrap_or(0)
    }
    fn id(&self, op: Op) -> Result<String> {
        if op == Op::Ci {
            return sum("pr_check", self.proposal()?);
        }
        if matches!(self.binding, Route::Local(_)) {
            require(
                matches!(op, Op::Materialize | Op::Review | Op::Verify),
                "publication_disabled",
            )?;
            return sum(
                "local_intent",
                &(
                    &self.dev["workspace"],
                    &self.dev["repo_id"],
                    &self.dev["order"],
                    &self.reference,
                    &self.dev["scope_digest"],
                    op.name(),
                ),
            );
        }
        sum(
            "publication_intent",
            &json!({"repository":self.binding.hosted()?.repository_id,"change":self.reference,"action":op.name(),"order":self.dev["order"],"branch":self.branch(),"base":self.dev["base"],"target":"main"}),
        )
    }
    fn pr_body(&self) -> Result<Value> {
        Ok(
            json!({"title":format!("Clade {}",text(&self.dev["order"])?),"head":self.branch(),"base":"main","body":format!("Change: {}\nClade-Intent: {}",self.reference,self.id(Op::CreatePr)?)}),
        )
    }
    fn subject(&self) -> Result<Subject> {
        decode(self.change["body"]["subject"].clone())
    }
    fn file_facts(&self) -> Result<Value> {
        let files=self.change["body"]["entries"].as_array().ok_or(Error::CorruptData)?.iter().map(|e|json!({"path":e["path"],"op":e["op"],"mode":e["mode"],"blob":e["after"]["blob_oid"],"sha256":e["after"]["sha256"]})).collect::<Vec<_>>();
        Ok(Value::Array(files))
    }
    fn commit(&self) -> Result<&Value> {
        self.fact(Op::Materialize)
    }
    fn binding_hash(&self) -> Result<String> {
        self.binding.hash()
    }
    fn fresh(&self, now: u64, op: Op) -> Result<()> {
        if matches!(op, Op::Ci | Op::Evidence | Op::Authorize) {
            require(!self.stopped, "stale_proposal")?;
        }
        if matches!(op, Op::Materialize | Op::Review) {
            return Ok(());
        }
        let review = self.fact(Op::Review)?;
        require(review["blocking"] == false, "review_blocked")?;
        if op == Op::Verify {
            return Ok(());
        }
        let checked = self.fact(Op::Verify)?;
        require(
            checked["valid_until_ms"]
                .as_u64()
                .is_some_and(|end| end > now),
            "evidence_expired",
        )?;
        if matches!(op, Op::Evidence | Op::Authorize) {
            require(
                self.fact(Op::Ci)?["valid_until_ms"]
                    .as_u64()
                    .is_some_and(|end| end > now),
                "evidence_expired",
            )?;
        }
        Ok(())
    }
    fn request(&self, op: Op, now: u64) -> Result<Value> {
        let mut req = json!({"schema":"clade.publication.v1","order":self.dev["order"],"reference":self.reference,"binding":self.binding_hash()?,"intent":self.id(op)?,"action":op.name(),"started_ms":now,"expires_ms":self.dev["expires_at"],"base":self.dev["base"],"scope":self.dev["scope_digest"],"consumed":self.change["body"]["consumed_context_ref"]});
        if op != Op::Materialize {
            let h = self.commit()?;
            req["head"] = h["head"].clone();
            req["tree"] = h["tree"].clone();
            req["diff"] = h["diff"].clone();
        }
        match op {
            Op::Materialize | Op::Verify | Op::Review => {
                req["service"] = self.dev["scope"]["after_seal"][op.name()].clone()
            }
            Op::Ci => {
                req["service"] = self.dev["scope"]["after_seal"]["verify"].clone();
                req["proposal"] = self.proposal()?.clone();
            }
            Op::PublishRef | Op::CreatePr => {
                req["files"] = self.file_facts()?;
                req["branch"] = json!(self.branch());
                req["pr"] = self.pr_body()?;
            }
            _ => return refuse("invalid_operation"),
        }
        if matches!(op, Op::Verify | Op::Ci) {
            if let Some(package) = &self.reg.body.inspection_package {
                req["inspection_package"] = json!(package);
                req["paths"] = self.commit()?["paths"].clone();
            }
            if let Some(suite) = &self.profile.body.selected.toolchain.processors {
                use clade_engine::project::{
                    candidate::Upload,
                    processor::{CheckGrant, projected},
                };
                if op == Op::Verify && self.dev["scope"]["model_permit"]["delivery"].is_object() {
                    // delivery-verify produces one independently observed process.
                    // Do not consume a one-shot intent for a different contract.
                    let mut checks = self
                        .spec
                        .body
                        .criteria
                        .iter()
                        .filter(|c| c.stages.contains(&Stage::Candidate));
                    require(
                        checks
                            .next()
                            .is_some_and(|c| c.rule.check == suite.test.component())
                            && checks.next().is_none(),
                        "unsupported_candidate_suite",
                    )?;
                }
                let checked = self.commit()?;
                let plan = &self.dev["scope"]["editor"];
                let inputs = self
                    .material
                    .edits
                    .iter()
                    .map(Upload::from)
                    .collect::<Vec<_>>();
                let grant = CheckGrant {
                    black_box: self.dev["scope"]["model_permit"]["experiment"]["suite"]
                        .as_str()
                        .map(str::to_owned),
                    invocation: self.id(op)?,
                    principal: self.reg.body.issuer.clone(),
                    grant: self.grant.clone(),
                    plan_digest: digest_version("check_plan", plan, 2).map_err(invalid)?,
                    profile: self.profile.reference().map_err(invalid)?,
                    acceptance: self.spec.reference().map_err(invalid)?,
                    head: decode(checked["head"].clone())?,
                    tree: decode(checked["tree"].clone())?,
                    commit_sha256: hash(text(&checked["commit"])?.as_bytes()),
                    diff: if self.dev["scope"]["mode"] == "local" {
                        Some(decode(checked["diff"].clone())?)
                    } else {
                        None
                    },
                    assertions: if self.dev["scope"]["mode"] == "local" {
                        decode(self.dev["scope"]["local_services"]["assertions"].clone())?
                    } else {
                        Default::default()
                    },
                    manifest: projected(suite, &self.material.base, &inputs).map_err(invalid)?,
                    issued_ms: now,
                    deadline_ms: if op == Op::Ci && self.dev["origin"] == "live" {
                        decode::<u64>(self.dev["expires_at"].clone())?
                            .min(now + u64::from(suite.test_ms()))
                    } else {
                        self.execution_end.min(now + u64::from(suite.test_ms()))
                    },
                };
                req["verification_grant"] = json!(grant);
                req["processors"] = json!(suite);
            }
            req["inputs"] = json!(self.inputs(op)?);
            req["spec"] = json!(self.spec.body);
            req["issuer"] = json!({"principal":self.reg.body.issuer,"registry_rev":self.reg.rev,"verifier_digest":self.reg.body.verifier_digest});
        }
        if op == Op::Review {
            req["paths"] = self.commit()?["paths"].clone();
            req["spec"] = json!(self.spec.body);
        }
        Ok(req)
    }
}

impl Context<'_, '_> {
    // Include time consumed before sealing. Only a separately signed
    // forensic grant has its own start time; replay uses the stored instant.
    fn execution_end(&mut self, dev: &Value, grant: &str) -> Result<u64> {
        let expires = decode::<u64>(dev["expires_at"].clone())?;
        if !dev["scope"]["processors_digest"].is_string() {
            return Ok(expires);
        }
        let start:i64=self.tx.query_one("SELECT floor(extract(epoch FROM recorded)*1000)::bigint
            FROM clade.work_grants WHERE workspace=$1 AND digest=$2 AND effect IN ('activate','forensics')",
            &[&self.workspace.as_str(),&grant])?.get(0);
        let seconds = decode::<u64>(dev["scope"]["budget"]["seconds"].clone())?;
        Ok(expires.min((start as u64).saturating_add(seconds.saturating_mul(1000))))
    }
    fn publication_binding(&mut self, repo: &RepositoryId) -> Result<Binding> {
        let row=self.tx.query_opt("SELECT repository_id,config FROM clade.publication_bindings WHERE workspace=$1 AND repo_id=$2",&[&self.workspace.as_str(),&repo.as_str()])?.ok_or_else(||invalid("publication_disabled"))?;
        let policy: Binding = from_record(row.get(1))?;
        policy.validate(row.get(0))?;
        Ok(policy)
    }
    fn publication_state(&mut self, order: &RunId, reference: &str) -> Result<State> {
        self.load_state(order, reference, true)
    }
    fn local_state(&mut self, order: &RunId, reference: &str) -> Result<State> {
        self.load_state(order, reference, false)
    }
    fn state_for(&mut self, order: &RunId, reference: &str, op: Op) -> Result<State> {
        if matches!(op, Op::Materialize | Op::Verify | Op::Review) {
            self.local_state(order, reference)
        } else {
            self.publication_state(order, reference)
        }
    }
    fn load_state(&mut self, order: &RunId, reference: &str, outbound: bool) -> Result<State> {
        self.load_for_delivery(order, reference, outbound, false)
    }
    fn load_for_delivery(
        &mut self,
        order: &RunId,
        reference: &str,
        outbound: bool,
        historical: bool,
    ) -> Result<State> {
        require(sha256(reference) && !self.simulated()?, "invalid_reference")?;
        let c = self.work_card(order, Purpose::Develop, None)?;
        require(
            (if historical {
                c.accepted()?
            } else {
                c.approved()?
            }) && (c.bundle["origin"] != "live"
                || (c.bundle["scope"]["mode"] == "local"
                    && (!outbound || c.bundle["scope"]["model_permit"]["delivery"].is_object())))
                && c.bundle["scope"]["editor"].is_object(),
            "not_approved",
        )?;
        let dev = c.bundle;
        let repo = decode(dev["repo_id"].clone())?;
        let binding = self.route(&dev, outbound)?;
        if outbound && binding.hosted()?.delivery.is_some() {
            require(
                dev["scope"]["model_permit"]["experiment"].is_null()
                    && dev["scope"]["model_permit"]["admission_only"] != true,
                "ineligible",
            )?;
        }
        let local = matches!(binding, Route::Local(_));
        let reg = self.registry(&repo)?;
        let profile = self.current_profile(&decode::<Ref>(dev["profile"].clone())?, &reg)?;
        let (spec, status) = self.acceptance(&decode(dev["acceptance"].clone())?)?;
        require(
            status == "frozen"
                && [Stage::Candidate, Stage::Pr]
                    .iter()
                    .filter(|s| !local || **s == Stage::Candidate)
                    .all(|stage| {
                        profile
                            .body
                            .selected
                            .handlers
                            .iter()
                            .any(|h| h.stage == *stage)
                    }),
            "missing_check",
        )?;
        for (role, id) in [("materialize", "materialize"), ("review", "review")] {
            require(
                dev["scope"]["after_seal"][role]["handler"]
                    == json!(clade_engine::project::candidate::component(id)),
                "unsupported_handler",
            )?;
        }
        if let Some(suite) = &profile.body.selected.toolchain.processors {
            suite.validate(&profile.body.selected).map_err(invalid)?;
            require(
                dev["scope"]["after_seal"]["verify"]["handler"] == json!(suite.verify.component())
                    && dev["scope"]["processors_digest"] == suite.fingerprint().map_err(invalid)?,
                "unsupported_handler",
            )?;
        } else {
            require(
                dev["scope"]["after_seal"]["verify"]["handler"]
                    == json!(clade_engine::project::candidate::component("checker")),
                "unsupported_handler",
            )?;
            require(
                profile
                    .body
                    .selected
                    .handlers
                    .iter()
                    .filter(|h| matches!(h.stage, Stage::Candidate | Stage::Pr))
                    .all(|h| {
                        h.component == clade_engine::project::candidate::component("checker")
                            && h.params.is_empty()
                            && h.parameter_schema.as_str() == "fixed"
                    }),
                "unsupported_handler",
            )?;
        }
        let (base, edits, record) = self.sealed_files(&dev, reference)?;
        let original = dev["restricted"]
            .get("original")
            .and_then(Value::as_str)
            .unwrap_or(&c.hash);
        require(
            record["body"]["development_grant"] == original
                && record["body"]["scope_ref"] == dev["scope_digest"]
                && (dev.get("restricted").is_none() || dev["restricted"]["reference"] == reference),
            "target_mismatch",
        )?;
        let ws = self.workspace.as_str();
        let row = if local {
            None
        } else {
            self.tx.query_opt("SELECT q.record,q.digest,e.record,x.reason IS NOT NULL FROM clade.proposals q LEFT JOIN clade.proposal_evidence e ON (e.workspace,e.reference,e.q)=(q.workspace,q.reference,q.digest) LEFT JOIN clade.proposal_stops x ON (x.workspace,x.reference,x.q)=(q.workspace,q.reference,q.digest) WHERE q.workspace=$1 AND q.reference=$2 ORDER BY q.serial DESC LIMIT 1",&[&ws,&reference])?
        };
        let proposal: Option<Value> = row.as_ref().map(|r| r.get(0));
        let evidence = row.as_ref().and_then(|r| r.get(2));
        let stopped = row.as_ref().is_some_and(|r| r.get(3));
        let round = proposal
            .as_ref()
            .and_then(|p| p["serial"].as_i64())
            .unwrap_or(0);
        let mut facts = json!({});
        for r in self.tx.query("SELECT action,result,digest,request,applied_ms FROM clade.publication_intents JOIN clade.publication_receipts USING(workspace,intent) WHERE workspace=$1 AND reference=$2 AND round IN (0,$3) AND (NOT $4 OR action IN ('materialize','review','verify'))",&[&ws,&reference,&round,&local])?{
            let value:Value=r.get(1);require(sum("publication_receipt",&value)?==r.get::<_,&str>(2),"invalid_receipt")?;
            let action=r.get::<_,&str>(0);
            if outbound && dev["scope"]["mode"]=="local" && (matches!(action,"review"|"verify")
                || (dev["origin"]=="live" && action=="ci")){
                self.verify_envelope(&repo,&r.get(3),&value,r.get(4))?;
            }
            facts[action]=value;
        }
        let state = State {
            stopped,
            binding,
            execution_end: self.execution_end(&dev, &c.hash)?,
            grant: c.hash,
            dev,
            reference: reference.into(),
            change: record.clone(),
            material: Material {
                base,
                edits,
                record,
            },
            facts,
            proposal,
            evidence,
            reg,
            profile,
            spec,
        };
        require(
            historical || self.now()? < decode(state.dev["expires_at"].clone())?,
            "approval_expired",
        )?;
        if outbound && state.binding.hosted()?.delivery.is_some() {
            state.delivery_ready()?;
            if state.dev["origin"] == "live" {
                self.delivery_provenance(&state.dev, &state.change["body"])?;
                require(
                    historical
                        || self.now()?
                            < decode(state.dev["scope"]["model_permit"]["expires_ms"].clone())?,
                    "model_capability_denied",
                )?;
                require(
                    state.change["schema"] == 2
                        && state.dev["base"] == state.change["body"]["subject"]["base"]
                        && state.commit()?["tree"] == state.change["body"]["candidate_tree"]
                        && state.commit()?["diff"] == state.change["body"]["diff_digest"],
                    "target_mismatch",
                )?;
                require(
                    state.facts["review"]["blocking"] == false
                        && state.facts["verify"]["record"].is_object()
                        && state.facts["verify"]["historical"] != true
                        && state.facts["review"]["historical"] != true,
                    "ineligible",
                )?;
            }
        }
        Ok(state)
    }
    pub(in crate::project) fn publication_status(
        &mut self,
        order: &RunId,
        reference: &str,
    ) -> Result<Value> {
        let s = self.local_state(order, reference)?;
        if matches!(s.binding, Route::Local(_)) {
            return Ok(
                json!({"reference":reference,"mode":"local","origin":s.dev["origin"],"facts":s.facts,"outbound":false}),
            );
        }
        let permit = self.permit_status(reference, None)?;
        let mut v = json!({"reference":reference,"facts":s.facts,"proposal":s.proposal,"evidence":s.evidence,"outbound":false});
        if let Some(p) = permit {
            v["permit"] = p;
        }
        Ok(v)
    }
}

impl Store {
    fn publication_lock<T>(
        &mut self,
        work: impl FnOnce(&mut Context<'_, '_>) -> Result<T>,
    ) -> Result<T> {
        self.publication_tx(false, work)
    }
    fn publication_tx<T>(
        &mut self,
        check_only: bool,
        work: impl FnOnce(&mut Context<'_, '_>) -> Result<T>,
    ) -> Result<T> {
        require(!self.simulation, "publication_disabled")?;
        let mut tx = Self::transaction(&mut self.client)?;
        lock_gate(&mut tx, self.workspace.as_str(), false, check_only)?;
        let id = uuid::Uuid::new_v4().to_string();
        let value = work(&mut Context {
            tx: &mut tx,
            workspace: &self.workspace,
            request: &id,
        })?;
        tx.commit()?;
        Ok(value)
    }
    pub(crate) fn publication_preflight(
        &mut self,
        v: Vote,
        reference: &str,
        account: &str,
        role: Role,
    ) -> Result<()> {
        if matches!(v.action, Purpose::Promote | Purpose::Rollback) {
            let (s, r) = self.publication_lock(|c| {
                c.work_vote(&v, account, role, None)?;
                let card = c.work_card(&v.order, v.action, None)?;
                require(
                    card.hash == v.digest
                        && card.bundle["publication"] == reference
                        && card.bundle["shipment"].is_object(),
                    "stale_card",
                )?;
                Ok((
                    c.load_for_delivery(&v.order, reference, true, true)?,
                    card.bundle["shipment"].clone(),
                ))
            })?;
            self.check_release(&s, &r)?;
            return Ok(());
        }
        let (s, op) = self.publication_lock(|c| {
            c.work_vote(&v, account, role, None)?;
            let card = c.work_card(&v.order, v.action, None)?;
            require(
                card.hash == v.digest && card.bundle["publication"] == reference,
                "stale_card",
            )?;
            if card.bundle["post_merge"].is_object() {
                return Ok((
                    c.load_for_delivery(&v.order, reference, true, true)?,
                    Op::PostMerge,
                ));
            }
            let op = if v.action == Purpose::Merge {
                Op::Authorize
            } else if card.bundle.get("confirmed_ref").is_some() {
                Op::CreatePr
            } else {
                Op::PublishRef
            };
            Ok((c.publication_state(&v.order, reference)?, op))
        })?;
        if op == Op::PostMerge {
            self.check_closed(&s)?;
        } else {
            self.observe(&s, op)?;
        }
        Ok(())
    }
    fn observe(&mut self, s: &State, op: Op) -> Result<Value> {
        let result = Endpoint::new(s)?.current(s, op);
        if let Err(Error::Refused(reason)) = &result
            && let Some(q) = &s.proposal
            && matches!(op, Op::Authorize | Op::Ci | Op::Snapshot | Op::Evidence)
            && (matches!(
                reason["error"].as_str(),
                Some("base_mismatch" | "ref_conflict" | "pr_conflict" | "file_mismatch")
            ) || (s.evidence.is_some()
                && matches!(
                    reason["error"].as_str(),
                    Some("untrusted_check" | "missing_review" | "stale_evidence")
                )))
        {
            let id = sum("proposal", q)?;
            self.publication_lock(|c|{
                let ws=c.workspace.as_str();
                c.tx.execute("INSERT INTO clade.proposal_stops VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING",&[&ws,&s.reference,&id,&text(&reason["error"]) ?])?;
                c.tx.execute("INSERT INTO clade.work_withdrawals(workspace,digest,reason) SELECT workspace,digest,'stale_proposal' FROM clade.work_orders WHERE workspace=$1 AND bundle#>>'{target,proposal}'=$2 ON CONFLICT DO NOTHING",&[&ws,&id])?;
                Ok(())
            })?;
        }
        result
    }
    pub fn publication(&mut self, cmd: Command) -> Result<Value> {
        let result = self.drive(&cmd);
        if let Err(Error::Refused(reason)) = &result {
            self.publication_tx(
                matches!(cmd.op, Op::Check | Op::Reconcile | Op::History),
                |c| {
                    audit(
                        c.tx,
                        c.workspace.as_str(),
                        c.request,
                        &json!({"publication":cmd.op.name(),"order":cmd.order}),
                        reason,
                    )
                },
            )?;
        }
        result
    }
    fn drive(&mut self, cmd: &Command) -> Result<Value> {
        let op = cmd.op;
        if matches!(
            op,
            Op::Merge
                | Op::Build
                | Op::Stage
                | Op::PostMerge
                | Op::PlanPostMerge
                | Op::PlanPromote
                | Op::PlanRollback
                | Op::Promote
                | Op::Rollback
                | Op::Reconcile
                | Op::History
        ) {
            return self.ship(cmd);
        }
        require(
            sha256(&cmd.reference) && (op.purpose().is_some() == cmd.approval.is_some()),
            "invalid_input",
        )?;
        require(
            cmd.previous.is_none() || matches!(op, Op::Snapshot | Op::Check),
            "invalid_input",
        )?;
        #[cfg(feature = "delivery-lab")]
        if let Some(input) = &cmd.lab {
            return self.exercise(cmd, input);
        }
        if op == Op::Check {
            if let Some(p) = self.publication_tx(true, |c| c.check_merge_permit(cmd))? {
                return Ok(p);
            }
            return self.recover(cmd);
        }
        let s = self.publication_lock(|c| {
            let s = c.state_for(&cmd.order, &cmd.reference, op)?;
            if op.purpose().is_some() {
                let card = c.approval(&s, cmd, op)?;
                if op == Op::Authorize {
                    require(card.consumed.is_empty(), "approval_used")?;
                }
            }
            if matches!(op, Op::Snapshot | Op::Ci | Op::Evidence | Op::Authorize) {
                c.submitted(&s)?;
            }
            if s.facts[op.name()].is_object() {
                return Ok(s);
            }
            s.fresh(c.now()?, op)?;
            require(c.sent(&cmd.reference, op)?.is_none(), "possibly_sent")?;
            if let Some(previous) = &cmd.previous {
                require(
                    sum("proposal", s.proposal()?)? == *previous && s.round() < 32,
                    "stale_proposal",
                )?;
                c.ensure_replaceable(&s)?;
            }
            Ok(s)
        })?;
        if let Some(result) = s.facts.get(op.name()) {
            return Ok(result.clone());
        }
        let remote = Endpoint::new(&s)?;
        let observation = if matches!(
            op,
            Op::Snapshot | Op::Evidence | Op::Authorize | Op::PublishRef | Op::CreatePr | Op::Ci
        ) {
            Some(self.observe(&s, op)?)
        } else {
            None
        };
        if matches!(op, Op::Snapshot | Op::Evidence | Op::Authorize) {
            return self.publication_lock(|c|{
                let current=c.same_state(cmd,&s,op)?;
                let mut observation=observation.ok_or(Error::CorruptData)?;
                let ws=c.workspace.as_str();
                let value=match op {
                    Op::Snapshot=>{
                        if cmd.previous.is_some(){
                            require(current.proposal==s.proposal,"stale_proposal")?;
                            c.ensure_replaceable(&current)?;
                            observation["serial"]=json!(s.round()+1);
                            c.close_application(&s.reference)?;
                            c.stop_work(&cmd.order,Purpose::Merge,"new_proposal")?;
                        }
                        let q=sum("proposal",&observation)?;
                        let n=observation["number"].as_i64().ok_or(Error::CorruptData)?;
                        c.tx.execute("INSERT INTO clade.proposal_links VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING",&[&ws,&s.reference,&s.binding.hosted()?.repository_id,&n])?;
                        require(c.tx.query_opt("SELECT 1 FROM clade.proposal_links WHERE workspace=$1 AND reference=$2 AND number=$3",&[&ws,&s.reference,&n])?.is_some(),"proposal_conflict")?;
                        let inserted=c.tx.execute("INSERT INTO clade.proposals VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",&[&ws,&s.reference,&observation["serial"].as_i64(),&observation,&q])?;
                        require(inserted==1 || current.proposal.as_ref()==Some(&observation),"proposal_conflict")?;
                        json!({"proposal":q,"number":n})
                    }
                    Op::Evidence=>{
                        let hash=sum("pr_evidence",&observation)?;
                        let inserted=c.tx.execute("INSERT INTO clade.proposal_evidence VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",&[&ws,&s.reference,&observation,&hash,&text(&observation["q"])?])?;
                        require(inserted==1 || current.evidence.as_ref()==Some(&observation),"evidence_conflict")?;
                        json!({"evidence":hash})
                    }
                    Op::Authorize=>c.issue_permit(&current,cmd,&observation)?,
                    _=>return Err(Error::CorruptData),
                };
                c.note(op,&s.reference,&value)?;Ok(value)
            });
        }
        if op == Op::Materialize {
            git::preflight(&s.reference)?;
        } else {
            remote.preflight(op)?;
        }
        // Read-only gate before consuming the one-shot verification intent.
        // A signed receipt must later cover this exact independent report.
        let inspected = if op == Op::Verify && s.reg.body.inspection_package.is_some() {
            let ready = remote.call(op, &format!("/ready/{}", s.reference), None)?;
            let mut subject = s.commit()?.clone();
            subject["reference"] = json!(s.reference);
            inspection::check(&s.reg, &subject, &ready["inspection"], "candidate")?;
            Some(ready["inspection"].clone())
        } else {
            None
        };
        let request=self.publication_lock(|c|{
            let current=c.same_state(cmd,&s,op)?;
            require(c.sent(&s.reference,op)?.is_none(),"possibly_sent")?;
            let mut request=current.request(op,c.now()?)?;
            if let Some(value)=inspected {
                inspection::check(&current.reg,&request,&value,"candidate")?;
                request["inspection"]=value;
            }
            if let Some(g)=request.get("verification_grant"){
                require(decode::<u64>(g["deadline_ms"].clone())?>c.now()?.saturating_add(6000),"insufficient_time")?;
            }
            let approval=if op.purpose().is_some(){
                let hash=c.consume(&current,cmd,op)?;
                let end:i64=c.tx.query_one("SELECT (bundle->>'expires_at')::bigint FROM clade.work_orders WHERE workspace=$1 AND digest=$2",&[&c.workspace.as_str(),&hash])?.get(0);
                request["expires_ms"]=json!(end);hash
            }else{current.grant};
            require(c.now()?<decode(request["expires_ms"].clone())?,"approval_expired")?;
            let key=text(&request["intent"])?;
            require(c.tx.execute("INSERT INTO clade.publication_intents(workspace,reference,action,intent,approval,request,round) VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING",&[&c.workspace.as_str(),&s.reference,&op.name(),&key,&approval,&request,&(if op==Op::Ci{s.round()}else{0})])?==1,"possibly_sent")?;
            c.note(op,&s.reference,&json!({"possibly_sent":key}))?;
            Ok(request)
        })?;
        let (result, applied) = if op == Op::Materialize {
            (s.material.materialize(&request, false)?, None)
        } else {
            if remote.send(&s, op, &request).is_err() {
                return refuse("outcome_unknown");
            }
            let (reply, ms) = remote
                .receipt(op, &request)
                .map_err(|_| invalid("outcome_unknown"))?;
            (reply, Some(ms))
        };
        if matches!(op, Op::PublishRef | Op::CreatePr) {
            return self.record_external(
                cmd,
                op,
                &request,
                (result, applied.ok_or(Error::CorruptData)?),
                None,
            );
        }
        self.accept(cmd, &s, op, &request, result, applied)
    }
    fn recover(&mut self, cmd: &Command) -> Result<Value> {
        // Check is query-only against the provider. A marker is never erased.
        let (binding,origin,op,req,frozen)=self.publication_tx(true,|c|{
            let ws=c.workspace.as_str();
            let row=c.tx.query_opt("SELECT i.action,i.request,w.repo_id,w.bundle FROM clade.publication_intents i JOIN clade.work_orders w ON i.workspace=w.workspace AND i.approval=w.digest LEFT JOIN clade.publication_receipts r ON r.workspace=i.workspace AND r.intent=i.intent WHERE i.workspace=$1 AND i.reference=$2 AND r.intent IS NULL ORDER BY i.sent_at LIMIT 1",&[&ws,&cmd.reference])?.ok_or_else(||invalid("not_pending"))?;
            let op:Op=decode(json!(row.get::<_,&str>(0)))?;
            let req:Value=row.get(1);
            require(req["order"]==cmd.order.as_str(),"target_mismatch")?;
            let dev:Value=row.get(3);
            let binding=c.route(&dev,!matches!(op,Op::Materialize|Op::Review|Op::Verify))?;
            require(req["binding"]==binding.hash()?,"target_mismatch")?;
            let frozen:bool=c.tx.query_one("SELECT frozen FROM clade.snapshot_gate WHERE workspace=$1",&[&ws])?.get(0);
            Ok((binding,dev["origin"].clone(),op,req,frozen))
        })?;
        if matches!(op, Op::PublishRef | Op::CreatePr) {
            // Reconciliation of an external fact requires the isolated read
            // role and original binding, not a still-active business grant.
            let result = Endpoint::connect(&binding, &origin)?.receipt(op, &req)?;
            return self.record_external(cmd, op, &req, result, None);
        }
        if frozen && op == Op::Materialize {
            let material = self.publication_tx(true, |c| c.restore_material(&cmd.reference))?;
            let result = material.materialize(&req, true)?;
            let observed = self.publication_tx(true, |c| c.now())?;
            self.record_external(cmd, op, &req, (result, observed), None)?;
            return Ok(json!({"observed":true,"historical":true}));
        }
        if frozen && matches!(op, Op::Review | Op::Verify | Op::Ci) {
            let (reply, ms) = Endpoint::connect(&binding, &origin)?.receipt(op, &req)?;
            self.publication_tx(true, |c| c.replay_proof(&req, &reply, ms))?;
            let historical = json!({"historical":true,"proof":sum(if op==Op::Review{"review_proof"}else{"evidence_proof"},&reply)?,"valid_until_ms":0});
            return self.record_external(cmd, op, &req, (historical, ms), Some(&reply));
        }
        let active = self.publication_lock(|c| {
            let s = c.state_for(&cmd.order, &cmd.reference, op)?;
            if op == Op::Ci {
                c.submitted(&s)?;
                s.fresh(c.now()?, op)?;
            }
            Ok(s)
        });
        if op == Op::Ci && matches!(active, Err(Error::Refused(_) | Error::Unauthorized)) {
            let (proof, ms) = Endpoint::connect(&binding, &origin)?.receipt(op, &req)?;
            self.publication_tx(true, |c| c.replay_proof(&req, &proof, ms))?;
            require(
                proof["body"]["app"] == binding.hosted()?.check_app
                    && proof["body"]["check_id"].as_u64().is_some_and(|n| n > 0),
                "untrusted_check",
            )?;
            let historical = json!({"historical":true,"proof":sum("evidence_proof",&proof)?,"check_id":proof["body"]["check_id"],"valid_until_ms":0});
            return self.record_external(cmd, op, &req, (historical, ms), Some(&proof));
        }
        let s = active?;
        let (result, applied) = if op == Op::Materialize {
            (s.material.materialize(&req, true)?, None)
        } else {
            let (reply, ms) = Endpoint::new(&s)?.receipt(op, &req)?;
            (reply, Some(ms))
        };
        self.accept(cmd, &s, op, &req, result, applied)
    }
    fn record_external(
        &mut self,
        cmd: &Command,
        op: Op,
        req: &Value,
        (result, ms): (Value, u64),
        proof: Option<&Value>,
    ) -> Result<Value> {
        self.publication_tx(cmd.op==Op::Check,|c|{
            let id=text(&req["intent"])?;
            require(c.sent(&cmd.reference,op)?.as_ref()==Some(req),"receipt_conflict")?;
            let applied=c.applied(id,Some(ms))?;
            let digest=sum("publication_receipt",&result)?;
            let inserted=c.tx.execute("INSERT INTO clade.publication_receipts(workspace,intent,result,digest,applied_ms) VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",&[&c.workspace.as_str(),&id,&result,&digest,&applied])?;
            if inserted==0 {
                let prior:String=c.tx.query_one("SELECT digest FROM clade.publication_receipts WHERE workspace=$1 AND intent=$2",&[&c.workspace.as_str(),&id])?.get(0);
                require(prior==digest,"receipt_conflict")?;
            }
            if inserted==1 && let Some(envelope)=proof { c.archive_proof(&cmd.reference,id,envelope)?; }
            c.note(op,&cmd.reference,&json!({"intent":id,"observed":digest}))?;
            // No new permission is created. Do not echo private facts on a hold.
            if crate::has_holds(c.tx,c.workspace.as_str())?{return Ok(json!({"observed":true,"intent":id}));}
            Ok(result)
        })
    }
    fn accept(
        &mut self,
        cmd: &Command,
        s: &State,
        op: Op,
        req: &Value,
        reply: Value,
        applied: Option<u64>,
    ) -> Result<Value> {
        self.publication_lock(|c|{
            let current=c.same_state(cmd,s,op)?;
            let now=c.now()?;
            let id=text(&req["intent"])?;
            let applied=c.applied(id,applied)?;
            let expiry=decode::<u64>(req["expires_ms"].clone())?;
            let reconciling=cmd.op==Op::Check && current.dev["restricted"]["reference"]==s.reference && current.dev["restricted"]["check_only"].as_array().is_some_and(|a|a.contains(&json!(op.name())));
            require(now<expiry || reconciling,"approval_expired")?;
            // Validate late evidence against its original time, never extend
            // valid_until_ms: subsequent decisions still call fresh(now).
            if matches!(op,Op::Review|Op::Verify|Op::Ci) {c.archive_proof(&s.reference,id,&reply)?;}
            let result=if matches!(op,Op::Review|Op::Verify|Op::Ci){current.proof(op,req,reply,if cmd.op==Op::Check {applied as u64}else{now})?}else{reply};
            let hash=sum("publication_receipt",&result)?;
            require(c.tx.execute("INSERT INTO clade.publication_receipts(workspace,intent,result,digest,applied_ms) VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",&[&c.workspace.as_str(),&id,&result,&hash,&applied])?==1,"already_confirmed")?;
            c.note(op,&s.reference,&json!({"intent":id,"receipt":hash}))?;
            Ok(result)
        })
    }
}
impl Context<'_, '_> {
    fn archive_proof(&mut self, reference: &str, id: &str, envelope: &Value) -> Result<()> {
        self.tx.execute("INSERT INTO clade.baseline_proofs SELECT workspace,$3,$4 FROM clade.change_sets WHERE workspace=$1 AND reference=$2 AND record->>'schema'='2'",&[&self.workspace.as_str(),&reference,&id,envelope])?;
        Ok(())
    }
    // Replay the original verification at its execution time. This builds
    // no new permission and never sends, even if the original card expired.
    fn replay_proof(&mut self, request: &Value, envelope: &Value, at: u64) -> Result<Value> {
        use clade_engine::project::Kind;
        let reference = text(&request["reference"])?;
        let material = self.restore_material(reference)?;
        let change = material.record.clone();
        let subject: Subject = decode(change["body"]["subject"].clone())?;

        let ws = self.workspace.as_str();
        let marker=self.tx.query_opt("SELECT w.bundle,w.digest FROM clade.publication_intents i JOIN clade.work_orders w ON w.workspace=i.workspace AND w.digest=i.approval WHERE i.workspace=$1 AND i.reference=$2 AND i.intent=$3 AND w.action='develop'",&[&ws,&reference,&text(&request["intent"])?])?.ok_or_else(||invalid("material_unavailable"))?;
        let dev: Value = marker.get(0);
        let binding = self.route(&dev, request["action"] == "ci")?;
        require(request["binding"] == binding.hash()?, "target_mismatch")?;
        let grant: &str = marker.get(1);
        let original = &change["body"]["development_grant"];
        require(
            dev["scope_digest"] == change["body"]["scope_ref"]
                && (original == grant
                    || (dev["restricted"]["original"] == *original
                        && dev["restricted"]["reference"] == reference))
                && digest_version("approval", &dev, work_version(&dev)?).map_err(invalid)? == grant,
            "material_unavailable",
        )?;
        let reg = self.registry_at(&subject.repo_id, Some(sql_number(subject.policy_rev)?))?;
        let profile = self.historical(&subject.profile, Kind::Profile, &subject.repo_id)?;
        let spec = self.historical(&subject.spec, Kind::Acceptance, &subject.repo_id)?;
        let op: Op = decode(request["action"].clone())?;
        let mut facts = json!({});
        for row in self.tx.query("SELECT action,result,digest FROM clade.publication_intents JOIN clade.publication_receipts USING(workspace,intent)
            WHERE workspace=$1 AND reference=$2 AND action IN ('materialize','review','verify')",&[&ws,&reference])? {
            let value:Value=row.get(1);
            require(sum("publication_receipt",&value)?==row.get::<_,&str>(2),"invalid_receipt")?;
            facts[row.get::<_,&str>(0)]=value;
        }
        let proposal = if op == Op::Ci {
            let q = &request["proposal"];
            let key = sum("proposal", q)?;
            require(self.tx.query_opt("SELECT FROM clade.proposals WHERE workspace=$1 AND reference=$2 AND digest=$3 AND record=$4",&[&ws,&reference,&key,q])?.is_some(),"material_unavailable")?;
            Some(q.clone())
        } else {
            None
        };
        let state = State {
            binding,
            execution_end: self.execution_end(&dev, grant)?,
            grant: grant.into(),
            dev,
            reference: reference.into(),
            change,
            material,
            facts,
            proposal,
            evidence: None,
            stopped: false,
            reg,
            profile,
            spec,
        };
        let mut expected = state.request(op, decode(request["started_ms"].clone())?)?;
        if op == Op::Verify && state.reg.body.inspection_package.is_some() {
            inspection::check(&state.reg, &expected, &request["inspection"], "candidate")?;
            expected["inspection"] = request["inspection"].clone();
        }
        let actual = request;
        require(
            actual == &expected
                && at >= decode(request["started_ms"].clone())?
                && at < decode(request["expires_ms"].clone())?,
            "receipt_conflict",
        )?;
        state.proof(op, request, envelope.clone(), at)
    }
    pub(super) fn verify_envelope(
        &mut self,
        repo: &RepositoryId,
        request: &Value,
        result: &Value,
        applied: i64,
    ) -> Result<()> {
        require(self.tx.query_opt("SELECT FROM clade.change_sets WHERE workspace=$1 AND reference=$2 AND record->>'repo_id'=$3",&[&self.workspace.as_str(),&text(&request["reference"])?,&repo.as_str()])?.is_some(),"target_mismatch")?;
        let op: Op = decode(request["action"].clone())?;
        let row = self
            .tx
            .query_opt(
                "SELECT envelope FROM clade.baseline_proofs WHERE workspace=$1 AND intent=$2",
                &[&self.workspace.as_str(), &text(&request["intent"])?],
            )?
            .ok_or_else(|| invalid("material_unavailable"))?;
        let envelope: Value = row.get(0);
        let verified = self.replay_proof(
            request,
            &envelope,
            u64::try_from(applied).map_err(|_| Error::CorruptData)?,
        )?;
        require(
            result["historical"] == true || *result == verified,
            "material_unavailable",
        )?;
        let domain = if op == Op::Review {
            "review_proof"
        } else {
            "evidence_proof"
        };
        require(
            result["proof"] == sum(domain, &envelope)?,
            "material_unavailable",
        )?;
        Ok(())
    }
    fn applied(&mut self, id: &str, time: Option<u64>) -> Result<i64> {
        let sent:i64=self.tx.query_one("SELECT floor(extract(epoch FROM sent_at)*1000)::bigint FROM clade.publication_intents WHERE workspace=$1 AND intent=$2",&[&self.workspace.as_str(),&id])?.get(0);
        let now = sql_number(self.now()?)?;
        let applied = time.map(sql_number).transpose()?.unwrap_or(now);
        require(sent <= applied && applied <= now, "receipt_conflict")?;
        Ok(applied)
    }
    fn note(&mut self, op: Op, reference: &str, v: &Value) -> Result<()> {
        audit(
            self.tx,
            self.workspace.as_str(),
            self.request,
            &json!({"publication":op.name(),"reference":reference}),
            v,
        )
    }
    fn sent(&mut self, reference: &str, op: Op) -> Result<Option<Value>> {
        Ok(self.tx.query_opt("SELECT request FROM clade.publication_intents WHERE workspace=$1 AND reference=$2 AND action=$3 AND round=CASE WHEN $3='ci' THEN (SELECT max(serial) FROM clade.proposals WHERE workspace=$1 AND reference=$2) ELSE 0 END",&[&self.workspace.as_str(),&reference,&op.name()])?.map(|r|r.get(0)))
    }
    fn ensure_replaceable(&mut self, s: &State) -> Result<()> {
        let reference = &s.reference;
        self.succession(reference, true)?;
        let now = self.now()?;
        require(
            s.stopped
                || s.facts["ci"]["valid_until_ms"]
                    .as_u64()
                    .is_some_and(|limit| limit <= now),
            "proposal_current",
        )?;
        let ws = self.workspace.as_str();
        require(self.tx.query_opt("SELECT 1 FROM clade.publication_intents i LEFT JOIN clade.publication_receipts r USING(workspace,intent) WHERE workspace=$1 AND i.reference=$2 AND r.intent IS NULL",&[&ws,&reference])?.is_none(),"possibly_sent")
    }
    fn submitted(&mut self, s: &State) -> Result<()> {
        let order = decode(s.dev["order"].clone())?;
        let parent = self.work_card(&order, Purpose::SubmitPr, None)?;
        require(
            parent.accepted()?
                && parent.bundle["publication"] == s.reference
                && parent.bundle["development_digest"] == s.grant
                && parent.consumed.last().is_some_and(|e| e == "create_pr")
                && s.facts["create_pr"].is_object(),
            "submission_revoked",
        )
    }
    fn same_state(&mut self, cmd: &Command, expected: &State, op: Op) -> Result<State> {
        let state = self.state_for(&cmd.order, &cmd.reference, op)?;
        require(
            expected.grant == state.grant
                && expected.binding_hash()? == state.binding_hash()?
                && expected.facts == state.facts
                && (op == Op::Snapshot || expected.proposal == state.proposal)
                && (op == Op::Evidence || expected.evidence == state.evidence),
            "stale_publication",
        )?;
        if matches!(op, Op::Snapshot | Op::Ci | Op::Evidence | Op::Authorize) {
            self.submitted(&state)?;
        }
        state.fresh(self.now()?, op)?;
        Ok(state)
    }
}

#[cfg(test)]
pub(super) fn interop_vector() -> Value {
    let dir = std::env::var_os("CLADE_MODEL_PERMITS").unwrap();
    let dir = std::path::Path::new(&dir);
    assert!(
        dir.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("clade-a6-")
    );
    serde_json::from_slice(&std::fs::read(dir.join("contract-vector.json")).unwrap()).unwrap()
}
