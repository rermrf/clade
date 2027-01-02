//! A read-only, independently provisioned verification may outlive both the
//! developer and PR grants. It cannot create a new merge slot.
use super::*;

impl Store {
    pub(in crate::project::work::publication) fn check_closed(&mut self, s: &State) -> Result<()> {
        let m = self.publication_lock(|c| c.result_for(&s.reference, "merge"))?;
        let view = Endpoint::new(s)?.call(
            Op::Check,
            &format!("/snapshot/{}?state=all", s.reference),
            None,
        )?;
        let pr = &view["pulls"][0];
        require(
            view["base"] == m["commit"]
                && view["complete"] == true
                && view["total"] == 1
                && view["strict"] == true
                && view["protected"] == true
                && view["base_guard"] == true
                && view["protection"] == s.binding.hosted()?.protection
                && pr["open"] == false
                && pr["merged"] == m["commit"]
                && pr["number"] == s.proposal()?["number"]
                && pr["head"] == s.commit()?["head"]
                && pr["target"] == "main"
                && pr["head_repo"] == s.binding.hosted()?.repository_id
                && pr["base_repo"] == s.binding.hosted()?.repository_id,
            "base_mismatch",
        )
    }
}
impl Context<'_, '_> {
    fn original(&mut self, s: &State) -> Result<(String, Value)> {
        let ws = self.workspace.as_str();
        let row=self.tx.query_opt("SELECT w.digest,w.bundle FROM clade.permit_status p JOIN clade.work_orders w ON p.workspace=w.workspace AND p.approval=w.digest
           WHERE p.workspace=$1 AND p.reference=$2 AND p.state='confirmed' AND NOT (p.revoked OR p.frozen)
           AND NOT EXISTS(SELECT FROM clade.work_withdrawals x WHERE x.workspace=w.workspace AND x.digest IN(w.digest,w.bundle->>'parent_digest',w.bundle->>'development_digest'))",
           &[&ws,&s.reference])?.ok_or_else(||invalid("not_approved"))?;
        let b: Value = row.get(1);
        require(
            b["development_digest"] == s.grant
                && b["destination"]["binding"] == s.binding_hash()?
                && b["proposal"] == *s.proposal()?
                && !s.stopped
                && b["delivery_binding"].is_object(),
            "stale_card",
        )?;
        Ok((row.get(0), b))
    }
    pub(super) fn reverify(&mut self, cmd: &Command) -> Result<Dispatch> {
        let s = self.load_for_delivery(&cmd.order, &cmd.reference, true, true)?;
        let (approval, b) = self.original(&s)?;
        let now = self.now()?;
        let invocation = cmd
            .previous
            .as_deref()
            .ok_or_else(|| invalid("invalid_input"))?;
        let row=self.tx.query_opt("SELECT issuer,expires_ms FROM clade.post_merge_grants g WHERE workspace=$1 AND invocation=$2 AND approval=$3
            AND issued_ms<=clade.now_ms() AND expires_ms>clade.now_ms()",
            &[&self.workspace.as_str(),&invocation,&approval])?.ok_or_else(||invalid("not_approved"))?;
        require(
            now >= decode(b["expires_at"].clone())?
                && row.get::<_, &str>(0) == s.reg.body.issuer.as_str(),
            "renewal_denied",
        )?;
        let mut r = s.delivery_request(cmd, now, row.get::<_, i64>(1) as u64)?;
        r["intent"] = json!(invocation);
        r["source"] = json!(s.reference);
        r["attempt"] = json!(1);
        r["merge"] = self.result_for(&s.reference, "merge")?;
        r["original"] = json!(approval);
        // A previous successful build is immutable, even after its evidence
        // expires. Independently recheck its exact bytes, never rebuild.
        if let Some(row)=self.tx.query_opt("SELECT res.proof#>'{body,artifact}' FROM clade.shipments i
              JOIN clade.shipment_results res USING(workspace,intent)
              WHERE i.workspace=$1 AND i.reference=$2 AND i.action='build' AND res.state='confirmed'",
              &[&self.workspace.as_str(),&s.reference])?{
            let a: Artifact=decode(row.get(0))?;
            require(a.build==plan::build(&s,&r["merge"])? && a.key==a.build.key().map_err(invalid)?, "wrong_build")?;
            r["existing"] = json!(a);
        }
        self.mark_shipment(cmd, &s, r, &approval, None)
    }
    pub(in crate::project::work) fn renewal_bundle(
        &mut self,
        order: &RunId,
        reference: &str,
        renewal: &Value,
        serial: i64,
        start: u64,
    ) -> Result<Value> {
        let s = self.load_for_delivery(order, reference, true, true)?;
        let (original, mut b) = self.original(&s)?;
        let invocation = text(&renewal["invocation"])?;
        let row=self.tx.query_opt("SELECT r.proof FROM clade.shipments i JOIN clade.shipment_results r USING(workspace,intent)
            WHERE i.workspace=$1 AND i.reference=$2 AND i.approval=$3 AND i.action='post_merge' AND i.intent=$4 AND r.state='confirmed'
            AND NOT EXISTS(SELECT FROM clade.work_orders w WHERE w.workspace=i.workspace AND w.bundle#>>'{post_merge,invocation}'=i.intent AND w.serial<>$5)",
            &[&self.workspace.as_str(),&reference,&original,&invocation,&serial])?.ok_or_else(||invalid("not_ready"))?;
        let proof: Value = row.get(0);
        let until: u64 = decode(
            proof["body"]["verification"]["body"]["evidence"]["body"]["valid_until_ms"].clone(),
        )?;
        require(
            until > start && start >= decode(b["expires_at"].clone())?,
            "approval_expired",
        )?;
        b.as_object_mut()
            .ok_or(Error::CorruptData)?
            .remove("merge_slot");
        b["post_merge"] = json!({"original":original,"invocation":invocation,"proof":fingerprint("reverified",&proof)?,"commit":proof["body"]["main"]});
        b["serial"] = json!(serial);
        b["target_key"] = json!(fingerprint("post_merge", &b["post_merge"])?);
        b["subject_ref"] = b["target_key"].clone();
        b["effects"] = json!([]);
        b["risk"] = json!("仅续签已合并提交的后续交付资格，不能再次合并、开发或恢复设备权限。");
        b["cost"] = json!("沿用原构建和预发布次数，提升或回退须另签。");
        b["not_before"] = json!(start);
        b["expires_at"] = json!(until.min(start + Purpose::Merge.max_ms()));
        Ok(b)
    }
    pub(super) fn plan_renewal(&mut self, cmd: &Command) -> Result<Value> {
        let prior = self.work_card(&cmd.order, Purpose::Merge, None)?;
        let start = self.now()?;
        require(
            prior.bundle["publication"] == cmd.reference
                && start >= decode(prior.bundle["expires_at"].clone())?,
            "renewal_denied",
        )?;
        let serial = prior.serial + 1;
        let b = self.renewal_bundle(
            &cmd.order,
            &cmd.reference,
            &json!({"invocation":cmd.previous}),
            serial,
            start,
        )?;
        self.insert_work(&cmd.order, Purpose::Merge, serial, b)
    }
}
