use crate::{Context, Error, Mutation, Result, Task, decode, model::Content, refuse, sql_number};
use clade_engine::fixed::{Binding, covers, valid_path, valid_rules};
use clade_engine::{DocumentId, DocumentRef, RepositoryId, Revision};
use serde::Serialize;
use serde_json::{Value, json};
use std::num::NonZeroU64;

pub(crate) struct Head {
    pub reference: DocumentRef,
    pub effective: Option<i64>,
    pub generation: NonZeroU64,
    pub content: Content,
}

#[derive(Serialize)]
pub(crate) struct Rule {
    pub document: DocumentRef,
    pub generation: i64,
    pub suspended: bool,
}

fn positive(n: i64) -> Result<NonZeroU64> {
    n.try_into()
        .ok()
        .and_then(NonZeroU64::new)
        .ok_or(Error::CorruptData)
}

// Compare only documented fields, never return the conflicting snapshot itself.
pub(crate) fn changed_fields(old: &Value, new: &Value) -> Vec<&'static str> {
    [
        "/body",
        "/design",
        "/generation",
        "/draft/body",
        "/draft/paths",
        crate::legacy::SCOPE_FIELD,
        "/idea",
        "/origin",
        "/repository",
        "/acceptance",
    ]
    .into_iter()
    .filter(|p| old.pointer(p) != new.pointer(p))
    .collect()
}

pub(crate) fn text(body: &str) -> Result<()> {
    if body.trim().is_empty() || body.len() > 65536 {
        return refuse("invalid_text");
    }
    Ok(())
}

impl Context<'_, '_> {
    pub fn ideas(&mut self, term: &str) -> Result<Value> {
        text(term)?;
        let rows = self.tx.query(
            "SELECT doc, snapshot FROM clade.revisions WHERE workspace=$1
             AND snapshot->>'kind'='idea' AND strpos(lower(snapshot->>'body'),lower($2))>0
             ORDER BY doc LIMIT 20",
            &[&self.workspace.as_str(), &term],
        )?;
        Ok(
            json!({"candidates":rows.iter().map(|r|json!({"id":r.get::<_,String>(0),"revision":1,
            "content":r.get::<_,Value>(1)})).collect::<Vec<_>>()}),
        )
    }

    pub fn show(&mut self, doc: &DocumentRef) -> Result<Value> {
        let row = self
            .tx
            .query_opt(
                "SELECT snapshot,parent,head,effective,generation FROM clade.revisions
             JOIN clade.visible_documents USING(workspace,doc) WHERE workspace=$1 AND doc=$2 AND rev=$3",
                &[
                    &self.workspace.as_str(),
                    &doc.id.as_str(),
                    &sql_number(doc.revision.0.get())?,
                ],
            )?
            .ok_or_else(|| Error::Refused(json!({"error":"not_found"})))?;
        Ok(
            json!({"document":doc, "content":row.get::<_,Value>(0), "parent":row.get::<_,Option<i64>>(1),
            "head":row.get::<_,i64>(2),"effective":row.get::<_,Option<i64>>(3),"generation":row.get::<_,i64>(4)}),
        )
    }

    pub(crate) fn head(&mut self, id: &DocumentId) -> Result<Option<Head>> {
        let Some(row) = self.tx.query_opt(
            "SELECT head,effective,generation,snapshot FROM clade.visible_documents
             JOIN clade.revisions USING(workspace,doc) WHERE workspace=$1 AND doc=$2 AND head=rev",
            &[&self.workspace.as_str(), &id.as_str()],
        )?
        else {
            return Ok(None);
        };
        Ok(Some(Head {
            reference: DocumentRef {
                id: id.clone(),
                revision: Revision(positive(row.get(0))?),
            },
            effective: row.get(1),
            generation: positive(row.get(2))?,
            content: decode(row.get(3))?,
        }))
    }

    pub fn current(&mut self, doc: &DocumentRef) -> Result<Head> {
        match self.head(&doc.id)? {
            Some(h) if h.reference == *doc => Ok(h),
            Some(_) => refuse("stale_binding"),
            None => refuse("not_found"),
        }
    }

    // The workspace row is locked before this comparison, through commit.
    pub(crate) fn compare(&mut self, id: &DocumentId, base: u64) -> Result<Option<Head>> {
        let current = self.head(id)?;
        let head = current.as_ref().map_or(0, |h| h.reference.revision.0.get());
        if head != base {
            // Only compare revisions that exist in this locked workspace.
            // Return changed field names, not an unbounded copy of both bodies.
            let changed = if let Some(h) = current.as_ref().filter(|_| base > 0 && base < head) {
                let old = self.show(&DocumentRef {
                    id: id.clone(),
                    revision: Revision(NonZeroU64::new(base).ok_or(Error::CorruptData)?),
                })?;
                let new = json!(h.content);
                changed_fields(&old["content"], &new)
            } else {
                Vec::new()
            };
            return Err(Error::Refused(
                json!({"error":"revision_conflict","base_rev":base,
                "head":head,"document":id,"changed_fields":changed}),
            ));
        }
        Ok(current)
    }

