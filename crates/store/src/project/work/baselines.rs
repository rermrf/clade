//! Local owner-only snapshot lifecycle. No source path or object bytes in a grant.
use super::{
    publication::git::{Objects, Repo, closure},
    *,
};
use crate::{Store, audit, has_holds, lock_workspace};
use clade_engine::{
    RepositoryId,
    delivery::sha256,
    project::{
        baseline::{BaselineRef, ManifestEntry},
        candidate::{Baseline, File, hash},
        digest_version,
    },
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    max_bytes: usize,
    max_objects: usize,
    page_size: usize,
    storage_bytes: i64,
    grace_seconds: i32,
}
impl Policy {
    fn fingerprint(&self) -> Result<String> {
        if !(1..=16 * 1024 * 1024).contains(&self.max_bytes)
            || !(3..=8192).contains(&self.max_objects)
            || !(1..=64).contains(&self.page_size)
            || !(1..=1_099_511_627_776).contains(&self.storage_bytes)
            || !(1..=31_536_000).contains(&self.grace_seconds)
        {
            return refuse("invalid_quota");
        }
        digest_version("retention_policy", self, 2).map_err(invalid)
    }
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, tag = "op", rename_all = "snake_case")]
pub enum Command {
    Stage {
        repo_id: RepositoryId,
        source_ref: EventId,
        base: GitOid,
        policy: Policy,
    },
    Pin {
        repo_id: RepositoryId,
        snapshot: String,
        rev: i64,
        policy_rev: i64,
        authority: String,
    },
    Page {
        repo_id: RepositoryId,
        snapshot: String,
        page: usize,
    },
    Verify {
        repo_id: RepositoryId,
        snapshot: String,
    },
    VerifyAll {},
    Freeze {},
    Resume {
        generation: i64,
        reconciliation: String,
    },
    Hold {
        repo_id: RepositoryId,
        snapshot: String,
        reason: EventId,
    },
    Release {
        repo_id: RepositoryId,
        snapshot: String,
        reason: EventId,
    },
    Retire {
        repo_id: RepositoryId,
        snapshot: String,
    },
    Collect {
        repo_id: RepositoryId,
        snapshot: String,
    },
}
struct Image {
    descriptor: BaselineRef,
    policy: Policy,
    manifest: Vec<ManifestEntry>,
    data: Baseline,
}
fn unavailable() -> Error {
    invalid("material_unavailable")
}
impl Image {
    fn objects(&self) -> Result<Objects> {
        let r = &self.descriptor;
        if r.retention_policy_ref != self.policy.fingerprint()?
            || self.manifest != r.verify(&self.data).map_err(invalid)?
        {
            return Err(unavailable());
        }
        let (_, mut all) = closure(&self.data.files, r.format)?;
        if all
            .insert(
                r.base.value.as_str().to_owned(),
                ("commit", self.data.commit.as_bytes().to_vec()),
            )
            .is_some()
        {
            return refuse("object_conflict");
        }
        if all.len() > self.policy.max_objects || r.byte_count > self.policy.max_bytes {
            return refuse("baseline_overflow");
        }
        Ok(all)
    }
    fn stored(&self, objects: &Objects) -> Result<i64> {
        let size = serde_json::to_vec(&(&self.descriptor, &self.policy, &self.manifest))
            .map_err(|_| Error::CorruptData)?
            .len();
        // Include a conservative, permanent identity allocation even if an
        // identical OID is shared. Collection releases only the actual bytes.
        Ok(
            (size + objects.len() * 192 + objects.values().map(|(_, b)| b.len()).sum::<usize>())
                as i64,
        )
    }
}
impl Store {
    // The archive is immutable; do not perform Git I/O under a workspace lock.
    // Recheck the same materialization watermark in the final transaction.
    fn check_caches(&mut self) -> Result<Vec<String>> {
        let ws = self.workspace.as_str();
        let mut tx = Self::transaction(&mut self.client)?;
        crate::check_installation(&mut tx, self.simulation, false)?;
        crate::lock_owner(&mut tx, ws)?;
        if has_holds(&mut tx, ws)? {
            return Err(Error::Unauthorized);
        }
        let ids = cache_roots(&mut tx, ws)?;
        tx.commit()?;
        for id in &ids {
            let mut tx = Self::transaction(&mut self.client)?;
            crate::check_installation(&mut tx, self.simulation, false)?;
            crate::lock_owner(&mut tx, ws)?;
            if has_holds(&mut tx, ws)? {
                return Err(Error::Unauthorized);
            }
            let row=tx.query_one("SELECT i.request,r.result FROM clade.publication_intents i JOIN clade.publication_receipts r USING(workspace,intent) WHERE workspace=$1 AND reference=$2 AND action='materialize'",&[&ws,id])?;
            let m = Context {
                tx: &mut tx,
                workspace: &self.workspace,
                request: "",
            }
            .restore_material(id)?;
            tx.commit()?;
            if m.materialize(&row.get(0), true)
                .map_err(|_| unavailable())?
                != row.get::<_, Value>(1)
            {
                return Err(unavailable());
            }
        }
        Ok(ids)
    }
    pub fn baseline(&mut self, cmd: Command) -> Result<Value> {
        if self.simulation
            && !matches!(
                cmd,
                Command::VerifyAll {} | Command::Freeze {} | Command::Resume { .. }
            )
        {
            return Err(Error::Unauthorized);
        }
        let checked = if matches!(cmd, Command::VerifyAll {} | Command::Resume { .. }) {
            match self.check_caches() {
                Ok(ids) => Some(ids),
                Err(e) => {
                    if matches!(cmd, Command::VerifyAll {})
                        && matches!(e, Error::Refused(_) | Error::CorruptData)
                    {
                        self.baseline(Command::Freeze {})?;
                    }
                    return Err(e);
                }
            }
        } else {
            None
        };
        let ws = self.workspace.as_str();
        let mut source = None;
        if let Command::Stage { base, policy, .. } = &cmd {
            policy.fingerprint()?;
            // Check authority before Git I/O, never wait for Git under a DB lock.
            let mut tx = Self::transaction(&mut self.client)?;
            lock_workspace(&mut tx, ws, false)?;
            if has_holds(&mut tx, ws)? {
                return Err(Error::Unauthorized);
            }
            tx.commit()?;
            source = Some(Repo::read_source(base, policy.max_bytes)?);
        }
        let mut tx = Self::transaction(&mut self.client)?;
        if matches!(
            cmd,
            Command::Freeze {} | Command::Resume { .. } | Command::VerifyAll {}
        ) {
            crate::check_installation(&mut tx, self.simulation, false)?;
            crate::lock_owner(&mut tx, ws)?;
        } else {
            lock_workspace(&mut tx, ws, false)?;
        }
        if has_holds(&mut tx, ws)? {
            return Err(Error::Unauthorized);
        }
        if let Some(ids) = checked
            && ids != cache_roots(&mut tx, ws)?
        {
            return refuse("stale_snapshot");
        }
        let id = uuid::Uuid::new_v4().to_string();
        let mut c = Context {
            tx: &mut tx,
            workspace: &self.workspace,
            request: &id,
        };
        let op = json!(&cmd)["op"].clone();
        c.tx.batch_execute("SAVEPOINT baseline_op")?;
        let result = match c.admin(cmd, source) {
            Ok(result) => result,
            Err(e) if op == "verify_all" => {
                // Integrity failures must outlive the unsuccessful command.
                c.tx.batch_execute("ROLLBACK TO SAVEPOINT baseline_op")?;
                let frozen = c.freeze()?;
                audit(
                    &mut tx,
                    ws,
                    &id,
                    &json!({"baseline":"integrity_failure"}),
                    &frozen,
                )?;
                tx.commit()?;
                return Err(e);
            }
            Err(e) => return Err(e),
        };
        audit(
            &mut tx,
            ws,
            &id,
            &json!({"baseline":op}),
            &json!({"snapshot":result.get("snapshot"),"rev":result.get("rev"),"verified":result.get("verified"),"generation":result.get("generation"),"reconciliation":result.get("reconciliation")}),
        )?;
        tx.commit()?;
        Ok(result)
    }
}
impl Context<'_, '_> {
    fn admin(&mut self, cmd: Command, source: Option<Baseline>) -> Result<Value> {
        use Command::*;
        let ws = self.workspace.as_str();
        match cmd {
            Stage {
                repo_id,
                source_ref,
                base,
                policy,
            } => {
                let data = source.ok_or_else(unavailable)?;
                let (descriptor, manifest) = BaselineRef::create(
                    self.workspace.clone(),
                    repo_id,
                    source_ref,
                    base,
                    &data,
                    policy.fingerprint()?,
                )
                .map_err(invalid)?;
                let image = Image {
                    descriptor,
                    manifest,
                    policy,
                    data,
                };
                self.stage(&image)?;
                Ok(json!({"snapshot":image.descriptor.manifest_ref,"baseline":image.descriptor}))
            }
            Freeze {} => self.freeze(),
            Resume {
                generation,
                reconciliation,
            } => self.resume(generation, &reconciliation),
            VerifyAll {} => self.verify_roots(),
            Verify { repo_id, snapshot } => {
                let image = self.image(repo_id.as_str(), &snapshot)?;
                Ok(json!({"snapshot":snapshot,"baseline":image.descriptor,"verified":true}))
            }
            Page {
                repo_id,
                snapshot,
                page,
            } => {
                let image = self.image(repo_id.as_str(), &snapshot)?;
                let mut pages = image.manifest.chunks(image.policy.page_size);
                if page >= pages.len() {
                    return refuse("invalid_page");
                }
                Ok(
                    json!({"snapshot":snapshot,"page":page,"pages":pages.len(),"entries":pages.nth(page).ok_or_else(unavailable)?}),
                )
            }
            Pin {
                repo_id,
                snapshot,
                rev,
                policy_rev,
                authority,
            } => {
                let repo = repo_id.as_str();
                let reg = self.registry(&repo_id)?;
                let image = self.image(repo, &snapshot)?;
                if rev <= 0
                    || reg.rev != policy_rev as u64
                    || !reg.body.enabled
                    || self.retired(repo, &snapshot)?
                {
                    return refuse("stale_binding");
                }
                let a: scope::Authority = from_record(authority.as_str())?;
                a.check_pin(&image.descriptor, &reg, &image.data)?;
                self.tx.execute(
                    "INSERT INTO clade.work_authorities VALUES($1,$2,$3,$4,$5)",
                    &[&ws, &repo, &rev, &policy_rev, &authority.as_str()],
                )?;
                self.tx.execute(
                    "INSERT INTO clade.baseline_roots VALUES($1,$2,$3,$4)",
                    &[&ws, &repo, &snapshot, &rev],
                )?;
                self.work_authority(&repo_id, Some(rev))?;
                Ok(json!({"snapshot":snapshot,"rev":rev,"status":"pinned"}))
            }
            Retire { repo_id, snapshot } => self.lifecycle(repo_id, snapshot, "retire", "owner"),
            Collect { repo_id, snapshot } => self.lifecycle(repo_id, snapshot, "collect", "owner"),
            Hold {
                repo_id,
                snapshot,
                reason,
            } => self.lifecycle(repo_id, snapshot, "hold", reason.as_str()),
            Release {
                repo_id,
                snapshot,
                reason,
            } => self.lifecycle(repo_id, snapshot, "release", reason.as_str()),
        }
    }
    fn retired(&mut self, repo: &str, id: &str) -> Result<bool> {
        Ok(self.tx.query_opt("SELECT 1 FROM clade.baseline_events WHERE workspace=$1 AND repo_id=$2 AND snapshot=$3 AND action='retire'",&[&self.workspace.as_str(),&repo,&id])?.is_some())
    }
    fn lifecycle(
        &mut self,
        repo: RepositoryId,
        id: String,
        action: &str,
        reason: &str,
    ) -> Result<Value> {
        let ws = self.workspace.as_str();
        let repo = repo.as_str();
        let key: &[&(dyn postgres::types::ToSql + Sync)] = &[&ws, &repo, &id];
        let image = self.image(repo, &id)?;
        if matches!(action, "retire" | "collect")
            && self
                .tx
                .query_one("SELECT clade.baseline_needed($1,$2,$3)", key)?
                .get::<_, bool>(0)
        {
            return refuse("snapshot_retained");
        }
        if action=="release" && self.tx.query_opt("SELECT FROM clade.baseline_events WHERE workspace=$1 AND repo_id=$2 AND snapshot=$3 AND action='hold' AND reason=$4",&[&ws,&repo,&id,&reason])?.is_none(){return refuse("unknown_hold");}
        if action == "collect" {
            let ready=self.tx.query_opt("SELECT FROM clade.baseline_events WHERE workspace=$1 AND repo_id=$2 AND snapshot=$3 AND action='retire' AND recorded+make_interval(secs=>$4::integer)<=clock_timestamp()",&[&ws,&repo,&id,&image.policy.grace_seconds])?;
            let holds=self.tx.query_one("SELECT count(*) FILTER (WHERE action='hold')-count(*) FILTER (WHERE action='release') FROM clade.baseline_events WHERE workspace=$1 AND repo_id=$2 AND snapshot=$3",key)?.get::<_,i64>(0);
            if ready.is_none() || holds != 0 {
                return refuse("snapshot_retained");
            }
        }
        if self.tx.execute("INSERT INTO clade.baseline_events(workspace,repo_id,snapshot,action,reason) VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",&[&ws,&repo,&id,&action,&reason])?!=1{return refuse("already_recorded");}
        if action == "collect" {
            self.tx.execute("DELETE FROM clade.baseline_objects WHERE workspace=$1 AND repo_id=$2 AND snapshot=$3",key)?;
        }
        Ok(json!({"snapshot":id,"action":action,"reason":reason}))
    }
    fn stage(&mut self, image: &Image) -> Result<()> {
        let r = &image.descriptor;
        let ws = self.workspace.as_str();
        let repo = r.repo_id.as_str();
        let id = &r.manifest_ref;
        let objects = image.objects()?;
        let size = image.stored(&objects)?;
        if self
            .tx
            .query_opt(
                "SELECT FROM clade.baselines WHERE workspace=$1 AND repo_id=$2 AND snapshot=$3",
                &[&ws, &repo, id],
            )?
            .is_some()
        {
            if self.retired(repo, id)? {
                return refuse("snapshot_retired");
            }
            let old = self.image(repo, id)?;
            if old.descriptor != *r
                || old.data.files != image.data.files
                || old.data.commit != image.data.commit
            {
                return refuse("object_conflict");
            }
            return Ok(());
        }
        let payload = objects
            .values()
            .map(|(_, bytes)| bytes.len() as i64)
            .sum::<i64>();
        let used=self.tx.query_one("SELECT coalesce(sum(stored_bytes-CASE WHEN EXISTS(SELECT FROM clade.baseline_events e WHERE (e.workspace,e.repo_id,e.snapshot)=(b.workspace,b.repo_id,b.snapshot) AND action='collect') THEN payload_bytes ELSE 0 END),0)::bigint FROM clade.baselines b WHERE workspace=$1",&[&ws])?.get::<_,i64>(0);
        if used + size > image.policy.storage_bytes {
            return refuse("storage_quota");
        }
        if self.tx.execute("INSERT INTO clade.baselines(workspace,repo_id,snapshot,descriptor,policy,manifest,stored_bytes,payload_bytes) VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT DO NOTHING",&[&ws,&repo,id,&json!(r),&json!(image.policy),&json!(image.manifest),&size,&payload])?==0{return refuse("snapshot_exists");}
        let mut ids = vec![];
        let mut kinds = vec![];
        let mut hashes = vec![];
        let mut data = vec![];
        for (key, (kind, bytes)) in objects {
            ids.push(key);
            kinds.push(kind);
            hashes.push(hash(&bytes));
            data.push(bytes);
        }
        let format = r.format.name();
        self.tx.execute("INSERT INTO clade.git_identities SELECT $1,$2,$3,* FROM unnest($4::text[],$5::text[],$6::text[]) ON CONFLICT DO NOTHING",&[&ws,&repo,&format,&ids,&kinds,&hashes])?;
        self.tx.execute("INSERT INTO clade.baseline_objects SELECT $1,$2,$3,$4,* FROM unnest($5::text[],$6::text[],$7::text[],$8::bytea[])",&[&ws,&repo,id,&format,&ids,&kinds,&hashes,&data]).map_err(|e|if e.code()==Some(&postgres::error::SqlState::FOREIGN_KEY_VIOLATION){invalid("object_conflict")}else{e.into()})?;
        self.image(repo, id)?;
        Ok(())
    }
    pub(super) fn pinned(&mut self, r: &BaselineRef, rev: i64) -> Result<Baseline> {
        let ws = self.workspace.as_str();
        let repo = r.repo_id.as_str();
        let id = &r.manifest_ref;
        if &r.workspace!=self.workspace || self.tx.query_opt("SELECT 1 FROM clade.baseline_roots WHERE workspace=$1 AND repo_id=$2 AND snapshot=$3 AND rev=$4",&[&ws,&repo,id,&rev])?.is_none(){return Err(unavailable());}
        let image = self.image(repo, id)?;
        if image.descriptor != *r {
            return Err(unavailable());
        }
        Ok(image.data)
    }
    fn image(&mut self, repo: &str, id: &str) -> Result<Image> {
        if !sha256(id) {
            return refuse("invalid_reference");
        }
        let key: &[&(dyn postgres::types::ToSql + Sync)] = &[&self.workspace.as_str(), &repo, &id];
        let row=self.tx.query_opt("SELECT descriptor,policy,manifest,stored_bytes,payload_bytes FROM clade.baselines WHERE workspace=$1 AND repo_id=$2 AND snapshot=$3",key)?.ok_or_else(unavailable)?;
        let r: BaselineRef = decode(row.get(0))?;
        let policy: Policy = decode(row.get(1))?;
        let manifest: Vec<ManifestEntry> = decode(row.get(2))?;
        if &r.workspace != self.workspace || r.repo_id.as_str() != repo || r.manifest_ref != id {
            return Err(unavailable());
        }
        let rows=self.tx.query("SELECT oid,kind,sha256,content,format FROM clade.baseline_objects WHERE workspace=$1 AND repo_id=$2 AND snapshot=$3",key)?;
        let mut bytes = std::collections::BTreeMap::new();
        for obj in &rows {
            let payload = obj.get::<_, &[u8]>(3);
            if obj.get::<_, &str>(4) != r.format.name() || hash(payload) != obj.get::<_, &str>(2) {
                return Err(unavailable());
            }
            bytes.insert(obj.get::<_, &str>(0), (obj.get::<_, &str>(1), payload));
        }
        let body = |id: &GitOid| -> Result<String> {
            String::from_utf8(
                bytes
                    .get(id.value.as_str())
                    .ok_or_else(unavailable)?
                    .1
                    .to_vec(),
            )
            .map_err(|_| unavailable())
        };
        let mut files = vec![];
        for entry in &manifest {
            files.push(File {
                path: entry.path.clone(),
                text: body(&entry.blob_oid)?,
            });
        }
        let data = Baseline {
            commit: body(&r.base)?,
            files,
            model_image: String::new(),
        };
        let image = Image {
            descriptor: r,
            policy,
            manifest,
            data,
        };
        let expected = image.objects()?;
        if expected.values().map(|(_, v)| v.len() as i64).sum::<i64>() != row.get::<_, i64>(4)
            || expected.len() != bytes.len()
            || image.stored(&expected)? != row.get::<_, i64>(3)
            || expected
                .iter()
                .any(|(k, (kind, v))| bytes.get(k.as_str()) != Some(&(*kind, v.as_slice())))
        {
            return Err(unavailable());
        }
        Ok(image)
    }
}

