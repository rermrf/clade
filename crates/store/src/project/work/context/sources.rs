//! Rebuild bytes from immutable revisions under the workspace lock. The device
//! can only select a signed section (heading + own body, never a subtree).
use super::*;
use crate::model::Content;
use clade_engine::{RepositoryId, project::canonical};

fn require_all_paths(v: &Value, paths: &[String]) -> Result<()> {
    if !decode::<Vec<String>>(v.clone())?
        .iter()
        .all(|p| paths.contains(p))
    {
        return refuse("source_denied");
    }
    Ok(())
}

fn rules(scope: &Value) -> Result<String> {
    let v = json!({"base":scope["base"],"rules":scope["rules"],"writes":scope["writes"],
        "allowed_reads":scope["allowed_reads"],"data_policy":scope["data_policy"]});
    String::from_utf8(canonical("rules", &v).map_err(invalid)?).map_err(|_| Error::CorruptData)
}

impl Context<'_, '_> {
    pub(in crate::project::work) fn project_sources(
        &self,
        scope: &mut Value,
        plan: &clade_engine::project::candidate::EditPlan,
        base: &clade_engine::project::candidate::Baseline,
    ) -> Result<()> {
        use clade_engine::{
            fixed::covers,
            project::candidate::{Upload, portable},
        };
        let suite = plan
            .toolchain
            .processors
            .as_ref()
            .ok_or(Error::CorruptData)?;
        let r = plan.snapshot.as_ref().ok_or(Error::CorruptData)?;
        let mut read = std::collections::BTreeSet::new();
        let mut code = vec![];
        let mut compile = vec![];
        for file in &base.files {
            if suite.compile.contains(&file.path) {
                compile.push(Upload::from(file));
            }
            if portable(&file.path) && covers(&plan.allowed_reads, &file.path) {
                read.insert(&file.path);
                let source = Selection::Code {
                    baseline_ref: r.manifest_ref.clone(),
                    blob_oid: r.format.object("blob", file.text.as_bytes()),
                    path: file.path.clone(),
                };
                code.push(json!({"source":source,"class":"code","sha256":hash(file.text.as_bytes()),"byte_range":[0,file.text.len()]}));
            }
        }
        if code.len() > 128 {
            return refuse("invalid_checkout");
        }
        for rule in &plan.writes {
            read.insert(&rule.path);
        }
        let mut checkout = read.clone();
        checkout.extend(&suite.compile);
        for range in &suite.required_code {
            let file = base
                .files
                .iter()
                .find(|f| f.path == range.path)
                .ok_or(Error::CorruptData)?;
            let text = file
                .text
                .get(range.start..range.end)
                .ok_or_else(|| invalid("invalid_range"))?;
            scope["mandatory"].as_array_mut().ok_or(Error::CorruptData)?.push(json!({"source":"baseline","baseline_ref":r.manifest_ref,"blob_oid":r.format.object("blob",file.text.as_bytes()),"reason":"code","path":range.path,"byte_range":[range.start,range.end],"sha256":hash(text.as_bytes())}));
        }
        scope["ranges"] = json!({"preserve":r,"checkout":checkout,"read":read,"compile":suite.compile,"write":plan.writes});
        scope["code"] = json!(code);
        scope["compile_manifest_digest"] =
            json!(clade_engine::project::processor::manifest(&compile).map_err(invalid)?);
        scope["processors_digest"] = json!(suite.fingerprint().map_err(invalid)?);
        scope["context_budget"]["processor"] = json!(suite.limits);
        Ok(())
    }
    pub(in crate::project::work) fn sign_reader(
        &mut self,
        scope: &mut Value,
        reader: &Reader,
        order: &RunId,
        paths: &[String],
    ) -> Result<()> {
        let text = rules(scope)?;
        let processor = scope["editor"]["toolchain"]["processors"].clone();
        let mandatory = scope["mandatory"]
            .as_array_mut()
            .ok_or(Error::CorruptData)?;
        mandatory.push(json!({"source":"rules","byte_range":[0,text.len()],"sha256":hash(text.as_bytes()),"reason":"paths"}));
        if reader.capability.mode == clade_engine::device::Mode::Edit {
            let item = mandatory.last_mut().ok_or(Error::CorruptData)?;
            item["role"] = json!("editor");
            if processor.is_object() {
                item["check"] = processor["test"]["id"].clone();
                let set: clade_engine::project::processor::Budget =
                    decode(processor["limits"].clone())?;
                item["window"] = json!(set.input_window().map_err(invalid)?);
            }
        }
        let parts = self.required_parts(scope)?;
        let fence = Fence {
            run: order.clone(),
            epoch: 1,
            instance: "0".repeat(36).try_into().map_err(invalid)?,
        };
        let limits = Limits::from_scope(scope, reader.turns)?;
        if scope["mode"] != "local" {
            let frame = assemble(&fence, reader.turns, &parts).map_err(invalid)?;
            limits.check(&Usage {
                bytes: parts.iter().map(|p| p.text.len()).sum(),
                reads: parts.len(),
                tokens: frame.len(),
                turns: 1,
                searches: 0,
                actions: if processor.is_object() { 3 } else { 0 },
                tests: usize::from(processor.is_object()),
                output_reserved: processor["limits"]["output"].as_u64().unwrap_or(0) as usize,
            })?;
        }
        let mut optional = vec![];
        for selection in &reader.optional {
            if let Selection::Section { document, .. } = selection
                && parts
                    .iter()
                    .any(|p| p.reference["revision"]["doc"] == json!(document))
            {
                return refuse("duplicate_source");
            }
            optional.push(
                self.optional_part(selection, &reader.capability.repository, paths)?
                    .reference,
            );
        }
        if let Some(Value::Array(code)) = scope
            .as_object_mut()
            .ok_or(Error::CorruptData)?
            .remove("code")
        {
            optional.extend(code);
        }
        scope["reader"] = json!(reader);
        scope["optional"] = json!(optional);
        scope["context_budget"]["window"] = if processor.is_object() {
            json!(
                decode::<clade_engine::project::processor::Budget>(processor["limits"].clone())?
                    .input_window()
                    .map_err(invalid)?
            )
        } else {
            json!(WINDOW)
        };
        scope["context_budget"]["searches"] = json!(8);
        if scope["mode"] == "local" {
            let mut reserve = Usage {
                bytes: parts.iter().map(|p| p.text.len()).sum(),
                reads: parts.len(),
                ..Default::default()
            };
            agent::minimum(scope, &parts, &mut reserve)?;
            limits.check(&reserve)?;
        }
        if processor.is_object()
            && json!({"parts":parts,"editor":scope["editor"],"optional":scope["optional"]})
                .to_string()
                .len()
                > 448 * 1024
        {
            return refuse("invalid_checkout");
        }
        Ok(())
    }

