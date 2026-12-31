//! Explicit project document protocol. Drafts do not create approvals or outbox tasks.
mod contracts;
pub(crate) mod work;
use crate::{
    Context, Error, Result, Store, Write, contains_nul, documents::text, model::Content, refuse,
    sql_number,
};
use clade_engine::project::{AcceptanceSpec, PlanBinding, ProjectProfile, Purpose, Reference};
use clade_engine::{
    DocumentId, DocumentRef, EventId, RepositoryId, Revision, WorkspaceId, fixed::valid_rules,
    project::Draft,
};
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{DeserializeOwned, Error as _},
};
use serde_json::{Value, json};
use std::num::NonZeroU64;

pub const SCHEMA: &str = "clade.project.v1";

#[derive(Deserialize, Serialize)]
enum Protocol {
    #[serde(rename = "clade.project.v2")]
    V2,
    #[serde(rename = "clade.project.v1")]
    V1,
}

#[derive(Deserialize, Serialize)]
#[serde(transparent)]
pub struct Request(#[serde(deserialize_with = "strict")] WriteMessage);

// Keep the original bytes until typed decoding has checked duplicate keys.
// A second shape check rejects positional structs, explicit null for omitted
// fields and object-shaped unit variants, including for non-CLI callers.
fn strict<'de, D: Deserializer<'de>, T: DeserializeOwned + Serialize>(
    d: D,
) -> std::result::Result<T, D::Error> {
    let raw = Box::<serde_json::value::RawValue>::deserialize(d)?;
    if raw.get().len() > 1024 * 1024 {
        return Err(D::Error::custom("input_too_large"));
    }
    let invalid = || D::Error::custom("invalid_input");
    let msg: T = serde_json::from_str(raw.get()).map_err(|_| invalid())?;
    let shape: Value = serde_json::from_str(raw.get()).map_err(|_| invalid())?;
    if contains_nul(&shape) || serde_json::to_value(&msg).map_err(|_| invalid())? != shape {
        return Err(invalid());
    }
    Ok(msg)
}

impl Request {
    pub(crate) fn protocol(&self) -> &'static str {
        match self.0.schema {
            Protocol::V1 => SCHEMA,
            Protocol::V2 => "clade.project.v2",
        }
    }
    pub(crate) fn inbox(&self, actor: &str) -> Result<Value> {
        // Do not retain untrusted configuration, e.g. rejected parameters, in audit.
        if matches!(
            self.0.change,
            Change::Profile { .. }
                | Change::Acceptance { .. }
                | Change::WorkPropose(_)
                | Change::Control(_)
                | Change::Renew { .. }
                | Change::Publish { .. }
                | Change::Merge { .. }
                | Change::Trial(_)
                | Change::TrialConsume(_)
                | Change::Withdraw { .. }
        ) {
            let bytes = serde_json::to_vec(self).map_err(|_| Error::CorruptData)?;
            return Ok(
                json!({"actor":actor,"schema":self.protocol(),"request_id":self.id(),"input_sha256":crate::knowledge::hash(&bytes)}),
            );
        }
        Ok(json!({"actor":actor,"request":self}))
    }

    pub(crate) fn id(&self) -> &EventId {
        &self.0.request_id
    }
}

#[derive(Deserialize, Serialize)]
struct WriteMessage {
    schema: Protocol,
    workspace: WorkspaceId,
    request_id: EventId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base_rev: Option<u64>,
    #[serde(flatten)]
    change: Change,
}

