//! Rebuild the proposed rule set without consulting a lease or an approval
//! which cannot yet exist. The workspace authority lock is held throughout.
use super::*;
use crate::{knowledge::hash, model::Content};
use clade_engine::{
    RepositoryId,
    device::context::Reader,
    fixed::{Binding, covers},
    project::{
        Component, FileOp, Record, Registry, Stage,
        baseline::BaselineRef,
        candidate::{Baseline, portable},
    },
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Authority {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    schema: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    baseline: Option<BaselineRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model_image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    compile: Option<Vec<String>>,
    #[serde(skip)]
    material: Option<Baseline>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model_permit: Option<ModelPermit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    local_services: Option<publication::route::Services>,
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
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelPermit {
    workspace: EventId,
    repo_id: RepositoryId,
    order: RunId,
    origin: Origin,
    model_image: String,
    processors: String,
    model: EventId,
    provider: EventId,
    data_class: String,
    adapter: String,
    destination: String,
    region: String,
    retention: String,
    meter: String,
    outbound: bool,
    fee_micros: u64,
    expires_ms: u64,
    receipt_key: String,
    max_calls: u8,
    admission_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    offline: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    experiment: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    delivery: Option<Value>,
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
    fn check_registry(&self, reg: &Record<Registry>) -> Result<()> {
        if self.origin != reg.origin
            || self.verify.principal != reg.body.issuer
            || self.verify.handler.digest != reg.body.verifier_digest
            || self.reader.as_ref().is_some_and(|r| {
                r.capability.repository != reg.body.allowed.repository
                    || !reg
                        .body
                        .allowed
                        .targets
                        .iter()
                        .any(|t| t.platform == r.capability.platform)
            })
        {
            return refuse("baseline_mismatch");
        }
        let suite = &reg.body.allowed.toolchain.processors;
        if self
            .reader
            .as_ref()
            .is_some_and(|r| r.capability.model.as_str() == clade_engine::project::processor::MODEL)
            != suite.is_some()
        {
            return refuse("capability_mismatch");
        }
        if let Some(set) = suite
            && (self.baseline.is_none()
                || self.model_image.as_ref() != Some(&set.model.image_digest)
                || (self.compile.as_ref() != Some(&set.compile)
                    && (reg.body.iterations.is_none()
                        || self.compile.as_ref()
                            != Some(&reg.body.projection(0).map_err(invalid)?)))
                || self.verify.handler != set.verify.component())
        {
            return refuse("invalid_processors");
        }
        if self.baseline.is_some()
            && (reg
                .body
                .allowed
                .handlers
                .iter()
                .any(|h| h.stage == Stage::Candidate && h.component != self.verify.handler)
                || self.compile.as_ref().is_none_or(|paths| {
                    paths.is_empty()
                        || paths.len() > if suite.is_some() { 1024 } else { 64 }
                        || !paths.windows(2).all(|p| p[0] < p[1])
                        || paths.iter().any(|p| {
                            !portable(p)
                                || (suite.is_none() && !covers(&reg.body.allowed.read_rules, p))
                        })
                }))
        {
            return refuse("invalid_authority");
        }
        Ok(())
    }
    pub(super) fn check_pin(
        &self,
        r: &BaselineRef,
        reg: &Record<Registry>,
        data: &Baseline,
    ) -> Result<()> {
        self.validate()?;
        self.check_registry(reg)?;
        if self.compile.as_ref().is_none_or(|paths| {
            paths.iter().any(|p| {
                !data.files.iter().any(|f| f.path == *p)
                    && !reg
                        .body
                        .allowed
                        .write_rules
                        .iter()
                        .any(|w| w.path == *p && w.ops.contains(&FileOp::Add))
            })
        }) {
            return refuse("baseline_mismatch");
        }
        if let Some(pair) = &reg.body.iterations {
            let index = usize::from(
                self.compile.as_ref() == Some(&reg.body.projection(1).map_err(invalid)?),
            );
            // A deferred Add can never hide an existing file. The active
            // projection must agree with this exact baseline's preimages.
            if pair[index]
                .iter()
                .chain(
                    pair[1]
                        .iter()
                        .filter(|w| index == 0 && w.ops == [FileOp::Add]),
                )
                .any(|w| data.files.iter().any(|f| f.path == w.path) != (w.ops == [FileOp::Modify]))
            {
                return refuse("baseline_mismatch");
            }
        }
        let expected = &reg.body.allowed.toolchain.lock_inputs;
        if self.baseline.as_ref() != Some(r)
            || self.locks.len() != expected.len()
            || self
                .locks
                .iter()
                .zip(expected)
                .any(|(l, x)| l.path != x.path || l.sha256.as_ref() != Some(&x.sha256))
        {
            return refuse("baseline_mismatch");
        }
        Ok(())
    }
    pub(super) fn snapshot(&self) -> Option<&Baseline> {
        self.editor.as_ref().or(self.material.as_ref())
    }
    pub(super) fn into_snapshot(self) -> Option<Baseline> {
        self.editor.or(self.material)
    }
    fn validate(&self) -> Result<()> {
        match (&self.baseline, self.schema, &self.model_image) {
            (None, None, None)
                if self.compile.is_none()
                    && self
                        .locks
                        .iter()
                        .all(|l| l.content.is_some() && l.sha256.is_none()) => {}
            (Some(r), Some(2), Some(image))
                if self.compile.is_some()
                    && self.editor.is_none()
                    && self.base == r.base
                    && self.tree == r.base_tree
                    && clade_engine::delivery::sha256(image)
                    && self.locks.iter().all(|l| {
                        l.content.is_none() && l.sha256.is_some() && portable(&l.path)
                    }) => {}
            _ => return refuse("invalid_authority"),
        }
        if (self.editor.is_some() || self.baseline.is_some())
            != self
                .reader
                .as_ref()
                .is_some_and(|r| r.capability.mode == clade_engine::device::Mode::Edit)
        {
            return refuse("invalid_editor");
        }
        if self.local_services.is_some() != self.model_permit.is_some() {
            return refuse("invalid_local_services");
        }
        if let Some(local) = &self.local_services {
            local.validate()?;
            if self.baseline.is_none() || self.reader.is_none() {
                return refuse("invalid_reader");
            }
        }
        if let Some(reader) = &self.reader {
            reader.validate(&self.tokenizer).map_err(invalid)?;
            if (self.origin == Origin::Live && self.model_permit.is_none())
                || reader.capability.pool.as_str() != self.pool.as_str()
                || self.reads > 128
                || self.context_bytes
                    > if self.model_permit.is_some() {
                        u32::from(reader.turns) * 65536
                    } else {
                        65536
                    }
                || self.tokens
                    > if self.model_permit.is_some() {
                        u32::from(reader.turns) * 65536
                    } else {
                        65536
                    }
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
        let mut a: Authority = from_record(row.get(2))?;
        a.validate()?;
        if a.database_role != row.get::<_, &str>(3) {
            return Err(Error::Unauthorized);
        }
        if let Some(r) = &a.baseline {
            if &r.repo_id != repo {
                return refuse("baseline_mismatch");
            }
            let mut data = self.pinned(r, row.get(0))?;
            data.model_image = a.model_image.clone().ok_or(Error::CorruptData)?;
            for l in &a.locks {
                if !data
                    .files
                    .iter()
                    .any(|f| f.path == l.path && Some(hash(f.text.as_bytes())) == l.sha256)
                {
                    return refuse("baseline_mismatch");
                }
            }
            a.material = Some(data);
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
        a.check_registry(&reg)?;
        if reg.body.iterations.is_some()
            && cap.toolchain.processors.as_ref().map(|p| &p.compile) != a.compile.as_ref()
        {
            return refuse("baseline_mismatch");
        }
        if policy_rev as u64 != reg.rev
            || a.base != p.base
            || cap
                .handlers
                .iter()
                .any(|h| h.stage == Stage::Candidate && h.component != a.verify.handler)
            || a.locks.len() != cap.toolchain.lock_inputs.len()
            || a.locks
                .iter()
                .zip(&cap.toolchain.lock_inputs)
                .any(|(actual, lock)| {
                    actual.path != lock.path
                        || actual
                            .content
                            .as_ref()
                            .map(|s| hash(s.as_bytes()))
                            .or_else(|| actual.sha256.clone())
                            .as_ref()
                            != Some(&lock.sha256)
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
        if let Some(package) = &reg.body.inspection_package {
            scope["inspection_package"] = json!(package);
        }
        if let Some(reader) = &a.reader {
            if reader.capability.repository != *repository
                || !cap.targets.iter().any(|t| {
                    t.id == spec.body.target_id && t.platform == reader.capability.platform
                })
            {
                return refuse("invalid_reader");
            }
            if let Some(base) = a.snapshot() {
                use clade_engine::project::candidate::EditPlan;
                let mut plan = EditPlan {
                    snapshot: a.baseline.clone(),
                    base: a.base.clone(),
                    base_tree: a.tree.clone(),
                    allowed_reads: cap.read_rules.clone(),
                    writes: cap.write_rules.clone(),
                    toolchain: cap.toolchain.clone(),
                    model_image: base.model_image.clone(),
                    budget: cap.budgets.clone(),
                };
                plan.verify(base).map_err(invalid)?;
                if plan.controlled() {
                    self.project_sources(&mut scope, &plan, base)?;
                } else {
                    let inputs = base
                        .files
                        .iter()
                        .filter(|f| portable(&f.path) && covers(&plan.allowed_reads, &f.path))
                        .collect::<Vec<_>>();
                    if inputs.len() > 32 {
                        return refuse("invalid_checkout");
                    }
                    for file in inputs {
                        scope["mandatory"].as_array_mut().ok_or(Error::CorruptData)?.push(json!({"source":"baseline","path":file.path,"reason":"code","byte_range":[0,file.text.len()],"sha256":hash(file.text.as_bytes())}));
                    }
                    if plan.snapshot.is_some() {
                        let paths = base
                            .files
                            .iter()
                            .filter(|f| portable(&f.path) && covers(&plan.allowed_reads, &f.path))
                            .map(|f| &f.path)
                            .chain(
                                plan.writes
                                    .iter()
                                    .filter(|w| !base.files.iter().any(|f| f.path == w.path))
                                    .map(|w| &w.path),
                            )
                            .collect::<std::collections::BTreeSet<_>>();
                        // One mount in G1. Refuse a different compile projection rather
                        // than silently granting the test process all readable paths.
                        let allowed: Vec<String> = paths.into_iter().cloned().collect();
                        if a.compile.as_ref() != Some(&allowed) {
                            return refuse("unsupported_capability");
                        }
                        plan.allowed_reads = allowed.clone();
                        scope["allowed_reads"] = json!(allowed);
                        scope["ranges"] = json!({"preserve":plan.snapshot,"checkout":allowed,"read":allowed,"compile":a.compile,"write":plan.writes});
                    }
                }
                scope["editor"] = json!(plan);
            }
            if let Some(permit) = &a.model_permit {
                let service = a.local_services.as_ref().ok_or(Error::CorruptData)?;
                use clade_engine::device::context::agent::{self, v2};
                let metered = permit.experiment.is_some() || permit.delivery.is_some();
                let adapter_ok = match permit.adapter.as_str() {
                    v2::PROTOCOL if metered => {
                        let x = v2::experiment::Policy::parse(&json!(permit)).map_err(invalid)?;
                        let proxy = &x.proxy_key;
                        x.base == scope["base"]
                            && (if x.purpose == "delivery" {
                                scope["editor"]["snapshot"]["source_ref"].is_string()
                                    && !scope["ranges"]["read"].as_array().is_none_or(Vec::is_empty)
                                    && scope["editor"]["toolchain"]["processors"]["test"]["recipe"]
                                        .as_str()
                                        .is_some()
                            } else {
                                scope["ranges"]["read"]
                                    == json!(["src/lib.rs", "src/normalize.rs", "src/types.rs"])
                                    && scope["ranges"]["compile"]
                                        == json!([
                                            "Cargo.lock",
                                            "Cargo.toml",
                                            "src/lib.rs",
                                            "src/normalize.rs",
                                            "src/types.rs",
                                            "tests/protected.rs"
                                        ])
                                    && scope["editor"]["writes"]
                                        == json!([{"path":"src/lib.rs","ops":["modify"]},{"path":"src/normalize.rs","ops":["add"]}])
                                    && scope["editor"]["toolchain"]["processors"]["test"]["recipe"]
                                        == "rust_workspace"
                                    && scope["editor"]["toolchain"]["processors"]["required_code"]
                                        .as_array()
                                        .is_none_or(Vec::is_empty)
                            })
                            && proxy != &permit.receipt_key
                            && ![
                                &service.read_key,
                                &service.review_key,
                                &service.verify_key,
                                &service.review_proof,
                                &service.verify_proof,
                            ]
                            .contains(&proxy)
                    }
                    agent::PROTOCOL => {
                        permit.offline.is_none()
                            && !metered
                            && permit.destination == "isolated-stdio"
                            && permit.meter == "bytes/v1"
                    }
                    v2::PROTOCOL => {
                        let policy = json!(permit.offline);
                        let key = &policy["proxy_key"];
                        permit.origin == Origin::Fixture
                            && !permit.admission_only
                            && permit.model.as_str() == "clade-local"
                            && permit.provider.as_str() == "synthetic"
                            && permit.model_image == v2::IMAGE
                            && permit.destination == "loopback"
                            && permit.meter == "offline-bytes/v2"
                            && key.as_str().is_some_and(clade_engine::delivery::sha256)
                            && key != &permit.receipt_key
                            && ![
                                &service.read_key,
                                &service.review_key,
                                &service.verify_key,
                                &service.review_proof,
                                &service.verify_proof,
                            ]
                            .iter()
                            .any(|k| key == k.as_str())
                            && scope["editor"]["toolchain"]["processors"]["test"]["recipe"]
                                == "rust_workspace"
                            && permit.max_calls == 8
                            && policy["port"]
                                .as_u64()
                                .is_some_and(|p| (1024..=65535).contains(&p))
                            && policy
                                == json!({"profile":v2::contract(policy["profile"]["handoff"]==true),"port":policy["port"],"proxy_key":key})
                    }
                    _ => false,
                };
                if !adapter_ok
                    || service
                        .assertions
                        .keys()
                        .any(|path| !p.paths.contains(path))
                    || permit.workspace.as_str() != self.workspace.as_str()
                    || json!(permit.repo_id) != json!(repo)
                    || permit.order != p.order
                    || permit.origin != reg.origin
                    || (!metered
                        && (permit.outbound
                            || permit.fee_micros != 0
                            || permit.region != "local"
                            || permit.retention != "none"))
                    || permit.model_image != scope["editor"]["model_image"]
                    || permit.processors != scope["processors_digest"]
                    || json!(permit.data_class) != scope["data_policy"]["class"]
                    || permit.max_calls != reader.turns
                    || !clade_engine::delivery::sha256(&permit.receipt_key)
                    || permit.expires_ms == 0
                    || permit.expires_ms > clade_engine::project::SAFE_INTEGER
                    || (permit.origin == Origin::Live) == (permit.provider.as_str() == "synthetic")
                    || (permit.origin == Origin::Live && permit.model.as_str() == "scripted")
                    || [
                        &service.read_key,
                        &service.review_key,
                        &service.verify_key,
                        &service.review_proof,
                        &service.verify_proof,
                    ]
                    .contains(&&permit.receipt_key)
                {
                    return refuse("invalid_model_permit");
                }
                scope["mode"] = json!("local");
                scope["model_permit"] = json!(permit);
                if metered {
                    scope["data_policy"]["inference_outbound"] = json!(permit.outbound);
                }
                scope["model_policy_ref"] = json!(
                    digest_version(v2::experiment::domain(&json!(permit)), permit, 2)
                        .map_err(invalid)?
                );
                scope["local_services"] = json!(service);
            }
            self.sign_reader(&mut scope, reader, &p.order, &p.paths)?;
        }
        let binding = Binding {
            plan: p.plan.clone(),
            design: design.clone(),
            generation: *generation,
        };
        let version = a.schema.unwrap_or(1);
        let action = Purpose::Develop;
        Ok(
            json!({"schema":if version==2{"clade.work.v2"}else{"clade.work.v1"},"class":action.class(),"action":action,"order":p.order,"serial":serial,"origin":reg.origin,
            "workspace":self.workspace,"repo_id":repo,"repository":repository,"author":a.author,"binding":binding,"base":p.base,"paths":p.paths,
            "profile":p.profile,"acceptance":p.spec,"policy_ref":profile.body.policy_ref,"authority_rev":authority_rev,"authority_digest":digest_version("authority",&a,version).map_err(invalid)?,
            "flow_ref":{"revision":flow,"digest":row.get::<_,String>(1),"interpreter":row.get::<_,i32>(2),"policy":row.get::<_,i32>(3)},"access_epoch":epoch,
            "subject_ref":digest("work_subject",p).map_err(invalid)?,"input_refs":[p.profile,p.spec],"scope_digest":digest_version("scope",&scope,version).map_err(invalid)?,"scope":scope,"risk":p.risk,"cost":p.cost,
            "effects":action.effects(),"not_before":start,"expires_at":start+u64::from(a.ttl_seconds)*1000}),
        )
    }
}