    pub(super) fn required_parts(&mut self, scope: &Value) -> Result<Vec<Part>> {
        let base = if scope["editor"].is_object() {
            self.work_authority(&decode(scope["profile"]["repo_id"].clone())?, None)?
                .2
                .into_snapshot()
        } else {
            None
        };
        let mut parts = vec![];
        for r in scope["mandatory"].as_array().ok_or(Error::CorruptData)? {
            let text = match r["source"].as_str() {
                Some("document") => self
                    .current(&decode(r["revision"]["doc"].clone())?)?
                    .content
                    .body()
                    .to_owned(),
                Some("contract") => {
                    let (spec, status) = self.acceptance(&decode(r["reference"].clone())?)?;
                    if status != "frozen" {
                        return refuse("stale_acceptance");
                    }
                    String::from_utf8(canonical("acceptance", &spec).map_err(invalid)?)
                        .map_err(|_| Error::CorruptData)?
                }
                Some("baseline") => base
                    .as_ref()
                    .and_then(|s| s.files.iter().find(|f| r["path"] == f.path))
                    .ok_or(Error::CorruptData)?
                    .text
                    .clone(),
                Some("rules") => rules(scope)?,
                _ => return Err(Error::CorruptData),
            };
            let text = if r["source"] == "baseline" && r.get("baseline_ref").is_some() {
                let [start, end]: [usize; 2] = decode(r["byte_range"].clone())?;
                text.get(start..end).ok_or(Error::CorruptData)?.to_owned()
            } else {
                if r["byte_range"] != json!([0, text.len()]) {
                    return Err(Error::CorruptData);
                }
                text
            };
            if r["sha256"] != hash(text.as_bytes()) {
                return Err(Error::CorruptData);
            }
            let mut reference = r.clone();
            reference["class"] = json!("required");
            parts.push(Part { reference, text });
        }
        Ok(parts)
    }