    pub(crate) fn append(
        &mut self,
        id: DocumentId,
        base: u64,
        generation: NonZeroU64,
        content: Content,
    ) -> Result<DocumentRef> {
        self.append_with(id, base, generation, content, None, None)
    }

    pub(crate) fn append_with(
        &mut self,
        id: DocumentId,
        base: u64,
        generation: NonZeroU64,
        content: Content,
        explicit: Option<&str>,
        restored: Option<i64>,
    ) -> Result<DocumentRef> {
        let ws = self.workspace.as_str();
        let rev = sql_number(base)?.checked_add(1).ok_or(Error::CorruptData)?;
        let number = sql_number(generation.get())?;
        if base == 0 {
            self.tx.execute("INSERT INTO clade.documents(workspace,doc,head,generation) VALUES($1,$2,1,$3)",
                &[&ws,&id.as_str(),&number])?;
        } else if self.tx.execute(
            "UPDATE clade.documents SET head=$3,generation=$4 WHERE workspace=$1 AND doc=$2 AND head=$5",
            &[&ws,&id.as_str(),&rev,&number,&sql_number(base)?])? != 1 {
            return Err(Error::CorruptData);
        }
        self.tx.execute(
            "INSERT INTO clade.revisions(workspace,doc,rev,parent,snapshot) VALUES($1,$2,$3,$4,$5)",
            &[
                &ws,
                &id.as_str(),
                &rev,
                &(rev > 1).then_some(rev - 1),
                &json!(content),
            ],
        )?;
        crate::knowledge::record(self.tx, ws, id.as_str(), rev, &content, explicit, restored)?;
        Ok(DocumentRef {
            id,
            revision: Revision(positive(rev)?),
        })
    }

    pub fn mutate(&mut self, command: Mutation) -> Result<Value> {
        let amend = matches!(command, Mutation::Amend { .. });
        let document = match command {
            Mutation::RequestRelease {
                run,
                action,
                ttl_seconds,
            } => return self.request_release(run, action, ttl_seconds),
            Mutation::Schedule {
                run,
                capability,
                budget_seconds,
                attempts,
            } => return self.schedule(run, capability, budget_seconds, attempts),
            Mutation::Control { run, epoch, action } => return self.control(&run, epoch, action),
            Mutation::DisableDevice { device } => return self.disable_device(&device),
            Mutation::Workflow { base_rev, yaml } => return self.publish(base_rev, yaml),
            Mutation::Propose {
                plan,
                previous,
                target,
            } => return self.propose(plan, previous, target),
            Mutation::Idea {
                id,
                body,
                origin,
                distinct_from,
                reason,
            } => {
                self.compare(&id, 0)?;
                text(&body)?;
                text(&origin)?;
                text(&reason)?;
                if distinct_from.len() > 20 {
                    return refuse("too_many_references");
                }
                for candidate in &distinct_from {
                    if !matches!(self.current(candidate)?.content, Content::Idea { .. }) {
                        return refuse("wrong_document_kind");
                    }
                }
                self.append(
                    id,
                    0,
                    NonZeroU64::MIN,
                    Content::Idea {
                        body,
                        origin,
                        distinct_from,
                        reason,
                    },
                )?
            }
            Mutation::Design {
                id,
                idea,
                repository,
                draft,
            } => {
                self.compare(&id, 0)?;
                text(&draft.body)?;
                if !valid_rules(&draft.paths) {
                    return refuse("invalid_path");
                }
                if !matches!(self.current(&idea)?.content, Content::Idea { .. }) {
                    return refuse("wrong_document_kind");
                }
                self.append(
                    id,
                    0,
                    NonZeroU64::MIN,
                    Content::Design {
                        idea,
                        repository,
                        draft,
                    },
                )?
            }
            Mutation::Patch {
                id,
                base_rev,
                draft,
            }
            | Mutation::Amend {
                id,
                base_rev,
                draft,
            } => {
                let base = base_rev.get();
                let h = self.compare(&id, base)?.ok_or(Error::CorruptData)?;
                let Content::Design {
                    idea, repository, ..
                } = h.content
                else {
                    return refuse("wrong_document_kind");
                };
                if (h.effective == Some(sql_number(base)?)) != amend {
                    return refuse(if amend { "not_effective" } else { "frozen" });
                }
                text(&draft.body)?;
                if !valid_rules(&draft.paths) {
                    return refuse("invalid_path");
                }
                let generation = h
                    .generation
                    .checked_add(u64::from(amend))
                    .ok_or(Error::CorruptData)?;
                if amend {
                    self.retire(&id, Some(generation))?;
                }
                self.append(
                    id,
                    base,
                    generation,
                    Content::Design {
                        idea,
                        repository,
                        draft,
                    },
                )?
            }
            Mutation::Plan {
                id,
                base_rev,
                design,
                body,
            } => {
                text(&body)?;
                if let Some(previous) = self.compare(&id, base_rev)? {
                    let Content::Plan { design: old, .. } = previous.content else {
                        return refuse("wrong_document_kind");
                    };
                    if old.id != design.id {
                        return refuse("stale_binding");
                    }
                    self.retire(&id, None)?;
                }
                let head = self.current(&design)?;
                if !matches!(head.content, Content::Design { .. }) {
                    return refuse("wrong_document_kind");
                }
                let generation = head.generation;
                let plan = self.append(
                    id,
                    base_rev,
                    generation,
                    Content::Plan {
                        body,
                        design: design.clone(),
                        generation,
                    },
                )?;
                self.enqueue(Task::Review {
                    binding: Binding {
                        design,
                        generation,
                        plan: plan.clone(),
                    },
                })?;
                plan
            }
            Mutation::Start {
                approval,
                run,
                plan,
                path,
                base,
                pr,
                executor,
            } => {
                let serial = self.check_permit(&plan, &path, &base, pr, approval)?;
                let result = self.start(run.clone(), plan.clone(), path, base, pr, executor)?;
                if let Some(serial) = serial {
                    self.tx.execute(
                        "INSERT INTO clade.run_cards VALUES ($1,$2,$3,$4)",
                        &[
                            &self.workspace.as_str(),
                            &run.as_str(),
                            &plan.id.as_str(),
                            &serial,
                        ],
                    )?;
                }
                return Ok(result);
            }
            Mutation::Reconcile { run } => return self.reconcile(run),
            Mutation::Reclaim { run } => return self.reclaim(run),
            other => return self.edit(other),
        };
        Ok(json!({"document":document}))
    }

