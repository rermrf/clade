//! The caller holds lock_workspace throughout. Policy snapshots are provisioned
//! separately by the administrator. Only their exact identities cross the CLI.
use crate::{Context, Error, Result, decode, model::Content, refuse, sql_number};
use clade_engine::{
    DocumentRef, EventId, RepositoryId,
    fixed::covers,
    project::{
        AcceptanceSpec, DocumentRevision, Kind, Origin, PlanBinding, ProjectProfile, Record,
        Reference, Registry, digest,
    },
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

pub(super) fn invalid(code: &str) -> Error {
    Error::Refused(json!({"error":code}))
}

// Legacy locally-authored pages store origin:null. In the v1 signed view the
// optional field is absent, not null. Do not change the stored revision.
pub(super) fn signed_content(content: &Content) -> Value {
    let mut v = json!(content);
    if let Content::Page { origin: None, .. } = content
        && let Value::Object(map) = &mut v
    {
        map.remove("origin");
    }
    v
}

pub(super) fn revision(
    doc: &DocumentRef,
    content: &Content,
    generation: u64,
) -> Result<DocumentRevision> {
    Ok(DocumentRevision {
        doc: doc.clone(),
        generation,
        content_digest: digest("revision", &signed_content(content)).map_err(invalid)?,
    })
}

struct Stored<T> {
    record: Record<T>,
    head: i64,
    epoch_current: bool,
}
impl<T: Serialize> Stored<T> {
    fn state(&self, reg: &Record<Registry>, policy: &Reference) -> Result<&'static str> {
        if self.record.rev != self.head as u64 {
            return Ok("superseded");
        }
        if !reg.body.enabled
            || !self.epoch_current
            || reg.reference().map_err(invalid)? != *policy
            || reg.origin != self.record.origin
        {
            return Ok("withdrawn");
        }
        Ok("frozen")
    }
}

