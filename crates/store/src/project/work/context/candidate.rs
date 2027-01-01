//! Staged bytes belong to one attempt. Rebuild outside the authority lock;
//! both passes read the same immutable manifest, parts and baseline.
use super::*;
use clade_engine::{
    delivery::sha256,
    project::candidate::{Baseline, CHUNK, Chunk, EditPlan, Edits, Execution, File, difference},
};

pub(super) struct Snapshot {
    grant: String,
    fence: Fence,
    plan: EditPlan,
    base: Baseline,
    exec: Execution,
    bytes: Vec<File>,
    review: Option<Value>,
}
pub(super) struct Prepared {
    grant: String,
    fence: Fence,
    pub(super) record: Value,
    pub(super) reference: String,
}
impl Snapshot {
    pub(super) fn verify_preview(&self) -> Result<()> {
        if let Some(identity) = &self.review {
            let (git, patch) = publication::git::Material {
                base: self.base.clone(),
                edits: self.bytes.clone(),
                record: json!({"schema":2,"body":{"baseline":self.plan.snapshot}}),
            }
            .preview()?;
            if identity["git"] != git
                || identity["patch"] != hash(patch.as_bytes())
                || identity["page_hashes"] != agent::page_hashes(&patch)
            {
                return refuse("stale_diff");
            }
        }
        Ok(())
    }
    pub(super) fn build(self, b: &Value, device: &SourceId) -> Result<Prepared> {
        if let Some(suite) = &self.plan.toolchain.processors {
            let observed = self
                .exec
                .observation
                .as_ref()
                .ok_or_else(|| invalid("invalid_observation"))?;
            if !observed.valid(suite)
                || observed.reason != clade_engine::project::processor::Reason::Pass
                || observed.attempt != self.fence.epoch
                || self
                    .review
                    .as_ref()
                    .map_or(observed.draft_or_commit != self.exec.response_sha256, |r| {
                        r["draft"] != observed.draft_or_commit
                    })
                || observed.input_manifest_digest
                    != clade_engine::project::processor::projected(
                        suite,
                        &self.base,
                        &self.exec.files,
                    )
                    .map_err(invalid)?
            {
                return refuse("invalid_observation");
            }
        }
        let edits = Edits {
            edits: self.bytes,
            test: self.exec.test.clone(),
        };
        if let Some(suite) = &self.plan.toolchain.processors
            && self.review.is_none()
            && json!(&edits).to_string().len() > suite.limits.output
        {
            return refuse("output_overflow");
        }
        if digest("edits", &edits).map_err(invalid)? != self.exec.response_sha256 {
            return refuse("response_mismatch");
        }
        let (tree, diff, mut entries) = difference(
            &self.plan,
            &self.base,
            &edits,
            b["repo_id"].as_str().ok_or(Error::CorruptData)?,
        )
        .map_err(invalid)?;
        for e in &mut entries {
            for side in ["before", "after"] {
                if e.get(side).is_none() {
                    continue;
                }
                let key=digest("object",&json!({"workspace":b["workspace"],"repo_id":b["repo_id"],"grant":self.grant,"epoch":self.fence.epoch,"path":e["path"],"side":side,"sha256":e[side]["sha256"]})).map_err(invalid)?;
                e[side]["content"] = json!({"workspace":b["workspace"],"repo_id":b["repo_id"],"key":key,"bytes":e[side]["bytes"],"sha256":e[side]["sha256"],"media_type":"text/plain;charset=utf-8"});
            }
        }
        let subject = json!({"order":self.fence.run,"binding":b["binding"],"profile":b["profile"],"spec":b["acceptance"],"base":self.plan.base,"repo_id":b["repo_id"],
            "policy_rev":b["policy_ref"]["rev"],"policy_digest":b["policy_ref"]["digest"],"access_epoch":b["access_epoch"],"plan_digest":b["scope"]["plan"]["content_digest"]});
        let mut body = json!({"subject":subject,"development_grant":self.grant,"device":device,"fence":self.fence,"tool_ref":self.plan.toolchain,
            "scope_ref":b["scope_digest"],"consumed_context_ref":self.exec.consumed,"base_tree":self.plan.base_tree,"entries":entries,
            "candidate_tree":tree,"diff_digest":diff,"execution_ref":digest("execution",&self.exec).map_err(invalid)?});
        let version = self.plan.version();
        if let Some(identity) = self.review {
            if identity["tree"] != json!(tree) || identity["diff"] != diff {
                return refuse("stale_diff");
            }
            body["confirmation"] = identity;
        }
        if let Some(r) = self.plan.snapshot {
            body["baseline"] = json!(r);
        }
        let record = json!({"kind":"change_set","schema":version,"workspace":b["workspace"],"repo_id":b["repo_id"],"origin":b["origin"],"id":self.fence.instance,"rev":1,"body":body});
        Ok(Prepared {
            grant: self.grant,
            fence: self.fence,
            reference: digest_version("change_set", &record, version).map_err(invalid)?,
            record,
        })
    }
}