    pub fn rules(&mut self, repository: &RepositoryId, path: &str) -> Result<Vec<Rule>> {
        if !valid_path(path) {
            return refuse("invalid_path");
        }
        if self
            .tx
            .query_opt(
                "SELECT 1 FROM clade.repository_holds WHERE workspace=$1 AND repository=$2",
                &[&self.workspace.as_str(), &repository.as_str()],
            )?
            .is_some()
        {
            return Err(Error::Unauthorized);
        }
        let mut rules = Vec::new();
        let rows = self.tx.query(
            "SELECT doc,head,effective,generation,snapshot,EXISTS (
                 SELECT 1 FROM clade.work_orders o JOIN clade.work_grants g USING(workspace,digest)
                 WHERE o.workspace=$1 AND o.action='develop' AND g.effect='activate'
                 AND o.bundle#>>'{binding,design,id}'=d.doc
                 AND (o.bundle#>>'{binding,design,revision}')::bigint=d.effective)
             FROM clade.visible_documents d
             JOIN clade.revisions USING(workspace,doc) WHERE workspace=$1 AND rev=effective
             AND snapshot->>'kind' IN ('design','project_design_v1') AND snapshot->>'repository'=$2 ORDER BY doc",
            &[&self.workspace.as_str(), &repository.as_str()],
        )?;
        for row in rows {
            let (paths, project) = match decode(row.get(4))? {
                Content::Design { draft, .. } => (draft.paths, false),
                // A manually set effective pointer is not a signed design.
                Content::ProjectDesignV1 { draft, .. } => (draft.paths, !row.get::<_, bool>(5)),
                _ => return Err(Error::CorruptData),
            };
            if covers(&paths, path) {
                let effective: i64 = row.get(2);
                rules.push(Rule {
                    document: DocumentRef {
                        id: row
                            .get::<_, String>(0)
                            .try_into()
                            .map_err(|_| Error::CorruptData)?,
                        revision: Revision(positive(effective)?),
                    },
                    generation: row.get(3),
                    suspended: project || row.get::<_, i64>(1) != effective,
                });
            }
        }
        Ok(rules)
    }

    pub fn authorized(&mut self, binding: &Binding, path: &str) -> Result<RepositoryId> {
        let design = self.current(&binding.design)?;
        let plan = self.current(&binding.plan)?;
        let Content::Design { repository, .. } = design.content else {
            return refuse("wrong_document_kind");
        };
        let ws = self.workspace.as_str();
        let dr = sql_number(binding.design.revision.0.get())?;
        let pr = sql_number(binding.plan.revision.0.get())?;
        if design.generation != binding.generation
            || design.effective != Some(dr)
            || plan.effective != Some(pr)
            || self
                .tx
                .query_opt(
                    "SELECT 1 FROM clade.approvals WHERE workspace=$1 AND plan=$2 AND rev=$3
                AND design=$4 AND design_rev=$5 AND generation=$6",
                    &[
                        &ws,
                        &binding.plan.id.as_str(),
                        &pr,
                        &binding.design.id.as_str(),
                        &dr,
                        &sql_number(binding.generation.get())?,
                    ],
                )?
                .is_none()
        {
            return refuse("not_approved");
        }
        // M1 can prove exactly one design. Never silently ignore a new rule.
        let rules = self.rules(&repository, path)?;
        if rules.len() != 1 || rules[0].document != binding.design || rules[0].suspended {
            return refuse("path_binding_mismatch");
        }
        Ok(repository)
    }
}
