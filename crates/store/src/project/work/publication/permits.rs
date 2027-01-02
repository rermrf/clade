//! One physical PR is permanently tied to a proposal link. All write paths
//! already hold the workspace row. Lock the link before its series. The last
//! event version is the projection CAS, with no separate mutable status cache.
use super::*;
mod dispatch;
#[cfg(feature = "delivery-lab")]
pub(super) mod driver;
use clade_engine::project::MergeKey;

fn slot(repository_id: i64, proposal: &Value, generation: i64, previous: Value) -> Result<Value> {
    let key = MergeKey::github(
        repository_id,
        decode(proposal["number"].clone())?,
        decode(proposal["head"].clone())?,
    )
    .map_err(invalid)?;
    let mut slot = json!({"key":key,"generation":generation});
    if previous.is_string() {
        slot["predecessor"] = previous;
    }
    Ok(slot)
}

fn intent(slot: &Value) -> Result<String> {
    require(
        slot["key"].is_object() && slot["generation"].is_i64(),
        "invalid_permit",
    )?;
    sum("merge_intent", &(&slot["key"], &slot["generation"]))
}

// Everything needed to identify the request survives loss of the worker.
// A recovered intent is a query key only, never a dispatch entitlement.
fn request_for(bundle: &Value, permit: &str) -> Result<Value> {
    let slot = &bundle["merge_slot"];
    Ok(
        json!({"intent":intent(slot)?,"permit":permit,"key":slot["key"],"generation":slot["generation"],
        "q":bundle["target"]["proposal"],"reference":bundle["publication"],"base":bundle["base"],
        "tree":bundle["target"]["candidate"]["tree"],"binding":bundle["destination"]["binding"]}),
    )
}