impl Context<'_, '_> {
    pub(super) fn edit_record(&mut self, l: &Lease) -> Result<Option<Value>> {
        Ok(self.tx.query_opt("SELECT result FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND result->>'kind'='edited'",&[&self.workspace.as_str(),&l.hash,&l.fence.epoch])?.map(|r|r.get(0)))
    }
    pub(super) fn record_edits(
        &mut self,
        l: &Lease,
        consumed: &str,
        response: &str,
    ) -> Result<Value> {
        l.editor()?;
        let (last, round) = self.latest_turn(l)?;
        if round == 0 || last != consumed {
            return refuse("stale_context");
        }
        if !sha256(response) || self.edit_record(l)?.is_some() {
            return refuse("invalid_execution");
        }
        Ok(json!({"kind":"edited","consumed":consumed,"response_sha256":response}))
    }
    pub(super) fn upload_manifest(&mut self, l: &Lease) -> Result<Option<Execution>> {
        let r=self.tx.query_opt("SELECT result->'execution' FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND result->>'kind'='collecting'",&[&self.workspace.as_str(),&l.hash,&l.fence.epoch])?;
        r.map(|row| decode(row.get(0))).transpose()
    }
    pub(super) fn begin_upload(&mut self, l: &Lease, execution: &Execution) -> Result<Value> {
        let plan = l.editor()?;
        if self.upload_manifest(l)?.is_some() {
            return refuse("already_collecting");
        }
        let (last, round) = self.latest_turn(l)?;
        if round == 0 || execution.consumed != last {
            return refuse("stale_context");
        }
        self.check_observation(l, execution)?;
        if execution.test.as_str() != plan.test_id()
            || execution.exit > 1
            || !sha256(&execution.response_sha256)
        {
            return refuse("invalid_execution");
        }
        let edited = self
            .edit_record(l)?
            .ok_or_else(|| invalid("edits_required"))?;
        if edited["response_sha256"] != execution.response_sha256 || edited["consumed"] != last {
            return refuse("response_mismatch");
        }
        let wire:String=self.tx.query_one("SELECT result#>>'{manifest,wire_sha256}' FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND result->>'kind'='consumed' AND result->>'consumed'=$4",&[&self.workspace.as_str(),&l.hash,&l.fence.epoch,&last])?.get(0);
        if wire != execution.wire_sha256 {
            return refuse("input_mismatch");
        }
        plan.validate(&execution.files).map_err(invalid)?;
        Ok(json!({"kind":"collecting","execution":execution,"advisory":true}))
    }
    pub(super) fn add_part(&mut self, l: &Lease, chunk: &Chunk) -> Result<Value> {
        l.editor()?;
        if l.agent() {
            self.agent_permit(l)?;
        }
        let exec = self
            .upload_manifest(l)?
            .ok_or_else(|| invalid("manifest_required"))?;
        let file = exec
            .files
            .iter()
            .find(|f| f.path == chunk.path)
            .ok_or_else(|| invalid("path_denied"))?;
        let data = chunk.decode(file).map_err(invalid)?;
        let ws = self.workspace.as_str();
        let index = chunk.index as i32;
        if self.tx.execute("INSERT INTO clade.candidate_parts VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING",
            &[&ws,&l.hash,&l.fence.epoch,&chunk.path,&index,&chunk.sha256,&data])?==0 {
            let row=self.tx.query_one("SELECT sha256,content FROM clade.candidate_parts WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND path=$4 AND part=$5",&[&ws,&l.hash,&l.fence.epoch,&chunk.path,&index])?;
            if row.get::<_,&str>(0)!=chunk.sha256 || row.get::<_,&[u8]>(1)!=data {return refuse("part_conflict");}
            return refuse("part_exists");
        }
        Ok(json!({"kind":"stored","path":chunk.path,"index":index,"sha256":chunk.sha256}))
    }
    fn materials(
        &mut self,
        grant: &str,
        fence: &Fence,
        b: &Value,
        exec: Execution,
    ) -> Result<Snapshot> {
        let plan: EditPlan = decode(b["scope"]["editor"].clone())?;
        plan.validate(&exec.files).map_err(invalid)?;
        let base = self
            .work_authority(
                &decode(b["repo_id"].clone())?,
                Some(decode(b["authority_rev"].clone())?),
            )?
            .2
            .into_snapshot()
            .ok_or(Error::CorruptData)?;
        let review = if let Some(suite) = &plan.toolchain.processors {
            if b["scope"]["mode"] == "local" {
                Some(self.verify_agent_history(grant, fence, b, suite, &base, &exec)?)
            } else {
                self.verify_test_history(grant, fence, suite, &base, &exec)?;
                None
            }
        } else {
            None
        };
        let rows=self.tx.query("SELECT path,part,sha256,content FROM clade.candidate_parts WHERE workspace=$1 AND digest=$2 AND epoch=$3 ORDER BY path COLLATE \"C\",part",&[&self.workspace.as_str(),&grant,&fence.epoch])?;
        let mut pieces = rows.iter();
        let mut bytes = Vec::new();
        for file in &exec.files {
            let mut content = Vec::with_capacity(file.bytes);
            for n in 0..file.bytes.div_ceil(CHUNK) {
                let row = pieces.next().ok_or_else(|| invalid("incomplete_upload"))?;
                if row.get::<_, &str>(0) != file.path || row.get::<_, i32>(1) != n as i32 {
                    return refuse("incomplete_upload");
                }
                let piece = row.get::<_, &[u8]>(3);
                if hash(piece) != row.get::<_, &str>(2)
                    || piece.len() != CHUNK.min(file.bytes - n * CHUNK)
                {
                    return refuse("part_mismatch");
                }
                content.extend_from_slice(piece);
            }
            if content.len() != file.bytes || hash(&content) != file.sha256 {
                return refuse("content_mismatch");
            }
            bytes.push(File {
                path: file.path.clone(),
                text: String::from_utf8(content).map_err(|_| invalid("invalid_file"))?,
            });
        }
        if pieces.next().is_some() {
            return Err(Error::CorruptData);
        }
        Ok(Snapshot {
            grant: grant.into(),
            fence: fence.clone(),
            plan,
            base,
            exec,
            bytes,
            review,
        })
    }
    pub(super) fn draft_part(
        &mut self,
        l: &Lease,
        draft: &str,
        path: &str,
        source: &Selection,
    ) -> Result<Part> {
        let plan = l.editor()?;
        let exec = self
            .upload_manifest(l)?
            .ok_or_else(|| invalid("manifest_required"))?;
        if !plan.controlled()
            || draft != exec.response_sha256
            || !plan.writes.iter().any(|w| w.path == path)
        {
            return refuse("source_denied");
        }
        let snapshot = self.materials(&l.hash, &l.fence, &l.bundle, exec)?;
        let file = snapshot
            .bytes
            .iter()
            .find(|f| f.path == path)
            .ok_or_else(|| invalid("source_denied"))?;
        let text = file.text.clone();
        snapshot.build(&l.bundle, &l.device)?;
        Ok(Part {
            reference: json!({"class":"draft","source":source,"byte_range":[0,text.len()],"sha256":hash(text.as_bytes())}),
            text,
        })
    }
    pub(super) fn snapshot(&mut self, l: &Lease, consumed: &str) -> Result<Snapshot> {
        l.editor()?;
        let exec = self
            .upload_manifest(l)?
            .ok_or_else(|| invalid("manifest_required"))?;
        if exec.consumed != consumed || self.latest_turn(l)?.0 != consumed {
            return refuse("stale_context");
        }
        self.materials(&l.hash, &l.fence, &l.bundle, exec)
    }
    pub(super) fn adopt(&mut self, l: &Lease, consumed: &str, prepared: Prepared) -> Result<Value> {
        l.editor()?;
        if prepared.grant != l.hash
            || prepared.fence != l.fence
            || self.latest_turn(l)?.0 != consumed
            || prepared.record["body"]["consumed_context_ref"] != consumed
        {
            return refuse("stale_context");
        }
        if let Some(identity) = prepared.record["body"].get("confirmation")
            && identity != &self.agent_state(l)?["identity"]
        {
            return refuse("stale_diff");
        }
        // No more parts can fit after a complete snapshot: the manifest is
        // immutable and each declared slot has one append-only primary key.
        if self.tx.execute("INSERT INTO clade.change_sets(workspace,digest,epoch,reference,record) VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",&[&self.workspace.as_str(),&l.hash,&l.fence.epoch,&prepared.reference,&prepared.record])?!=1 {return refuse("already_sealed");}
        Ok(
            json!({"kind":"sealed","reference":prepared.reference,"candidate_tree":prepared.record["body"]["candidate_tree"],"diff_digest":prepared.record["body"]["diff_digest"]}),
        )
    }
    // Recovery checks immutable history without re-granting an expired order.
    pub(in crate::project::work) fn restore_material(
        &mut self,
        reference: &str,
    ) -> Result<publication::git::Material> {
        let row=self.tx.query_opt("SELECT s.record,r.result->'execution',a.device,w.bundle,w.digest,a.instance,a.epoch
            FROM clade.change_sets s JOIN clade.work_orders w USING(workspace,digest)
            JOIN clade.context_requests r USING(workspace,digest,epoch) JOIN clade.work_attempts a USING(workspace,digest,epoch)
            WHERE s.workspace=$1 AND s.reference=$2 AND a.status='sealed' AND r.result->>'kind'='collecting'",&[&self.workspace.as_str(),&reference])?.ok_or_else(||invalid("material_unavailable"))?;
        let record: Value = row.get(0);
        let b: Value = row.get(3);
        let grant: &str = row.get(4);
        let authority = self
            .work_authority(
                &decode(b["repo_id"].clone())?,
                Some(decode(b["authority_rev"].clone())?),
            )?
            .2;
        if digest_version("authority", &authority, work_version(&b)?).map_err(invalid)?
            != b["authority_digest"]
        {
            return refuse("material_unavailable");
        }
        let original = self
            .work_card(
                &decode(b["order"].clone())?,
                Purpose::Develop,
                Some(decode(b["serial"].clone())?),
            )
            .map_err(|_| invalid("material_unavailable"))?;
        if original.hash != grant || original.consumed != ["activate"] {
            return refuse("material_unavailable");
        }
        let fence: Fence = decode(record["body"]["fence"].clone())?;
        if fence.instance.as_str() != row.get::<_, &str>(5)
            || fence.epoch != row.get::<_, i64>(6)
            || digest_version("approval", &b, work_version(&b)?).map_err(invalid)? != grant
        {
            return refuse("change_mismatch");
        }
        let exec: Execution = decode(row.get(1))?;
        let mut previous = b["scope_digest"].clone();
        let events=self.tx.query("SELECT result FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND result->>'kind'='consumed' ORDER BY seq",&[&self.workspace.as_str(),&grant,&fence.epoch])?;
        for (i, event) in events.iter().enumerate() {
            let result: Value = event.get(0);
            let m = &result["manifest"];
            if m["previous"] != previous
                || m["round"] != i + 1
                || m["fence"] != json!(fence)
                || m["development"] != grant
                || result["consumed"]
                    != digest_version("consumed", m, work_version(&b)?).map_err(invalid)?
            {
                return refuse("material_unavailable");
            }
            previous = result["consumed"].clone();
        }
        if events.is_empty() || previous != exec.consumed {
            return refuse("material_unavailable");
        }
        let snapshot = self
            .materials(grant, &fence, &b, exec)
            .map_err(|e| match e {
                Error::Refused(_) => invalid("material_unavailable"),
                other => other,
            })?;
        let material = publication::git::Material {
            base: snapshot.base.clone(),
            edits: snapshot.bytes.clone(),
            record,
        };
        let rebuilt = snapshot.build(&b, &decode(json!(row.get::<_, &str>(2)))?)?;
        if rebuilt.reference != reference || rebuilt.record != material.record {
            return refuse("change_mismatch");
        }
        Ok(material)
    }
    pub(in crate::project::work) fn sealed_files(
        &mut self,
        b: &Value,
        reference: &str,
    ) -> Result<(Baseline, Vec<File>, Value)> {
        let order = decode(b["order"].clone())?;
        let verified = self.verify_change(&order, reference, None)?;
        let record = &verified["record"];
        let grant = record["body"]["development_grant"]
            .as_str()
            .ok_or(Error::CorruptData)?;
        let fence: Fence = decode(record["body"]["fence"].clone())?;
        let row=self.tx.query_one("SELECT result->'execution' FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND result->>'kind'='collecting'",&[&self.workspace.as_str(),&grant,&fence.epoch])?;
        let snapshot = self.materials(grant, &fence, b, decode(row.get(0))?)?;
        Ok((snapshot.base, snapshot.bytes, record.clone()))
    }
    pub(in crate::project) fn verify_change(
        &mut self,
        order: &RunId,
        reference: &str,
        key: Option<&str>,
    ) -> Result<Value> {
        // Integrity checks may outlive a card; this is not a new grant.
        // Original authority, current access epoch and repository visibility
        // must all still match. Byte retrieval additionally needs active rights.
        let ws = self.workspace.as_str();
        if crate::has_holds(self.tx, ws)? {
            return Err(Error::Unauthorized);
        }
        let row=self.tx.query_opt("SELECT w.serial,w.repo_id,w.authority_rev FROM clade.change_sets s JOIN clade.work_orders w USING(workspace,digest) JOIN clade.workspaces v USING(workspace)
            WHERE workspace=$1 AND w.work_order=$2 AND s.reference=$3 AND (w.bundle->>'access_epoch')::bigint=v.access_epoch AND w.action='develop'",
            &[&ws,&order.as_str(),&reference])?.ok_or_else(||invalid("not_found"))?;
        let repo = decode(json!(row.get::<_, &str>(1)))?;
        let (current, policy, _) = self.work_authority(&repo, None)?;
        if current != row.get::<_, i64>(2) || self.registry(&repo)?.rev != policy as u64 {
            return Err(Error::Unauthorized);
        }
        let card = self.work_card(order, Purpose::Develop, Some(row.get(0)))?;
        if key.is_some() && !card.approved()? {
            return refuse("not_approved");
        }
        let row=self.tx.query_opt("SELECT s.record,r.result->'execution',a.device FROM clade.change_sets s JOIN clade.context_requests r USING(workspace,digest,epoch) JOIN clade.work_attempts a USING(workspace,digest,epoch) WHERE s.workspace=$1 AND s.digest=$2 AND s.reference=$3 AND a.status='sealed' AND r.result->>'kind'='collecting'", &[&self.workspace.as_str(),&card.hash,&reference])?.ok_or_else(||invalid("not_found"))?;
        let record: Value = row.get(0);
        let fence: Fence = decode(record["body"]["fence"].clone())?;
        let snapshot = self.materials(&card.hash, &fence, &card.bundle, decode(row.get(1))?)?;
        let mut object = None;
        if let Some(key) = key {
            for entry in record["body"]["entries"]
                .as_array()
                .ok_or(Error::CorruptData)?
            {
                for (side, files) in [("after", &snapshot.bytes), ("before", &snapshot.base.files)]
                {
                    let locator = &entry[side]["content"];
                    if locator["key"] == key {
                        let file = files
                            .iter()
                            .find(|f| entry["path"] == f.path)
                            .ok_or(Error::CorruptData)?;
                        object = Some(json!({"object":locator,"text":file.text}));
                    }
                }
            }
            if object.is_none() {
                return refuse("not_found");
            }
        }
        let rebuilt = snapshot.build(&card.bundle, &decode(json!(row.get::<_, &str>(2)))?)?;
        if rebuilt.reference != reference || rebuilt.record != record {
            return refuse("change_mismatch");
        }
        if key.is_some() && self.now()? >= decode::<u64>(card.bundle["expires_at"].clone())? {
            return refuse("approval_expired");
        }
        if let Some(value) = object {
            return Ok(value);
        }
        Ok(
            json!({"reference":reference,"record":record,"verified_bytes":true,"trusted_evidence":false}),
        )
    }
}
impl Lease {
    pub(super) fn editor(&self) -> Result<EditPlan> {
        if self.reader.capability.mode != clade_engine::device::Mode::Edit
            || !self.scope()["editor"].is_object()
        {
            return refuse("read_only");
        }
        decode(self.scope()["editor"].clone())
    }
}