    fn optional_part(
        &mut self,
        source: &Selection,
        repo: &RepositoryId,
        paths: &[String],
    ) -> Result<Part> {
        let (mut reference, start, text) = match source {
            Selection::Code { .. } | Selection::Draft { .. } => return refuse("source_denied"),
            Selection::Section { document, sid } => {
                let head = self
                    .head(&document.id)?
                    .ok_or_else(|| invalid("invalid_source"))?;
                let (c, outline) = self.version(document)?;
                let historical = document.revision.0 < head.reference.revision.0;
                let allowed = match &c {
                    Content::Page {
                        repository: Some(r),
                        ..
                    } => r == repo,
                    Content::ProjectDesignV1 { repository, .. }
                    | Content::Design { repository, .. } => historical && repository == repo,
                    _ => false,
                };
                if !allowed || document.revision.0 > head.reference.revision.0 {
                    return refuse("invalid_source");
                }
                let section = outline.find(sid.as_str()).map_err(invalid)?;
                let text = c
                    .body()
                    .get(section.start..section.end)
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| invalid("invalid_source"))?;
                (
                    json!({"class":if historical {"historical"}else{"informative"},"head":head.reference.revision,
                    "revision_digest":digest("revision",&super::super::super::contracts::signed_content(&c)).map_err(invalid)?}),
                    section.start,
                    text.to_owned(),
                )
            }
            Selection::Appendix { run } => {
                // A legacy appendix has no verified v2 observations. Only
                // expose its historical locator, never the inferred fields.
                let mut notes = Vec::new();
                for path in paths {
                    for a in self.shipment_notes(repo, path, Some(run.as_str()))? {
                        if !notes.contains(&a) {
                            notes.push(a);
                        }
                    }
                }
                let legacy=self.tx.query_opt("SELECT appendix FROM clade.as_built a JOIN clade.delivery_receipts r USING(workspace,intent)
                    WHERE workspace=$1 AND a.run=$2 AND r.accepted AND appendix#>>'{manifest,repository}'=$3 AND appendix->>'path'=ANY($4)",
                    &[&self.workspace.as_str(),&run.as_str(),&repo.as_str(),&paths])?;
                if notes.len() == 1 && legacy.is_none() {
                    let a = &notes[0];
                    require_all_paths(&a["paths"], paths)?;
                    let content = json!({"stage":a["stage"],"commit":a["commit"],"artifact":a["operation"]["artifact"],"observed":a["results"]});
                    (
                        json!({"class":"informative","appendix":digest_version("as_built",a,2).map_err(invalid)?}),
                        0,
                        content.to_string(),
                    )
                } else {
                    if !notes.is_empty() {
                        return refuse("ambiguous_source");
                    }
                    let a: Value = legacy.ok_or_else(|| invalid("invalid_source"))?.get(0);
                    let text=json!({"legacy":true,"run":run,"path":a["path"],"commit":a["commit"],"stage":a["stage"],"artifact":a["artifact"]}).to_string();
                    (json!({"class":"historical"}), 0, text)
                }
            }
        };
        reference["source"] = json!(source);
        reference["byte_range"] = json!([start, start + text.len()]);
        reference["sha256"] = json!(hash(text.as_bytes()));
        Ok(Part { reference, text })
    }

    pub(super) fn permitted(&mut self, lease: &Lease, source: &Selection) -> Result<Part> {
        if let Selection::Draft { draft_ref, path } = source {
            return self.draft_part(lease, draft_ref, path, source);
        }
        let expected = lease.scope()["optional"]
            .as_array()
            .ok_or(Error::CorruptData)?
            .iter()
            .find(|r| r["source"] == json!(source))
            .ok_or_else(|| invalid("source_denied"))?;
        if let Selection::Code { path, .. } = source {
            let b = &lease.bundle;
            let data = self
                .work_authority(
                    &decode(b["repo_id"].clone())?,
                    Some(decode(b["authority_rev"].clone())?),
                )?
                .2
                .into_snapshot()
                .ok_or(Error::CorruptData)?;
            let file = data
                .files
                .into_iter()
                .find(|f| f.path == *path)
                .ok_or_else(|| invalid("source_denied"))?;
            if expected["sha256"] != hash(file.text.as_bytes()) {
                return refuse("stale_binding");
            }
            return Ok(Part {
                reference: expected.clone(),
                text: file.text,
            });
        }
        let paths: Vec<String> = decode(lease.bundle["paths"].clone())?;
        let part = self.optional_part(source, &lease.reader.capability.repository, &paths)?;
        if part.reference != *expected {
            return refuse("stale_binding");
        }
        Ok(part)
    }

    pub(super) fn restore_piece(&mut self, lease: &Lease, r: &Value) -> Result<Part> {
        let whole = self.permitted(lease, &decode(r["source"].clone())?)?;
        let [start, end]: [usize; 2] = decode(r["byte_range"].clone())?;
        let part = piece(&whole, start, end)?;
        if part.reference != *r {
            return Err(Error::CorruptData);
        }
        Ok(part)
    }
}

pub(super) fn piece(part: &Part, start: usize, end: usize) -> Result<Part> {
    let base: usize = decode(part.reference["byte_range"][0].clone())?;
    if start < base || start >= end {
        return refuse("invalid_range");
    }
    let text = part
        .text
        .get(start - base..end - base)
        .ok_or_else(|| invalid("invalid_range"))?
        .to_owned();
    let mut reference = part.reference.clone();
    reference["byte_range"] = json!([start, end]);
    reference["sha256"] = json!(hash(text.as_bytes()));
    Ok(Part { reference, text })
}