impl Context<'_, '_> {
    pub(in crate::project::work) fn freeze_permits(&mut self) -> Result<()> {
        let rows = self.tx.query(
            "SELECT p.reference,p.approval,p.digest,w.bundle
            FROM clade.permit_status p JOIN clade.merge_quarantine q USING(workspace)
            JOIN clade.work_orders w ON w.workspace=p.workspace AND w.digest=p.approval
            WHERE p.workspace=$1 AND p.state='unsent' AND NOT p.expired AND q.reason='restored_copy'
            ORDER BY p.reference,p.generation",
            &[&self.workspace.as_str()],
        )?;
        for row in rows {
            let r: &str = row.get(0);
            self.lock_series(r)?;
            let proof = request_for(&row.get(3), row.get(2))?;
            self.event(
                r,
                row.get(1),
                "uncertain",
                Some(row.get(2)),
                Some(text(&proof["intent"])?),
                &proof,
            )?;
        }
        Ok(())
    }
    pub(super) fn signature_current(&mut self, approval: &str) -> Result<bool> {
        Ok(self
            .tx
            .query_one(
                "SELECT floor(extract(epoch FROM recorded)*1000)::bigint+900000>clade.now_ms()
            FROM clade.work_reviews WHERE workspace=$1 AND digest=$2 ORDER BY seq DESC LIMIT 1",
                &[&self.workspace.as_str(), &approval],
            )?
            .get(0))
    }
    pub(super) fn check_merge_permit(&mut self, cmd: &Command) -> Result<Option<Value>> {
        let row=self.tx.query_opt("SELECT approval FROM clade.permit_status p JOIN clade.work_orders w ON w.workspace=p.workspace AND w.digest=p.approval
         WHERE p.workspace=$1 AND p.reference=$2 AND w.work_order=$3 AND
         (($4::text IS NULL AND (p.state='possibly_sent' OR p.frozen)) OR p.intent=$4)
         ORDER BY p.generation DESC LIMIT 1",
          &[&self.workspace.as_str(),&cmd.reference,&cmd.order.as_str(),&cmd.previous])?;
        if let Some(row) = row {
            let mut p = self
                .permit_status(&cmd.reference, Some(row.get(0)))?
                .ok_or(Error::CorruptData)?;
            p["outbound"] = json!(false);
            p["check_only"] = json!(true);
            return Ok(Some(p));
        }
        require(cmd.previous.is_none(), "not_pending")?;
        Ok(None)
    }
    fn lock_series(&mut self, r: &str) -> Result<()> {
        let ws = self.workspace.as_str();
        let row=self.tx.query_opt("SELECT repository_id,number FROM clade.proposal_links WHERE workspace=$1 AND reference=$2 FOR UPDATE",&[&ws,&r])?.ok_or_else(||invalid("proposal_required"))?;
        let repo: i64 = row.get(0);
        let number: i64 = row.get(1);
        self.tx.execute("INSERT INTO clade.merge_series(workspace,reference,repository_id,number,head)
            SELECT workspace,reference,$3,$4,record->'head' FROM clade.proposals WHERE workspace=$1 AND reference=$2 ORDER BY serial LIMIT 1 ON CONFLICT DO NOTHING",&[&ws,&r,&repo,&number])?;
        self.tx.query_one(
            "SELECT FROM clade.merge_series WHERE workspace=$1 AND reference=$2 FOR UPDATE",
            &[&ws, &r],
        )?;
        Ok(())
    }
    pub(super) fn permit_version(&mut self, r: &str) -> Result<i64> {
        Ok(self.tx.query_one("SELECT coalesce(max(version),0) FROM clade.permit_events WHERE workspace=$1 AND reference=$2",&[&self.workspace.as_str(),&r])?.get(0))
    }
    fn event(
        &mut self,
        r: &str,
        approval: &str,
        kind: &str,
        permit: Option<&str>,
        intent: Option<&str>,
        detail: &Value,
    ) -> Result<()> {
        let version = self.permit_version(r)? + 1;
        self.tx.execute("INSERT INTO clade.permit_events(workspace,reference,version,approval,kind,permit,intent,detail)
            VALUES($1,$2,$3,$4,$5,$6,$7,$8)",&[&self.workspace.as_str(),&r,&version,&approval,&kind,&permit,&intent,detail])?;
        Ok(())
    }
    pub(in crate::project::work) fn permit_status(
        &mut self,
        r: &str,
        approval: Option<&str>,
    ) -> Result<Option<Value>> {
        let row=self.tx.query_opt("SELECT to_jsonb(i)-'receipt' || jsonb_build_object('successor',s.digest,
            'ended',i.expired OR i.expires_ms<=clade.now_ms(),'historical',true)
            FROM clade.permit_status i LEFT JOIN clade.permit_issues s ON s.predecessor=i.digest
            WHERE i.workspace=$1 AND i.reference=$2 AND ($3::text IS NULL OR i.approval=$3) ORDER BY i.generation DESC LIMIT 1",
            &[&self.workspace.as_str(),&r,&approval])?;
        let Some(row) = row else { return Ok(None) };
        let mut v: Value = row.get(0);
        let reason = (if v["frozen"] == true {
            "conflict"
        } else if v["state"] != "unsent" {
            text(&v["state"])?
        } else if v["revoked"] == true {
            "revoked"
        } else if v["ended"] == true {
            "expired"
        } else {
            "recheck_required"
        })
        .to_owned();
        v["reason"] = json!(reason);
        v["available"] = json!(reason == "recheck_required" && v["successor"].is_null());
        v["version"] = json!(self.permit_version(r)?);
        Ok(Some(v))
    }
    fn clear_series(&mut self, r: &str) -> Result<()> {
        require(self.tx.query_opt("SELECT FROM clade.merge_quarantine WHERE workspace=$1
          UNION ALL SELECT FROM clade.permit_events WHERE workspace=$1 AND reference=$2 AND kind IN ('conflict','confirmed')
          UNION ALL SELECT FROM clade.permit_status WHERE workspace=$1 AND reference=$2 AND state='possibly_sent' LIMIT 1",
          &[&self.workspace.as_str(),&r])?.is_none(),"merge_blocked")
    }
    pub(super) fn next_permit(&mut self, r: &str, repo: i64, q: &Value) -> Result<Value> {
        let current = self.permit_status(r, None)?.unwrap_or(Value::Null);
        slot(
            repo,
            q,
            current["generation"].as_i64().unwrap_or(0) + 1,
            current["digest"].clone(),
        )
    }
    // A card's signed slot is reconstructed from its own historical opening,
    // including after a successor exists. Never reinterpret a v11/v12 card.
    pub(super) fn signed_slot(
        &mut self,
        r: &str,
        serial: i64,
        repo: i64,
        q: &Value,
    ) -> Result<Value> {
        if let Some(row)=self.tx.query_opt("SELECT e.detail FROM clade.work_orders w LEFT JOIN clade.permit_events e ON e.workspace=w.workspace AND e.approval=w.digest AND e.kind='opened'
            WHERE w.workspace=$1 AND w.action='merge' AND w.bundle->>'publication'=$2 AND w.serial=$3",
            &[&self.workspace.as_str(),&r,&serial])?{
            return row.get::<_,Option<Value>>(0).ok_or_else(||invalid("legacy_approval"));
        }
        self.next_permit(r, repo, q)
    }
    fn open_application(&mut self, r: &str) -> Result<Option<String>> {
        Ok(self.tx.query_opt("SELECT e.approval FROM clade.permit_events e WHERE workspace=$1 AND reference=$2 AND kind='opened'
           AND NOT EXISTS(SELECT FROM clade.permit_events x WHERE x.approval=e.approval AND x.kind IN ('closed','issued'))",
           &[&self.workspace.as_str(),&r])?.map(|r|r.get(0)))
    }
    pub(super) fn succession(&mut self, r: &str, replace: bool) -> Result<()> {
        self.lock_series(r)?;
        self.clear_series(r)?;
        let Some(p) = self.permit_status(r, None)? else {
            return Ok(());
        };
        let ws = self.workspace.as_str();
        let q = text(&p["q"])?;
        let stopped = self
            .tx
            .query_opt(
                "SELECT FROM clade.proposal_stops WHERE workspace=$1 AND reference=$2 AND q=$3",
                &[&ws, &r, &q],
            )?
            .is_some();
        let changed=self.tx.query_one("SELECT digest<>$3 FROM clade.proposals WHERE workspace=$1 AND reference=$2 ORDER BY serial DESC LIMIT 1",&[&ws,&r,&q])?.get::<_,bool>(0);
        if p["revoked"] == true {
            return require(stopped && (replace || changed), "permit_revoked");
        }
        if p["state"] == "not_applied" {
            return Ok(());
        }
        require(
            p["state"] == "unsent" && p["ended"] == true,
            "approval_used",
        )?;
        if p["expired"] != true {
            self.event(
                r,
                text(&p["approval"])?,
                "expired",
                Some(text(&p["digest"])?),
                None,
                &json!({}),
            )?;
        }
        Ok(())
    }
    pub(super) fn apply_merge(
        &mut self,
        order: &RunId,
        r: &str,
        serial: i64,
        b: Value,
    ) -> Result<Value> {
        self.succession(r, false)?;
        if let Some(active) = self.open_application(r)? {
            let last = self.work_card(order, Purpose::Merge, None)?;
            require(
                last.hash == active
                    && (last.replaceable()?
                        || (last.approved()? && !self.signature_current(&active)?)),
                "application_pending",
            )?;
            self.event(r, &active, "closed", None, None, &json!({}))?;
        }
        let slot = b["merge_slot"].clone();
        let repository = decode(b["destination"]["repository_id"].clone())?;
        self.check_key(r, &slot)?;
        require(
            slot == self.next_permit(r, repository, &b["proposal"])?,
            "stale_card",
        )?;
        let result = self.insert_work(order, Purpose::Merge, serial, b)?;
        self.event(r, text(&result["digest"])?, "opened", None, None, &slot)?;
        Ok(result)
    }
    pub(super) fn close_application(&mut self, r: &str) -> Result<()> {
        if let Some(active) = self.open_application(r)? {
            self.event(
                r,
                &active,
                "closed",
                None,
                None,
                &json!({"reason":"new_proposal"}),
            )?;
        }
        Ok(())
    }
    fn check_key(&mut self, r: &str, slot: &Value) -> Result<()> {
        require(self.tx.query_opt("SELECT FROM clade.merge_series WHERE workspace=$1 AND reference=$2 AND jsonb_build_object('provider',provider,'repository_id',repository_id,'number',number,'head',head)=$3",&[&self.workspace.as_str(),&r,&slot["key"]])?.is_some(),"target_mismatch")
    }
    pub(in crate::project::work) fn open_slot(&mut self, b: &Value) -> Result<()> {
        let r = text(&b["publication"])?;
        self.lock_series(r)?;
        self.clear_series(r)?;
        self.check_key(r, &b["merge_slot"])?;
        let hash = digest_version("approval", b, work_version(b)?).map_err(invalid)?;
        require(
            self.open_application(r)?.as_ref() == Some(&hash)
                && b["merge_slot"]
                    == self.next_permit(
                        r,
                        decode(b["destination"]["repository_id"].clone())?,
                        &b["proposal"],
                    )?,
            "approval_used",
        )
    }
    pub(super) fn issue_permit(
        &mut self,
        s: &State,
        cmd: &Command,
        evidence: &Value,
    ) -> Result<Value> {
        let card = self.approval(s, cmd, Op::Authorize)?;
        require(card.consumed.is_empty(), "approval_used")?;
        self.open_slot(&card.bundle)?;
        let ws = self.workspace.as_str();
        let r = &s.reference;
        let slot = &card.bundle["merge_slot"];
        let generation: i64 = decode(slot["generation"].clone())?;
        let prev = slot["predecessor"].as_str();
        let row=self.tx.query_one("SELECT seq,floor(extract(epoch FROM recorded)*1000)::bigint FROM clade.work_reviews WHERE workspace=$1 AND digest=$2 ORDER BY seq DESC LIMIT 1",&[&ws,&card.hash])?;
        let until = (row.get::<_, i64>(1) + 900000).min(decode(card.bundle["expires_at"].clone())?);
        let id = sum(
            "merge_permit",
            &json!({"approval":card.hash,"slot":slot,"proposal":s.proposal()?,"evidence":evidence,"expires_ms":until}),
        )?;
        let count=self.tx.execute("INSERT INTO clade.permit_issues(workspace,reference,generation,digest,predecessor,approval,seq,q,expires_ms)
          SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9 WHERE clade.now_ms()<$9",
          &[&ws,r,&generation,&id,&prev,&card.hash,&row.get::<_,i32>(0),&text(&evidence["q"])?,&until])?;
        require(count == 1, "approval_expired")?;
        self.event(r, &card.hash, "issued", Some(&id), None, slot)?;
        Ok(
            json!({"permit":id,"generation":generation,"predecessor":prev,"expires_ms":until,"merge_sent":false,"state":"unsent"}),
        )
    }
}