impl Context<'_, '_> {
    fn freeze(&mut self) -> Result<Value> {
        let ws = self.workspace.as_str();
        let generation:i64=self.tx.query_one("UPDATE clade.snapshot_gate SET generation=generation+1,frozen=true WHERE workspace=$1 RETURNING generation",&[&ws])?.get(0);
        // Restoring a lower watermark can lose an entire dispatch. The copy
        // cannot establish negative evidence from its own rows.
        self.tx.execute("INSERT INTO clade.merge_quarantine SELECT $1,'restored_copy' FROM clade.snapshot_gate g
          WHERE g.workspace=$1 AND NOT EXISTS(SELECT FROM pg_database d WHERE d.oid=g.database_oid AND d.datname=g.database_name AND d.datname=current_database())
          AND EXISTS(SELECT FROM clade.publication_bindings WHERE workspace=$1) ON CONFLICT DO NOTHING",&[&ws])?;
        self.freeze_permits()?;
        // No restored execution or browser session becomes active on resume.
        self.tx.execute(
            "UPDATE clade.workspaces SET access_epoch=access_epoch+1 WHERE workspace=$1",
            &[&ws],
        )?;
        self.tx.execute(
            "UPDATE clade.devices SET revoked=true WHERE workspace=$1 AND NOT revoked",
            &[&ws],
        )?;
        self.tx.execute("UPDATE clade.people SET invitation=NULL,invite_until=clock_timestamp() WHERE workspace=$1 AND invitation IS NOT NULL",&[&ws])?;
        for job in self.tx.query("SELECT run FROM clade.jobs WHERE workspace=$1 AND status IN ('queued','active','paused')",&[&ws])? {
            self.stop_job(&decode(json!(job.get::<_,&str>(0)))?)?;
        }
        self.tx
            .execute("DELETE FROM clade.sessions WHERE workspace=$1", &[&ws])?;
        self.tx
            .execute("DELETE FROM clade.ceremonies WHERE workspace=$1", &[&ws])?;
        Ok(json!({"frozen":true,"generation":generation}))
    }
    fn resume(&mut self, generation: i64, proof: &str) -> Result<Value> {
        let ws = self.workspace.as_str();
        if !sha256(proof) || self.tx.query_opt("SELECT FROM clade.snapshot_gate WHERE workspace=$1 AND generation=$2 AND frozen",&[&ws,&generation])?.is_none(){return refuse("recovery_required");}
        let mut result = self.verify_roots()?;
        if self.tx.query_opt("SELECT FROM clade.permit_status WHERE workspace=$1 AND (state='possibly_sent' OR frozen)
            UNION ALL SELECT FROM clade.merge_quarantine WHERE workspace=$1 LIMIT 1",&[&ws])?.is_some(){return refuse("possibly_sent");}
        if self.tx.query_opt("SELECT FROM clade.publication_intents i LEFT JOIN clade.publication_receipts r USING(workspace,intent) WHERE workspace=$1 AND r.intent IS NULL
            UNION ALL SELECT FROM clade.open_shipments WHERE workspace=$1
            UNION ALL SELECT FROM clade.delivery_dispatches d LEFT JOIN clade.delivery_receipts r USING(workspace,intent) WHERE workspace=$1 AND r.intent IS NULL LIMIT 1",&[&ws])?.is_some(){return refuse("possibly_sent");}
        self.tx.execute("UPDATE clade.snapshot_gate SET frozen=false,database_name=current_database(),database_oid=(SELECT oid FROM pg_database WHERE datname=current_database()) WHERE workspace=$1",&[&ws])?;
        result["generation"] = json!(generation);
        result["reconciliation"] = json!(proof);
        result["frozen"] = json!(false);
        Ok(result)
    }
    fn verify_roots(&mut self) -> Result<Value> {
        let ws = self.workspace.as_str();
        // Drive the check from both ends, including a missing or mismatched pin.
        let roots=self.tx.query("SELECT a.repo_id,a.rev,r.snapshot,a.record::jsonb#>>'{baseline,manifest_ref}' AS expected,
            EXISTS(SELECT FROM clade.baseline_events e WHERE (e.workspace,e.repo_id,e.snapshot)=(r.workspace,r.repo_id,r.snapshot) AND action='collect') AS collected,
            clade.baseline_needed(a.workspace,a.repo_id,r.snapshot) AS needed
            FROM clade.work_authorities a LEFT JOIN clade.baseline_roots r USING(workspace,repo_id,rev)
            WHERE a.workspace=$1 AND (r.snapshot IS NOT NULL OR a.record::jsonb ? 'baseline')",&[&ws])?;
        for row in &roots {
            if row.get::<_, Option<&str>>(2).is_none()
                || row.get::<_, Option<&str>>(2) != row.get::<_, Option<&str>>(3)
            {
                return Err(unavailable());
            }
            if row.get::<_, bool>(4) {
                if row.get::<_, bool>(5) {
                    return Err(unavailable());
                }
            } else {
                self.work_authority(&decode(json!(row.get::<_, &str>(0)))?, Some(row.get(1)))?;
            }
        }
        let rows=self.tx.query("SELECT repo_id,snapshot FROM clade.baselines b WHERE workspace=$1 AND NOT EXISTS(SELECT FROM clade.baseline_events e WHERE (e.workspace,e.repo_id,e.snapshot)=(b.workspace,b.repo_id,b.snapshot) AND action='collect') ORDER BY repo_id,snapshot",&[&ws])?;
        for row in &rows {
            self.image(row.get(0), row.get(1))?;
        }
        let changes=self.tx.query("SELECT s.reference FROM clade.work_attempts a JOIN clade.work_orders w USING(workspace,digest) LEFT JOIN clade.change_sets s USING(workspace,digest,epoch) WHERE workspace=$1 AND w.bundle->>'schema'='clade.work.v2' AND (a.status='sealed' OR s.reference IS NOT NULL)",&[&ws])?;
        for row in &changes {
            let reference = row.get::<_, Option<&str>>(0).ok_or_else(unavailable)?;
            let m = self.restore_material(reference)?;
            self.verify_receipts(reference, &m)?;
        }
        Ok(json!({"verified":rows.len(),"roots":roots.len(),"sealed":changes.len()}))
    }
    fn verify_receipts(&mut self, id: &str, material: &publication::git::Material) -> Result<()> {
        let ws = self.workspace.as_str();
        let subject = &material.record["body"]["subject"];
        let repo = decode(subject["repo_id"].clone())?;
        let mut head = None;

        let rows=self.tx.query("SELECT i.action,i.request,r.result,r.digest,i.intent,r.applied_ms FROM clade.publication_intents i
            JOIN clade.publication_receipts r USING(workspace,intent)
            WHERE workspace=$1 AND reference=$2 ORDER BY CASE i.action WHEN 'materialize' THEN 0 WHEN 'review' THEN 1 WHEN 'verify' THEN 2 ELSE 3 END",&[&ws,&id])?;
        for row in rows {
            let action: &str = row.get(0);
            let request: Value = row.get(1);
            let receipt: Value = row.get(2);
            let digest_value: &str = row.get(3);
            if request["reference"] != id
                || request["intent"] != row.get::<_, &str>(4)
                || request["action"] != action
                || digest("publication_receipt", &receipt).map_err(invalid)? != digest_value
            {
                return Err(unavailable());
            }
            if action == "materialize" {
                material.check_recorded(&request, &receipt)?;
                head = Some(receipt);
                continue;
            }
            let h = head.as_ref().ok_or_else(unavailable)?;
            if request["head"] != h["head"]
                || request["tree"] != h["tree"]
                || request["diff"] != h["diff"]
            {
                return Err(unavailable());
            }
            if matches!(action, "review" | "verify" | "ci") {
                self.verify_envelope(&repo, &request, &receipt, row.get(5))?;
            }
        }
        Ok(())
    }
}
fn cache_roots(tx: &mut postgres::Transaction<'_>, ws: &str) -> Result<Vec<String>> {
    Ok(tx.query("SELECT i.reference FROM clade.publication_intents i JOIN clade.publication_receipts r USING(workspace,intent)
        JOIN clade.change_sets s USING(workspace,reference) WHERE workspace=$1 AND action='materialize' AND s.record->>'schema'='2' ORDER BY i.reference",&[&ws])?.into_iter().map(|row|row.get(0)).collect())
}