impl Context<'_, '_> {
    // Malformed policy is not authorization. Check repository visibility in
    // SQL before decoding policy, so revocation also applies to historical reads.
    fn policy_view(&mut self, repo: &RepositoryId) -> Result<Option<Record<Registry>>> {
        match self.registry(repo) {
            Ok(reg) => Ok(Some(reg)),
            Err(Error::Refused(v)) if v["error"] == "invalid_registry" => Ok(None),
            Err(e) => Err(e),
        }
    }
    pub(super) fn registry(&mut self, repo: &RepositoryId) -> Result<Record<Registry>> {
        self.registry_at(repo, None)
    }
    pub(super) fn registry_at(
        &mut self,
        repo: &RepositoryId,
        revision: Option<i64>,
    ) -> Result<Record<Registry>> {
        let ws = self.workspace.as_str();
        let row=self.tx.query_opt("SELECT rev,repository,record,i.simulation FROM clade.project_registry r CROSS JOIN clade.installation i
            WHERE r.workspace=$1 AND r.repo_id=$2 AND ($3::bigint IS NULL OR r.rev=$3) AND i.singleton AND NOT EXISTS
            (SELECT 1 FROM clade.repository_holds h WHERE h.workspace=r.workspace AND h.repository=r.repository)
            ORDER BY rev DESC LIMIT 1",&[&ws,&repo.as_str(),&revision])?.ok_or_else(||invalid("registry_unavailable"))?;
        let raw = row.get::<_, &str>(2);
        let mut decoder = serde_json::Deserializer::from_str(raw);
        let record: Record<Registry> =
            super::strict(&mut decoder).map_err(|_| invalid("invalid_registry"))?;
        decoder.end().map_err(|_| invalid("invalid_registry"))?;
        if record.kind != Kind::Registry
            || record.schema != 1
            || record.id.as_str() != "registry"
            || record.workspace != *self.workspace
            || record.repo_id != *repo
            || record.rev != row.get::<_, i64>(0) as u64
            || record.body.allowed.repository.as_str() != row.get::<_, &str>(1)
            || (record.origin == Origin::Live
                && (row.get::<_, bool>(3) || cfg!(feature = "delivery-lab")))
        {
            return refuse("invalid_registry");
        }
        if record.body.enabled {
            record
                .validate_registry()
                .map_err(|_| invalid("invalid_registry"))?;
        }
        Ok(record)
    }
    pub(super) fn registry_current(&mut self, repo: &RepositoryId) -> Result<Value> {
        let reg = self.registry(repo)?;
        Ok(
            json!({"reference":reg.reference().map_err(invalid)?,"enabled":reg.body.enabled,"origin":reg.origin,"repository":reg.body.allowed.repository}),
        )
    }

    fn store_record<T: Serialize>(&mut self, record: Record<T>, policy_rev: u64) -> Result<Value> {
        let r = record.reference().map_err(invalid)?;
        let ws = self.workspace.as_str();
        let key = &[
            &ws as &(dyn postgres::types::ToSql + Sync),
            &r.repo_id.as_str(),
            &r.kind.name(),
            &r.id.as_str(),
        ];
        let head:i64=self.tx.query_one("SELECT coalesce(max(rev),0) FROM clade.project_contracts WHERE workspace=$1 AND repo_id=$2 AND kind=$3 AND id=$4",key)?.get(0);
        if r.rev != head as u64 + 1 {
            return Err(Error::Refused(
                json!({"error":"revision_conflict","document":r.id,"head":head,"base_rev":r.rev-1}),
            ));
        }
        self.tx.execute("INSERT INTO clade.project_contracts(workspace,repo_id,kind,id,rev,digest,record,policy_rev,access_epoch)
            SELECT workspace,$2,$3,$4,$5,$6,$7,$8,access_epoch FROM clade.workspaces WHERE workspace=$1",
            &[&ws,&r.repo_id.as_str(),&r.kind.name(),&r.id.as_str(),&sql_number(r.rev)?,&r.digest,&json!(record),&sql_number(policy_rev)?])?;
        // Replay only the immutable reference, never a cached eligibility decision.
        Ok(json!({"reference":r}))
    }
    // Historical verification uses immutable contract revisions, never a
    // current permission grant or a replacement definition.
    pub(super) fn historical<T: Serialize + DeserializeOwned>(
        &mut self,
        r: &Reference,
        kind: Kind,
        repo: &RepositoryId,
    ) -> Result<Record<T>> {
        Ok(self.fetch(r, kind, repo)?.record)
    }
    fn fetch<T: Serialize + DeserializeOwned>(
        &mut self,
        r: &Reference,
        kind: Kind,
        repo: &RepositoryId,
    ) -> Result<Stored<T>> {
        r.check(kind, self.workspace, repo).map_err(invalid)?;
        let row=self.tx.query_opt("SELECT c.record,c.access_epoch=w.access_epoch,
            (SELECT max(rev) FROM clade.project_contracts WHERE workspace=$1 AND repo_id=$2 AND kind=$3 AND id=$4)
            FROM clade.project_contracts c JOIN clade.workspaces w USING(workspace)
            WHERE workspace=$1 AND repo_id=$2 AND kind=$3 AND id=$4 AND rev=$5 AND digest=$6",
            &[&self.workspace.as_str(), &r.repo_id.as_str(),&kind.name(),&r.id.as_str(),&sql_number(r.rev)?,&r.digest])?.ok_or_else(||invalid("invalid_reference"))?;
        let raw: Value = row.get(0);
        let record: Record<T> = decode(raw.clone())?;
        if json!(record) != raw || record.reference().map_err(|_| Error::CorruptData)? != *r {
            return Err(Error::CorruptData);
        }
        Ok(Stored {
            record,
            epoch_current: row.get(1),
            head: row.get(2),
        })
    }
    pub(super) fn put_profile(
        &mut self,
        id: EventId,
        repo_id: RepositoryId,
        base: u64,
        body: ProjectProfile,
    ) -> Result<Value> {
        let reg = self.registry(&repo_id)?;
        reg.validate_profile(&body).map_err(invalid)?;
        let record = Record {
            kind: Kind::Profile,
            schema: 1,
            workspace: self.workspace.clone(),
            repo_id,
            id,
            rev: next(base)?,
            origin: reg.origin,
            body,
        };
        self.store_record(record, reg.rev)
    }
    pub(super) fn get_profile(&mut self, r: &Reference) -> Result<Value> {
        let reg = self.policy_view(&r.repo_id)?;
        let profile = self.fetch::<ProjectProfile>(r, Kind::Profile, &r.repo_id)?;
        let state = match reg {
            Some(reg) => profile.state(&reg, &profile.record.body.policy_ref)?,
            None => "policy_unavailable",
        };
        Ok(json!({"reference":r,"record":profile.record,"status":state}))
    }
    pub(super) fn current_profile(
        &mut self,
        r: &Reference,
        reg: &Record<Registry>,
    ) -> Result<Record<ProjectProfile>> {
        let profile = self.fetch::<ProjectProfile>(r, Kind::Profile, &reg.repo_id)?;
        if profile.state(reg, &profile.record.body.policy_ref)? != "frozen" {
            return refuse("stale_profile");
        }
        Ok(profile.record)
    }

    fn check_spec(
        &mut self,
        record: &Record<AcceptanceSpec>,
        reg: &Record<Registry>,
    ) -> Result<()> {
        let spec = &record.body;
        let profile = self.current_profile(&spec.profile, reg)?;
        record.validate_spec(&profile, reg).map_err(invalid)?;
        let requirement = self.current(&spec.requirement.doc)?;
        let design = self.current(&spec.design.doc)?;
        let Content::ProjectDesignV1 {
            idea,
            repository,
            draft,
        } = &design.content
        else {
            return refuse("wrong_document_kind");
        };
        let cap = &profile.body.selected;
        if idea != &spec.requirement.doc
            || repository != &cap.repository
            || !matches!(&requirement.content,Content::ProjectIdeaV1{repository:repo,..} if repo==repository)
            || revision(idea, &requirement.content, requirement.generation.get())?
                != spec.requirement
            || revision(&spec.design.doc, &design.content, design.generation.get())? != spec.design
        {
            return refuse("stale_binding");
        }
        if cap
            .write_rules
            .iter()
            .any(|w| !covers(&draft.paths, &w.path))
        {
            return refuse("path_binding_mismatch");
        }
        Ok(())
    }
    pub(super) fn put_acceptance(
        &mut self,
        id: EventId,
        repo_id: RepositoryId,
        base: u64,
        body: AcceptanceSpec,
    ) -> Result<Value> {
        let reg = self.registry(&repo_id)?;
        let record = Record {
            kind: Kind::Acceptance,
            schema: 1,
            workspace: self.workspace.clone(),
            repo_id,
            id,
            rev: next(base)?,
            origin: reg.origin,
            body,
        };
        self.check_spec(&record, &reg)?;
        self.store_record(record, reg.rev)
    }
    pub(super) fn acceptance(
        &mut self,
        r: &Reference,
    ) -> Result<(Record<AcceptanceSpec>, &'static str)> {
        let reg = self.policy_view(&r.repo_id)?;
        let spec = self.fetch::<AcceptanceSpec>(r, Kind::Acceptance, &r.repo_id)?;
        let state = match reg {
            None => "policy_unavailable",
            Some(_) if spec.head as u64 != r.rev => "superseded",
            Some(reg) if !reg.body.enabled || !spec.epoch_current => "withdrawn",
            Some(reg) => match self.check_spec(&spec.record, &reg) {
                Ok(()) => "frozen",
                Err(Error::Refused(_)) => "stale",
                Err(e) => return Err(e),
            },
        };
        Ok((spec.record, state))
    }
    pub(super) fn get_acceptance(&mut self, r: &Reference) -> Result<Value> {
        let (record, state) = self.acceptance(r)?;
        Ok(json!({"reference":r,"record":record,"status":state}))
    }
    pub(super) fn binding_status(&mut self, r: &Reference) -> Result<Value> {
        Ok(json!(self.acceptance(r)?.1))
    }
    pub(super) fn check_binding(&mut self, b: &PlanBinding, design: &DocumentRef) -> Result<()> {
        let (spec, state) = self.acceptance(&b.spec)?;
        if state != "frozen" || spec.body.design.doc != *design {
            return refuse("stale_acceptance");
        }
        if !spec.body.tasks.iter().map(|t| &t.id).eq(&b.tasks) {
            return refuse("task_binding_mismatch");
        }
        Ok(())
    }

    fn status(&mut self, r: &Reference) -> Result<Value> {
        match r.kind {
            Kind::Profile => Ok(self.get_profile(r)?["status"].clone()),
            Kind::Acceptance => self.binding_status(r),
            Kind::Registry => {
                r.check(Kind::Registry, self.workspace, &r.repo_id)
                    .map_err(invalid)?;
                let recorded = self.registry_at(&r.repo_id, Some(sql_number(r.rev)?))?;
                if recorded.reference().map_err(invalid)? != *r {
                    return refuse("invalid_reference");
                }
                Ok(json!(match self.policy_view(&r.repo_id)? {
                    None => "policy_unavailable",
                    Some(reg) if reg.rev != r.rev => "superseded",
                    Some(reg) if !reg.body.enabled => "withdrawn",
                    Some(_) => "current",
                }))
            }
            Kind::Evidence => refuse("invalid_reference"),
        }
    }

    // Independent cursors: unbound contracts must be visible even without plans.
    pub(super) fn contract_impact(
        &mut self,
        r: &Reference,
        after: Option<&DocumentRef>,
        after_contract: Option<&Reference>,
    ) -> Result<Value> {
        let status = self.status(r)?;
        let policy = (r.kind == Kind::Registry)
            .then(|| sql_number(r.rev))
            .transpose()?;
        let (kind, id, version) = if let Some(cursor) = after_contract {
            if !matches!(cursor.kind, Kind::Profile | Kind::Acceptance)
                || cursor.repo_id != r.repo_id
            {
                return refuse("invalid_reference");
            }
            self.status(cursor)?;
            (
                cursor.kind.name(),
                cursor.id.as_str(),
                sql_number(cursor.rev)?,
            )
        } else {
            ("", "", 0)
        };
        let ws = self.workspace.as_str();
        let records = self.tx.query(
            r#"SELECT record-'body'-'origin' || jsonb_build_object('digest',digest)
            FROM clade.project_contracts WHERE workspace=$1 AND repo_id=$2
            AND (policy_rev=$3 OR record#>'{body,profile}'=$4)
            AND (kind COLLATE "C",id COLLATE "C",rev)>($5,$6,$7)
            ORDER BY kind COLLATE "C",id COLLATE "C",rev LIMIT 51"#,
            &[
                &ws,
                &r.repo_id.as_str(),
                &policy,
                &json!(r),
                &kind,
                &id,
                &version,
            ],
        )?;
        let mut contracts = Vec::new();
        for row in records.iter().take(50) {
            let reference: Reference = decode(row.get(0))?;
            contracts.push(json!({"reference":reference,"status":self.status(&reference)?}));
        }
        let doc = after.map_or("", |a| a.id.as_str());
        let rev = sql_number(after.map_or(0, |a| a.revision.0.get()))?;
        let rows=self.tx.query(r#"SELECT v.doc,v.rev,v.rev=d.head,v.snapshot#>'{acceptance,spec}'
            FROM clade.revisions v JOIN clade.visible_documents d USING(workspace,doc)
            JOIN clade.project_contracts s ON s.workspace=v.workspace AND s.kind='acceptance'
              AND s.repo_id=$2 AND s.digest=v.snapshot#>>'{acceptance,spec,digest}'
            WHERE v.workspace=$1 AND v.snapshot->>'kind'='project_plan_v1' AND v.snapshot ? 'acceptance'
              AND (v.doc COLLATE "C",v.rev)>($3,$4)
              AND (v.snapshot#>'{acceptance,spec}'=$5 OR s.record#>'{body,profile}'=$5 OR s.policy_rev=$6)
            ORDER BY v.doc COLLATE "C",v.rev LIMIT 51"#,
            &[&ws,&r.repo_id.as_str(),&doc,&rev,&json!(r),&policy])?;
        let mut items = Vec::new();
        for row in rows.iter().take(50) {
            let reference: Reference = decode(row.get(3))?;
            items.push(json!({"document":{"id":row.get::<_,&str>(0),"revision":row.get::<_,i64>(1)},"head":row.get::<_,bool>(2),"acceptance":reference,"binding_status":self.binding_status(&reference)?}));
        }
        Ok(
            json!({"reference":r,"status":status,"contracts":contracts,"more_contracts":records.len()>50,"items":items,"more":rows.len()>50}),
        )
    }
}
fn next(base: u64) -> Result<u64> {
    base.checked_add(1).ok_or_else(|| invalid("out_of_range"))
}
