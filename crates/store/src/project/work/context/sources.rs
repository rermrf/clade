//! Rebuild bytes from immutable revisions under the workspace lock. The device
//! can only select a signed section (heading + own body, never a subtree).
use super::*;
use crate::model::Content;
use clade_engine::{RepositoryId, project::canonical};

fn rules(scope: &Value) -> Result<String> {
    let v = json!({"base":scope["base"],"rules":scope["rules"],"writes":scope["writes"],
        "allowed_reads":scope["allowed_reads"],"data_policy":scope["data_policy"]});
    String::from_utf8(canonical("rules", &v).map_err(invalid)?).map_err(|_| Error::CorruptData)
}

impl Context<'_, '_> {
    pub(in crate::project::work) fn sign_reader(
        &mut self,
        scope: &mut Value,
        reader: &Reader,
        order: &RunId,
        paths: &[String],
    ) -> Result<()> {
        let text = rules(scope)?;
        let mandatory = scope["mandatory"]
            .as_array_mut()
            .ok_or(Error::CorruptData)?;
        mandatory.push(json!({"source":"rules","byte_range":[0,text.len()],"sha256":hash(text.as_bytes()),"reason":"paths"}));
        if reader.capability.mode == clade_engine::device::Mode::Edit {
            mandatory.last_mut().ok_or(Error::CorruptData)?["role"] = json!("editor");
        }
        let parts = self.required_parts(scope)?;
        let fence = Fence {
            run: order.clone(),
            epoch: 1,
            instance: "0".repeat(36).try_into().map_err(invalid)?,
        };
        let frame = assemble(&fence, reader.turns, &parts).map_err(invalid)?;
        let limits = Limits::from_scope(scope, reader.turns)?;
        limits.check(&Usage {
            bytes: parts.iter().map(|p| p.text.len()).sum(),
            reads: parts.len(),
            tokens: frame.len(),
            turns: 1,
            searches: 0,
        })?;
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
        scope["reader"] = json!(reader);
        scope["optional"] = json!(optional);
        scope["context_budget"]["window"] = json!(WINDOW);
        scope["context_budget"]["searches"] = json!(8);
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
            if r["sha256"] != hash(text.as_bytes()) || r["byte_range"] != json!([0, text.len()]) {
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
                let row=self.tx.query_opt("SELECT appendix FROM clade.as_built a JOIN clade.delivery_receipts r USING(workspace,intent)
                    WHERE workspace=$1 AND a.run=$2 AND r.accepted AND appendix#>>'{manifest,repository}'=$3 AND appendix->>'path'=ANY($4)",
                    &[&self.workspace.as_str(),&run.as_str(),&repo.as_str(),&paths])?.ok_or_else(||invalid("invalid_source"))?;
                let a: Value = row.get(0);
                let text=json!({"legacy":true,"run":run,"path":a["path"],"commit":a["commit"],"stage":a["stage"],"artifact":a["artifact"]}).to_string();
                (json!({"class":"historical"}), 0, text)
            }
        };
        reference["source"] = json!(source);
        reference["byte_range"] = json!([start, start + text.len()]);
        reference["sha256"] = json!(hash(text.as_bytes()));
        Ok(Part { reference, text })
    }

    pub(super) fn permitted(&mut self, lease: &Lease, source: &Selection) -> Result<Part> {
        let expected = lease.scope()["optional"]
            .as_array()
            .ok_or(Error::CorruptData)?
            .iter()
            .find(|r| r["source"] == json!(source))
            .ok_or_else(|| invalid("source_denied"))?;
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