#[derive(Deserialize, Serialize)]
#[serde(
    tag = "op",
    content = "payload",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum Change {
    #[serde(rename = "profile.put")]
    Profile {
        id: EventId,
        repo_id: RepositoryId,
        body: Box<ProjectProfile>,
    },
    #[serde(rename = "acceptance.put")]
    Acceptance {
        id: EventId,
        repo_id: RepositoryId,
        body: Box<AcceptanceSpec>,
    },
    #[serde(rename = "work.propose")]
    WorkPropose(Box<work::Proposal>),
    #[serde(rename = "work.control")]
    Control(work::context::Command),
    #[serde(rename = "work.renew")]
    Renew {
        order: clade_engine::RunId,
        reference: String,
    },
    #[serde(rename = "publish.request")]
    Publish {
        order: clade_engine::RunId,
        reference: String,
    },
    #[serde(rename = "merge.request")]
    Merge {
        order: clade_engine::RunId,
        reference: String,
    },
    #[serde(rename = "work.trial")]
    Trial(work::TrialRequest),
    #[serde(rename = "work.trial.consume")]
    TrialConsume(work::Consumption),
    #[serde(rename = "work.withdraw")]
    Withdraw {
        order: clade_engine::RunId,
        action: Purpose,
        digest: String,
        reason: String,
    },
    Idea {
        id: DocumentId,
        repository: RepositoryId,
        body: String,
        origin: String,
    },
    Design {
        id: DocumentId,
        idea: DocumentRef,
        repository: RepositoryId,
        draft: Draft,
    },
    Amend {
        id: DocumentId,
        idea: DocumentRef,
        repository: RepositoryId,
        draft: Draft,
    },
    #[serde(rename = "plan.amend")]
    AmendPlan {
        acceptance: Box<PlanBinding>,
        id: DocumentId,
        design: DocumentRef,
        body: String,
    },
    Plan {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        acceptance: Option<Box<PlanBinding>>,
        id: DocumentId,
        design: DocumentRef,
        body: String,
    },
    Restore {
        id: DocumentId,
        revision: Revision,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(transparent)]
pub struct Query(#[serde(deserialize_with = "strict")] ReadMessage);

#[derive(Deserialize, Serialize)]
struct ReadMessage {
    schema: Protocol,
    workspace: WorkspaceId,
    #[serde(flatten)]
    read: Lookup,
}

#[derive(Deserialize, Serialize)]
#[serde(
    tag = "op",
    content = "payload",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum Lookup {
    #[serde(rename = "registry.current")]
    Registry {
        repo_id: RepositoryId,
    },
    #[serde(rename = "profile.get")]
    Profile {
        reference: Reference,
    },
    #[serde(rename = "acceptance.get")]
    Acceptance {
        reference: Reference,
    },
    #[serde(rename = "contract.impact")]
    Impact {
        reference: Reference,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<DocumentRef>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_contract: Option<Reference>,
    },
    #[serde(rename = "publication.get")]
    Publication {
        order: clade_engine::RunId,
        reference: String,
    },
    #[serde(rename = "candidate.object")]
    Object {
        order: clade_engine::RunId,
        reference: String,
        key: String,
    },
    #[serde(rename = "candidate.verify")]
    Verify {
        order: clade_engine::RunId,
        reference: String,
    },
    #[serde(rename = "work.get")]
    Work {
        order: clade_engine::RunId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<Purpose>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        serial: Option<i64>,
    },
    Show {
        document: DocumentRef,
    },
    Compare {
        document: DocumentRef,
        base_rev: Revision,
    },
    Outline {
        document: DocumentRef,
    },
    Read {
        document: DocumentRef,
        sid: String,
    },
    Export {
        document: DocumentRef,
    },
    Lineage {
        document: DocumentRef,
    },
}

impl Store {
    pub fn apply_project(&mut self, request: Request) -> Result<Value> {
        if request.0.workspace != self.workspace {
            return Err(Error::Unauthorized);
        }
        self.write(Write::Project(request))
    }

    pub fn query_project(&mut self, query: Query) -> Result<Value> {
        let Query(query) = query;
        if query.workspace != self.workspace {
            return Err(Error::Unauthorized);
        }
        let mut tx = Self::transaction(&mut self.client)?;
        crate::lock_workspace(&mut tx, self.workspace.as_str(), self.simulation)?;
        let mut ctx = Context {
            tx: &mut tx,
            workspace: &self.workspace,
            request: "",
        };
        if matches!(
            query.read,
            Lookup::Work { .. }
                | Lookup::Verify { .. }
                | Lookup::Object { .. }
                | Lookup::Publication { .. }
        ) && crate::has_holds(ctx.tx, ctx.workspace.as_str())?
        {
            return Err(Error::Unauthorized);
        }
        let native = matches!(query.schema, Protocol::V2);
        match &query.read {
            Lookup::Verify { order, reference }
            | Lookup::Object {
                order, reference, ..
            }
            | Lookup::Publication { order, reference } => {
                ctx.check_protocol(order, Some(reference), native)?
            }
            Lookup::Work {
                order,
                serial,
                action,
            } => {
                let kind = action.unwrap_or(Purpose::Develop);
                let serial = *serial;
                let row=ctx.tx.query_opt("SELECT bundle->>'schema' FROM clade.work_orders WHERE workspace=$1 AND work_order=$2 AND action=$3 AND ($4::bigint IS NULL OR serial=$4) ORDER BY serial DESC LIMIT 1", &[&ctx.workspace.as_str(),&order.as_str(),&kind.name(),&serial])?;
                if row.is_some_and(|r| (r.get::<_, &str>(0) == "clade.work.v2") != native) {
                    return refuse("unsupported_version");
                }
            }
            _ if native => return refuse("unsupported_capability"),
            _ => {}
        }
        let result = ctx.lookup_project(query.read)?;
        tx.commit()?;
        Ok(result)
    }
}

impl Context<'_, '_> {
    fn lookup_project(&mut self, read: Lookup) -> Result<Value> {
        let doc = match &read {
            Lookup::Registry { repo_id } => return self.registry_current(repo_id),
            Lookup::Profile { reference } => return self.get_profile(reference),
            Lookup::Acceptance { reference } => return self.get_acceptance(reference),
            Lookup::Publication { order, reference } => {
                return self.publication_status(order, reference);
            }
            Lookup::Object {
                order,
                reference,
                key,
            } => return self.verify_change(order, reference, Some(key)),
            Lookup::Verify { order, reference } => {
                return self.verify_change(order, reference, None);
            }
            Lookup::Work {
                order,
                action,
                serial,
            } => return self.work_status(order, action.unwrap_or(Purpose::Develop), *serial, None),
            Lookup::Impact {
                reference,
                after,
                after_contract,
            } => {
                return self.contract_impact(reference, after.as_ref(), after_contract.as_ref());
            }
            Lookup::Show { document }
            | Lookup::Compare { document, .. }
            | Lookup::Outline { document }
            | Lookup::Read { document, .. }
            | Lookup::Export { document }
            | Lookup::Lineage { document } => document,
        };
        let mut shown = self.show(doc)?;
        let content: Content = crate::decode(shown["content"].clone())?;
        if !content.is_project() {
            return refuse("wrong_document_kind");
        }
        let result = match read {
            Lookup::Registry { .. }
            | Lookup::Profile { .. }
            | Lookup::Acceptance { .. }
            | Lookup::Publication { .. }
            | Lookup::Object { .. }
            | Lookup::Verify { .. }
            | Lookup::Work { .. }
            | Lookup::Impact { .. } => unreachable!(),
            Lookup::Show { .. } => {
                shown["status"] = if shown["effective"] == json!(doc.revision) {
                    json!("frozen")
                } else if shown["head"] == json!(doc.revision) {
                    json!("draft")
                } else {
                    json!("historical")
                };
                if shown["head"] == json!(doc.revision) {
                    shown["revision_ref"] = json!(contracts::revision(
                        doc,
                        &content,
                        shown["generation"].as_u64().ok_or(Error::CorruptData)?
                    )?);
                }
                if let Content::ProjectPlanV1 {
                    acceptance: Some(b),
                    ..
                } = &content
                {
                    shown["binding_status"] = self.binding_status(&b.spec)?;
                }
                shown
            }
            Lookup::Compare { document, base_rev } => {
                if base_rev.0 >= document.revision.0 {
                    return refuse("invalid_revision");
                }
                let base = DocumentRef {
                    id: document.id.clone(),
                    revision: base_rev,
                };
                let old = self.show(&base)?;
                json!({"base":base,"document":document,"changed_fields":crate::documents::changed_fields(&old["content"],&shown["content"])})
            }
            Lookup::Outline { document } => self.read(document, None)?,
            Lookup::Read { document, sid } => self.read(document, Some(sid))?,
            Lookup::Export { document } => self.export(document)?,
            Lookup::Lineage { document } => self.lineage(document)?,
        };
        Ok(result)
    }
}

impl Content {
    fn is_project(&self) -> bool {
        matches!(
            self,
            Self::ProjectIdeaV1 { .. } | Self::ProjectDesignV1 { .. } | Self::ProjectPlanV1 { .. }
        )
    }
}

impl Context<'_, '_> {
    // Use the authoritative head, never client-supplied repository or generation
    // on a plan. The first revision fixes affiliation for every historical read.
    fn project_dependency(&mut self, idea: &DocumentRef, repository: &RepositoryId) -> Result<()> {
        match self.current(idea)?.content {
            Content::ProjectIdeaV1 {
                repository: repo, ..
            } if repo == *repository => Ok(()),
            Content::ProjectIdeaV1 { .. } => refuse("repository_mismatch"),
            _ => refuse("wrong_document_kind"),
        }
    }

    fn design_generation(&mut self, design: &DocumentRef) -> Result<NonZeroU64> {
        let head = self.current(design)?;
        let Content::ProjectDesignV1 {
            idea, repository, ..
        } = head.content
        else {
            return refuse("wrong_document_kind");
        };
        self.project_dependency(&idea, &repository)?;
        Ok(head.generation)
    }

    fn check_protocol(
        &mut self,
        order: &clade_engine::RunId,
        reference: Option<&str>,
        native: bool,
    ) -> Result<()> {
        if crate::has_holds(self.tx, self.workspace.as_str())? {
            return Err(Error::Unauthorized);
        }
        let row=self.tx.query_opt("SELECT w.bundle->>'schema' FROM clade.work_orders w WHERE workspace=$1 AND work_order=$2 AND action='develop' AND ($3::text IS NULL OR EXISTS (SELECT FROM clade.change_sets c WHERE c.workspace=w.workspace AND c.digest=w.digest AND c.reference=$3)) ORDER BY serial DESC LIMIT 1", &[&self.workspace.as_str(),&order.as_str(),&reference])?;
        if row.is_some_and(|r| (r.get::<_, &str>(0) == "clade.work.v2") != native) {
            return refuse("unsupported_version");
        }
        Ok(())
    }
    pub(crate) fn write_project(&mut self, req: Request) -> Result<Value> {
        let Request(req) = req;
        let native = matches!(req.schema, Protocol::V2);
        match &req.change {
            Change::WorkPropose(_) => {}
            Change::Control(cmd) => self.check_protocol(&cmd.order, None, native)?,
            Change::Withdraw { order, .. } => self.check_protocol(order, None, native)?,
            Change::Renew { order, reference }
            | Change::Publish { order, reference }
            | Change::Merge { order, reference } => {
                self.check_protocol(order, Some(reference), native)?
            }
            _ if native => return refuse("unsupported_capability"),
            _ => {}
        }
        let base = req.base_rev.unwrap_or(0);
        let amend_plan = matches!(req.change, Change::AmendPlan { .. });
        let change = match req.change {
            Change::AmendPlan {
                id,
                design,
                body,
                acceptance,
            } => Change::Plan {
                id,
                design,
                body,
                acceptance: Some(acceptance),
            },
            Change::Profile { id, repo_id, body } => {
                return self.put_profile(id, repo_id, base, *body);
            }
            Change::Acceptance { id, repo_id, body } => {
                return self.put_acceptance(id, repo_id, base, *body);
            }
            Change::Control(cmd) => return self.control_reader(cmd, base),
            Change::WorkPropose(input) => return self.propose_work(*input, base, native),
            Change::Renew { order, reference } => {
                return self.renew_forensics(&order, &reference, base);
            }
            Change::Publish { order, reference } => {
                return self.request_publication(&order, &reference, Purpose::SubmitPr, base);
            }
            Change::Merge { order, reference } => {
                return self.request_publication(&order, &reference, Purpose::Merge, base);
            }
            Change::Trial(input) => return self.propose_trial(input, base),
            Change::TrialConsume(input) => return self.consume_trial(input, base),
            Change::Withdraw {
                order,
                action,
                digest,
                reason,
            } => return self.withdraw_work(&order, action, base, &digest, &reason),
            other => other,
        };
        let id = match &change {
            Change::Profile { .. }
            | Change::Acceptance { .. }
            | Change::WorkPropose(_)
            | Change::Control(_)
            | Change::Renew { .. }
            | Change::Publish { .. }
            | Change::Merge { .. }
            | Change::Trial(_)
            | Change::TrialConsume(_)
            | Change::AmendPlan { .. }
            | Change::Withdraw { .. } => unreachable!(),
            Change::Idea { id, .. }
            | Change::Design { id, .. }
            | Change::Amend { id, .. }
            | Change::Plan { id, .. }
            | Change::Restore { id, .. } => id.clone(),
        };
        let prior = self.compare(&id, base)?;
        let old = prior.as_ref().map(|h| &h.content);
        let amend = matches!(change, Change::Amend { .. });
        let base_number = sql_number(base)?;
        let frozen = prior
            .as_ref()
            .is_some_and(|h| h.effective == Some(base_number));
        if old.is_some_and(|c| !c.is_project()) {
            return refuse("wrong_document_kind");
        }
        if frozen != (amend || amend_plan) {
            return refuse(if frozen { "frozen" } else { "not_effective" });
        }
        let mut generation = prior.as_ref().map_or(NonZeroU64::MIN, |h| h.generation);
        let mut restored = None;
        let content = match change {
            Change::Profile { .. }
            | Change::Acceptance { .. }
            | Change::WorkPropose(_)
            | Change::Control(_)
            | Change::Renew { .. }
            | Change::Publish { .. }
            | Change::Merge { .. }
            | Change::Trial(_)
            | Change::TrialConsume(_)
            | Change::AmendPlan { .. }
            | Change::Withdraw { .. } => unreachable!(),
            Change::Idea {
                repository,
                body,
                origin,
                ..
            } => {
                text(&origin)?;
                Content::ProjectIdeaV1 {
                    repository,
                    body,
                    origin,
                }
            }
            Change::Design {
                idea,
                repository,
                draft,
                ..
            }
            | Change::Amend {
                idea,
                repository,
                draft,
                ..
            } => Content::ProjectDesignV1 {
                idea,
                repository,
                draft,
            },
            Change::Plan {
                design,
                body,
                acceptance,
                ..
            } => {
                generation = self.design_generation(&design)?;
                Content::ProjectPlanV1 {
                    acceptance,
                    design,
                    generation,
                    body,
                }
            }
            Change::Restore { revision, .. } => {
                if revision.0.get() >= base {
                    return refuse("invalid_revision");
                }
                restored = Some(sql_number(revision.0.get())?);
                let doc = DocumentRef {
                    id: id.clone(),
                    revision,
                };
                crate::decode(self.show(&doc)?["content"].clone())?
            }
        };
        text(content.body())?;
        match (&content, old) {
            (
                Content::ProjectIdeaV1 { repository, .. },
                Some(Content::ProjectIdeaV1 {
                    repository: prev, ..
                }),
            ) if repository == prev => {}
            (
                Content::ProjectDesignV1 {
                    idea, repository, ..
                },
                Some(Content::ProjectDesignV1 {
                    idea: prev,
                    repository: repo,
                    ..
                }),
            ) if repository == repo && idea.id == prev.id => {}
            (
                Content::ProjectPlanV1 { design, .. },
                Some(Content::ProjectPlanV1 { design: prev, .. }),
            ) if design.id == prev.id => {}
            (_, None) => {}
            _ => return refuse("stale_binding"),
        }
        if let Content::ProjectDesignV1 {
            idea,
            repository,
            draft,
        } = &content
        {
            self.project_dependency(idea, repository)?;
            if !valid_rules(&draft.paths) {
                return refuse("invalid_path");
            }
        }
        if let Content::ProjectPlanV1 {
            design,
            generation: bound,
            acceptance,
            ..
        } = &content
        {
            if restored.is_some() && self.design_generation(design)? != *bound {
                return refuse("stale_binding");
            }
            if let Some(binding) = acceptance {
                self.check_binding(binding, design)?;
            } else if matches!(
                old,
                Some(Content::ProjectPlanV1 {
                    acceptance: Some(_),
                    ..
                })
            ) {
                return refuse("binding_required");
            }
            generation = *bound;
        }
        if amend {
            generation = generation.checked_add(1).ok_or(Error::CorruptData)?;
            self.retire(&id, Some(generation))?;
        }
        let doc = self.append_with(id, base, generation, content, None, restored)?;
        Ok(json!({"document":doc,"status":"draft"}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_request_rejects_explicit_null_and_non_string_schema() {
        let valid = include_str!("../../../fixtures/m5-5/idea.json");
        assert!(serde_json::from_str::<Request>(valid).is_ok());
        let mut v: Value = serde_json::from_str(valid).unwrap();
        v["base_rev"] = Value::Null;
        assert!(serde_json::from_value::<Request>(v).is_err());
        let duplicate = valid.replace("\"body\":", "\"body\":\"other\",\"body\":");
        assert!(serde_json::from_str::<Request>(&duplicate).is_err());
        let mut invalid: Value = serde_json::from_str(valid).unwrap();
        invalid["schema"] = json!({"clade.project.v1":null});
        assert!(serde_json::from_value::<Request>(invalid).is_err());
    }

    #[test]
    fn public_query_requires_a_literal_schema_string() {
        let mut v: Value =
            serde_json::from_str(include_str!("../../../fixtures/m5-5/show.json")).unwrap();
        assert!(serde_json::from_value::<Query>(v.clone()).is_ok());
        let mut positional = v.clone();
        positional["payload"]["document"] = json!(["P", 1]);
        assert!(serde_json::from_value::<Query>(positional).is_err());
        v["schema"] = json!({"clade.project.v1":null});
        assert!(serde_json::from_value::<Query>(v).is_err());
    }
}

#[cfg(test)]
mod contract_tests {
    use super::*;
    #[test]
    fn malformed_contracts_do_not_reach_the_database() {
        let values: Value = serde_json::from_str(include_str!(
            "../../../fixtures/m5-5/contracts/vectors.json"
        ))
        .unwrap();
        let write = |name: &str| {
            json!({"schema":SCHEMA,"workspace":"library","op":format!("{name}.put"),"request_id":"r","payload":{"id":name,"repo_id":"local-books","body":values["vectors"][2][name]["body"]}}).to_string()
        };
        let profile = write("profile");
        let spec = write("acceptance");
        assert!(serde_json::from_str::<Request>(&profile).is_ok());
        assert!(serde_json::from_str::<Request>(&spec).is_ok());
        for raw in [
            profile.replace("\"seconds\":60", "\"seconds\":60,\"seconds\":60"),
            profile.replace("\"seconds\":60", "\"seconds\":60.0"),
            profile.replace("\"version\":1", "\"version\":1,\"version\":1"),
            spec.replace("\"required\":true", "\"required\":true,\"required\":true"),
            spec.replace(
                "\"timeout_ms\":1000",
                "\"timeout_ms\":1000,\"timeout_ms\":1000",
            ),
            spec.replace("\"expected\":", "\"issuer\":true,\"expected\":"),
            spec.replace("\"tasks\":", "\"shell\":true,\"tasks\":"),
        ] {
            assert!(serde_json::from_str::<Request>(&raw).is_err());
        }
    }
}
