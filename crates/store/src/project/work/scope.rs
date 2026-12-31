//! Rebuild the proposed rule set without consulting a lease or an approval
//! which cannot yet exist. The workspace authority lock is held throughout.
use super::*;
use crate::{knowledge::hash, model::Content};
use clade_engine::{
    RepositoryId,
    device::context::Reader,
    fixed::{Binding, covers},
    project::{Component, FileOp, Stage},
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Member {
    account: EventId,
    principal: EventId,
    duty: Role,
    actions: Vec<Purpose>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Service {
    principal: EventId,
    handler: Component,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Lock {
    path: String,
    content: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Authority {
    origin: Origin,
    author: EventId,
    database_role: String,
    base: GitOid,
    tree: GitOid,
    locks: Vec<Lock>,
    pool: EventId,
    members: Vec<Member>,
    materialize: Service,
    verify: Service,
    review: Service,
    tokenizer: Component,
    required: Vec<DocumentRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reader: Option<Reader>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) editor: Option<clade_engine::project::candidate::Baseline>,
    context_bytes: u32,
    tokens: u32,
    reads: u32,
    ttl_seconds: u32,
}
impl Authority {
    pub(super) fn principal(&self, account: &str, role: Role, action: Purpose) -> Option<&EventId> {
        self.members
            .iter()
            .find(|m| {
                m.account.as_str() == account
                    && m.duty == role
                    && action.allows(role)
                    && m.actions.contains(&action)
                    && m.principal != self.author
            })
            .map(|m| &m.principal)
    }
    fn validate(&self) -> Result<()> {
        if self.editor.is_some()
            != self
                .reader
                .as_ref()
                .is_some_and(|r| r.capability.mode == clade_engine::device::Mode::Edit)
        {
            return refuse("invalid_editor");
        }
        if let Some(reader) = &self.reader {
            reader.validate(&self.tokenizer).map_err(invalid)?;
            if self.origin == Origin::Live
                || reader.capability.pool.as_str() != self.pool.as_str()
                || self.reads > 128
                || self.context_bytes > 65536
                || self.tokens > 65536
            {
                return refuse("invalid_reader");
            }
        }
        let mut identities = std::collections::BTreeSet::new();
        identities.insert(&self.author);
        if !(1..=86_400).contains(&self.ttl_seconds)
            || self.tokens == 0
            || self.context_bytes == 0
            || self.reads == 0
            || !self.tokenizer.valid()
            || !self.base.valid()
            || !self.tree.valid()
            || self.base.algorithm != self.tree.algorithm
            || self.base == self.tree
            || [&self.base, &self.tree]
                .iter()
                .any(|id| id.value.as_str().bytes().all(|b| b == b'0'))
            || self.members.is_empty()
            || self.members.len() > 256
            || self.required.len() > 32
            || !self.required.windows(2).all(|p| p[0].id < p[1].id)
            || !self.members.windows(2).all(|p| p[0].account < p[1].account)
            || [&self.materialize, &self.verify, &self.review]
                .iter()
                .any(|s| !s.handler.valid() || !identities.insert(&s.principal))
            || self.members.iter().any(|m| {
                m.actions.is_empty()
                    || m.actions.len() > 5
                    || m.actions.iter().any(|a| !a.allows(m.duty))
                    || (m.principal != self.author && identities.contains(&m.principal))
            })
        {
            return refuse("invalid_authority");
        }
        Ok(())
    }
}

impl Context<'_, '_> {
    pub(super) fn work_authority(
        &mut self,
        repo: &RepositoryId,
        version: Option<i64>,
    ) -> Result<(i64, i64, Authority)> {
        let row=self.tx.query_opt("SELECT rev,policy_rev,record,current_user::text FROM clade.work_authorities
            WHERE workspace=$1 AND repo_id=$2 AND ($3::bigint IS NULL OR rev=$3) ORDER BY rev DESC LIMIT 1",
            &[&self.workspace.as_str(),&repo.as_str(),&version])?.ok_or_else(||invalid("authority_required"))?;
        let a: Authority = from_record(row.get(2))?;
        a.validate()?;
        if a.database_role != row.get::<_, &str>(3) {
            return Err(Error::Unauthorized);
        }
        Ok((row.get(0), row.get(1), a))
    }

    pub(super) fn development(
        &mut self,
        p: &Proposal,
        serial: i64,
        start: u64,
        flow: i64,
    ) -> Result<Value> {
        if p.risk.trim().is_empty()
            || p.risk.len() > 1024
            || p.cost.trim().is_empty()
            || p.cost.len() > 1024
            || !p.base.valid()
            || p.paths.is_empty()
            || p.paths.len() > 32
            || !p.paths.windows(2).all(|v| v[0] < v[1])
        {
            return refuse("invalid_work_scope");
        }
        let plan = self.current(&p.plan)?;
        let Content::ProjectPlanV1 {
            design,
            generation,
            acceptance: Some(binding),
            ..
        } = &plan.content
        else {
            return refuse("binding_required");
        };
        if binding.spec != p.spec || plan.generation != *generation {
            return refuse("stale_binding");
        }
        self.check_binding(binding, design)?;
        let (spec, _) = self.acceptance(&p.spec)?;
        if spec.body.profile != p.profile || spec.body.design.generation != generation.get() {
            return refuse("stale_acceptance");
        }
        let repo = &p.profile.repo_id;
        let reg = self.registry(repo)?;
        let profile = self.current_profile(&p.profile, &reg)?;
        let cap = &profile.body.selected;
        let (authority_rev, policy_rev, a) = self.work_authority(repo, None)?;
        if a.origin != reg.origin
            || policy_rev as u64 != reg.rev
            || a.base != p.base
            || a.verify.principal != reg.body.issuer
            || a.verify.handler.digest != reg.body.verifier_digest
            || cap
                .handlers
                .iter()
                .any(|h| h.stage == Stage::Candidate && h.component != a.verify.handler)
            || a.locks.len() != cap.toolchain.lock_inputs.len()
            || a.locks
                .iter()
                .zip(&cap.toolchain.lock_inputs)
                .any(|(actual, lock)| {
                    actual.path != lock.path || hash(actual.content.as_bytes()) != lock.sha256
                })
        {
            return refuse("baseline_mismatch");
        }
        let head = self.current(design)?;
        let Content::ProjectDesignV1 {
            idea,
            repository,
            draft,
        } = &head.content
        else {
            return refuse("wrong_document_kind");
        };
        let mut writes = Vec::new();
        let mut rules = Vec::new();
        for path in &p.paths {
            let Some(w) = cap.write_rules.iter().find(|r| r.path == *path) else {
                return refuse("path_denied");
            };
            // Substitute only this design. An unrelated draft cannot create
            // a conflict or mask another design's still-effective revision.
            if !covers(&draft.paths, path)
                || self
                    .rules(repository, path)?
                    .iter()
                    .any(|r| r.document.id != design.id)
            {
                return refuse("path_binding_mismatch");
            }
            if w.ops.contains(&FileOp::Modify)
                && cap.toolchain.lock_inputs.iter().any(|l| l.path == *path)
            {
                return refuse("path_denied");
            }
            writes.push(w);
            rules.push(json!({"path":path,"design":spec.body.design,"matches":draft.paths.iter().filter(|r|covers(std::slice::from_ref(*r),path)).collect::<Vec<_>>() }));
        }
        if writes.len() != cap.write_rules.len() {
            return refuse("incomplete_scope");
        }
        let plan_rev =
            super::super::contracts::revision(&p.plan, &plan.content, plan.generation.get())?;
        let mut mandatory = Vec::new();
        let mut bytes = 0usize;
        for (reason, doc) in [("requirement", idea), ("design", design), ("plan", &p.plan)]
            .into_iter()
            .chain(a.required.iter().map(|d| ("policy", d)))
        {
            let h = self.current(doc)?;
            if reason == "policy"
                && !matches!(&h.content,Content::Page{repository:Some(r),..} if r==repository)
            {
                return refuse("invalid_source");
            }
            let revision = super::super::contracts::revision(doc, &h.content, h.generation.get())?;
            let body = h.content.body();
            bytes += body.len();
            mandatory.push(json!({"source":"document","revision":revision,"byte_range":[0,body.len()],"sha256":hash(body.as_bytes()),"reason":reason}));
        }
        let spec_bytes = clade_engine::project::canonical("acceptance", &spec).map_err(invalid)?;
        bytes += spec_bytes.len();
        mandatory.push(json!({"source":"contract","reference":p.spec,"byte_range":[0,spec_bytes.len()],"sha256":p.spec.digest,"reason":"acceptance"}));
        // Until a runtime tokenizer is negotiated, use the conservative
        // one-token-per-byte upper bound for mandatory sources.
        if bytes > a.context_bytes.min(a.tokens) as usize || mandatory.len() > a.reads as usize {
            return refuse("context_overflow");
        }
        let row=self.tx.query_opt("SELECT access_epoch,digest,interpreter,policy FROM clade.workspaces JOIN clade.flows USING(workspace) WHERE workspace=$1 AND revision=$2",&[&self.workspace.as_str(),&flow])?.ok_or_else(||invalid("missing_workflow"))?;
        let epoch: i64 = row.get(0);
        let mut scope = json!({"purpose":"develop","base":a.base,"base_tree":a.tree,"requirement":spec.body.requirement,"design":spec.body.design,"plan":plan_rev,"profile":p.profile,"spec":p.spec,"access_epoch":epoch,
            "mandatory":mandatory,"rules":rules,"allowed_reads":cap.read_rules,"writes":writes,"lock_inputs":cap.toolchain.lock_inputs,"toolchain":cap.toolchain,"pool":a.pool,
            "data_policy":{"class":cap.data_class,"outbound":false},"budget":cap.budgets,"context_budget":{"bytes":a.context_bytes,"tokens":a.tokens,"reads":a.reads},"tokenizer_ref":a.tokenizer,
            "after_seal":{"materialize":a.materialize,"verify":a.verify,"review":a.review,"single_candidate":true,"once_per_action":true}});
        if let Some(reader) = &a.reader {
            if reader.capability.repository != *repository
                || !cap.targets.iter().any(|t| {
                    t.id == spec.body.target_id && t.platform == reader.capability.platform
                })
            {
                return refuse("invalid_reader");
            }
            if let Some(base) = &a.editor {
                use clade_engine::project::candidate::EditPlan;
                let plan = EditPlan {
                    base: a.base.clone(),
                    base_tree: a.tree.clone(),
                    allowed_reads: cap.read_rules.clone(),
                    writes: cap.write_rules.clone(),
                    toolchain: cap.toolchain.clone(),
                    model_image: base.model_image.clone(),
                    budget: cap.budgets.clone(),
                };
                plan.verify(base).map_err(invalid)?;
                let inputs = base
                    .files
                    .iter()
                    .filter(|f| covers(&plan.allowed_reads, &f.path))
                    .collect::<Vec<_>>();
                if inputs.len() > 32 {
                    return refuse("invalid_checkout");
                }
                for file in inputs {
                    scope["mandatory"].as_array_mut().ok_or(Error::CorruptData)?.push(json!({"source":"baseline","path":file.path,"reason":"code","byte_range":[0,file.text.len()],"sha256":hash(file.text.as_bytes())}));
                }
                scope["editor"] = json!(plan);
            }
            self.sign_reader(&mut scope, reader, &p.order, &p.paths)?;
        }
        let binding = Binding {
            plan: p.plan.clone(),
            design: design.clone(),
            generation: *generation,
        };
        let action = Purpose::Develop;
        Ok(
            json!({"schema":"clade.work.v1","class":action.class(),"action":action,"order":p.order,"serial":serial,"origin":reg.origin,
            "workspace":self.workspace,"repo_id":repo,"repository":repository,"author":a.author,"binding":binding,"base":p.base,"paths":p.paths,
            "profile":p.profile,"acceptance":p.spec,"policy_ref":profile.body.policy_ref,"authority_rev":authority_rev,"authority_digest":digest("authority",&a).map_err(invalid)?,
            "flow_ref":{"revision":flow,"digest":row.get::<_,String>(1),"interpreter":row.get::<_,i32>(2),"policy":row.get::<_,i32>(3)},"access_epoch":epoch,
            "subject_ref":digest("work_subject",p).map_err(invalid)?,"input_refs":[p.profile,p.spec],"scope_digest":digest("scope",&scope).map_err(invalid)?,"scope":scope,"risk":p.risk,"cost":p.cost,
            "effects":action.effects(),"not_before":start,"expires_at":start+u64::from(a.ttl_seconds)*1000}),
        )
    }
}
