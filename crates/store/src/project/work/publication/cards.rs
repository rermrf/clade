use super::super::review::Card;
use super::*;

impl Context<'_, '_> {
    pub(in crate::project) fn request_publication(
        &mut self,
        order: &RunId,
        reference: &str,
        action: Purpose,
        previous: u64,
    ) -> Result<Value> {
        require(
            matches!(action, Purpose::SubmitPr | Purpose::Merge),
            "action_not_allowed",
        )?;
        let serial = self.next_serial(order, action, previous)?;
        let start = self.now()?;
        let b = self.publication_bundle(order, reference, action, serial, start)?;
        if action==Purpose::SubmitPr && self.tx.query_opt("SELECT 1 FROM clade.publication_intents WHERE workspace=$1 AND reference=$2 AND action='create_pr'",&[&self.workspace.as_str(),&reference])?.is_some(){return refuse("approval_used");}
        if action == Purpose::Merge {
            return self.apply_merge(order, reference, serial, b);
        }
        self.unused_trial(&b)?;
        self.insert_work(order, action, serial, b)
    }
    pub(in crate::project::work) fn publication_bundle(
        &mut self,
        order: &RunId,
        reference: &str,
        action: Purpose,
        serial: i64,
        start: u64,
    ) -> Result<Value> {
        let s = self.publication_state(order, reference)?;
        let op = if action == Purpose::SubmitPr {
            Op::PublishRef
        } else {
            Op::Authorize
        };
        s.fresh(self.now()?, op)?;
        let h = s.commit()?;
        let review = s.fact(Op::Review)?;
        let checked = s.fact(Op::Verify)?;
        let candidate = json!({"head":h["head"],"tree":h["tree"],"diff":h["diff"],"change":reference,"paths":h["paths"],"review":sum("review",review)?,"checks":sum("publication_receipt",checked)?,"reviewer":review["reviewer"]});
        let mut b = s.dev.clone();
        b.as_object_mut()
            .ok_or(Error::CorruptData)?
            .remove("restricted");
        let mut expires = decode::<u64>(b["expires_at"].clone())?
            .min(start + action.max_ms())
            .min(decode(checked["valid_until_ms"].clone())?);
        let config = s.binding.hosted()?;
        // Pin the decision to the already observed first leg when replacing
        // a card. Never turn an unconfirmed marker into a fresh send.
        let pr_only = if action == Purpose::SubmitPr && serial > 1 {
            self.tx.query_opt("SELECT 1 FROM clade.publication_intents i JOIN clade.work_orders w ON w.workspace=i.workspace AND w.digest=i.approval WHERE i.workspace=$1 AND i.reference=$2 AND i.action='publish_ref' AND w.serial<$3",&[&self.workspace.as_str(),&reference,&serial])?.is_some()
        } else {
            false
        };
        let target = if action == Purpose::SubmitPr {
            b["risk"] = json!("将已核验候选交给登记的隔离托管端，不授权合并。");
            if config.live.is_some() {
                b["risk"] =
                    json!("向登记的真实托管服务披露已列明的文件，创建分支与 PR。合并需另签。");
            }
            b["cost"] = json!("创建专用分支与 PR 各至多一次");
            b["pull_request"] = s.pr_body()?;
            let disclosure = if s.dev["scope"]["mode"] == "local" {
                b["disclosure"] = json!({"binding":s.binding_hash()?,"source":config.source_ref,"head":h["head"],"commit_sha256":hash(text(&h["commit"])?.as_bytes()),"files":s.file_facts()?});
                json!(sum("disclosure", &b["disclosure"])?)
            } else {
                json!(s.binding_hash()?)
            };
            json!({"action":action,"candidate":candidate,"branch":s.branch(),"target":"main","body_digest":sum("pr_body",&s.pr_body()?)?,"disclosure":disclosure})
        } else {
            let parent = self.work_card(order, Purpose::SubmitPr, None)?;
            require(
                parent.accepted()?
                    && parent.bundle["publication"] == reference
                    && parent.bundle["target"]["candidate"] == candidate
                    && parent.consumed.last().is_some_and(|e| e == "create_pr"),
                "not_ready",
            )?;
            let q = s.proposal()?;
            let facts = s.evidence()?;
            expires = expires.min(decode(s.fact(Op::Ci)?["valid_until_ms"].clone())?);
            b["merge_slot"] = self.signed_slot(reference, serial, config.repository_id, q)?;
            b["parent_digest"] = json!(parent.hash);
            b["proposal"] = q.clone();
            b["evidence"] = facts.clone();
            b["risk"] = json!("仅签署确切 PR 的合并许可，本阶段不执行合并。");
            b["cost"] = json!("一次条件合并许可");
            if config.delivery.is_some() {
                b["delivery_binding"] = json!(config.delivery);
                b["risk"] = json!("授权一次条件合并、受信构建和隔离预发布，发布与回退须另签。");
                b["cost"] = json!("一次合并、一次构建、最多三次隔离预发布");
            }
            json!({"action":action,"candidate":candidate,"pr":q["number"],"proposal":sum("proposal",q)?,"ci":sum("pr_evidence",facts)?,"pr_review":sum("pr_review",&facts["review"])?,"protection":config.protection,"preview":config.preview,"build_policy":config.build_policy})
        };
        require(expires > start, "approval_expired")?;
        b["paths"] = h["paths"].clone();
        b["difference"] = h["difference"].clone();
        b["commit"] = h["commit"].clone();
        b["publication"] = json!(reference);
        b["development_digest"] = json!(s.grant);
        b["destination"] = json!({"owner":config.owner,"repo":config.repository,"repository_id":config.repository_id,"installation":config.installation,"binding":s.binding_hash()?});
        b["action"] = json!(action);
        b["class"] = json!(action.class());
        b["serial"] = json!(serial);
        b["effects"] = json!(action.effects());
        if pr_only {
            b["confirmed_ref"] = s.fact(Op::PublishRef)?.clone();
            b["effects"] = json!(["create_pr"]);
            b["cost"] = json!("仅创建 PR，不再创建分支");
        }
        b["target_key"] = json!(sum(
            "publication_key",
            &json!({"action":action,"repo":config.repository_id,"change":reference,"head":h["head"],"target":"main","pr_only":pr_only})
        )?);
        b["subject_ref"] = json!(sum("publication_target", &target)?);
        b["target"] = target;
        b["not_before"] = json!(start);
        b["expires_at"] = json!(expires);
        validate_target(&b, &decode(b["target"].clone())?, None)?;
        Ok(b)
    }
    pub(super) fn approval(&mut self, s: &State, cmd: &Command, op: Op) -> Result<Card> {
        let action = op.purpose().ok_or_else(|| invalid("action_not_allowed"))?;
        let c = self.work_card(&cmd.order, action, None)?;
        require(
            c.approved()?
                && c.bundle.get("post_merge").is_none()
                && c.bundle["publication"] == cmd.reference
                && c.bundle["development_digest"] == s.grant
                && cmd.approval.as_ref() == Some(&c.hash),
            "not_approved",
        )?;
        if op == Op::Authorize {
            let fresh = self.signature_current(&c.hash)?;
            require(fresh, "approval_expired")?;
        }
        Ok(c)
    }
    pub(super) fn consume(&mut self, s: &State, cmd: &Command, op: Op) -> Result<String> {
        let c = self.approval(s, cmd, op)?;
        require(op != Op::Authorize, "action_not_allowed")?;
        let effect = op.name();
        require(
            c.bundle["effects"][c.consumed.len()] == effect,
            "approval_used",
        )?;
        let count=self.tx.execute("INSERT INTO clade.work_grants(workspace,digest,effect,seq,target_key) SELECT workspace,digest,$3,max(seq),$4 FROM clade.work_reviews WHERE workspace=$1 AND digest=$2 GROUP BY workspace,digest ON CONFLICT DO NOTHING",&[&self.workspace.as_str(),&c.hash,&effect,&text(&c.bundle["target_key"]) ?])?;
        require(count == 1, "approval_used")?;
        Ok(c.hash)
    }
}

impl Context<'_, '_> {
    // A narrowly scoped development re-signature is never an activation.
    // It retains the original grant and change, and only unfinished services.
    pub(in crate::project) fn renew_forensics(
        &mut self,
        order: &RunId,
        reference: &str,
        previous: u64,
    ) -> Result<Value> {
        let dev = self.work_card(order, Purpose::Develop, None)?;
        require(
            dev.accepted()? && !dev.approved()? && dev.bundle.get("restricted").is_none(),
            "renewal_denied",
        )?;
        let serial = self.next_serial(order, Purpose::Develop, previous)?;
        let now = self.now()?;
        let mut b = dev.bundle;
        let ttl = decode::<u64>(b["expires_at"].clone())? - decode::<u64>(b["not_before"].clone())?;
        b["not_before"] = json!(now);
        b["expires_at"] = json!(now + ttl);
        b["serial"] = json!(serial);
        let mut pending = vec![];
        let mut remaining = vec![];
        for op in [Op::Materialize, Op::Review, Op::Verify] {
            if self.sent(reference, op)?.is_none() {
                remaining.push(op.name());
            }else if self.tx.query_opt("SELECT 1 FROM clade.publication_intents i LEFT JOIN clade.publication_receipts r USING(workspace,intent) WHERE workspace=$1 AND i.reference=$2 AND i.action=$3 AND r.intent IS NULL",&[&self.workspace.as_str(),&reference,&op.name()])?.is_some(){pending.push(op.name());}
        }
        require(
            !remaining.is_empty() || !pending.is_empty(),
            "nothing_to_renew",
        )?;
        let restriction = json!({"reference":reference,"original":dev.hash,"remaining":remaining,"check_only":pending});
        let b = self.restricted_bundle(b, &restriction)?;
        self.insert_work(order, Purpose::Develop, serial, b)
    }
    pub(in crate::project::work) fn restricted_bundle(
        &mut self,
        mut b: Value,
        restriction: &Value,
    ) -> Result<Value> {
        let ws = self.workspace.as_str();
        let orig = text(&restriction["original"])?;
        let reference = text(&restriction["reference"])?;
        let row=self.tx.query_opt("SELECT w.bundle FROM clade.work_orders w JOIN clade.change_sets s USING(workspace,digest)
            WHERE workspace=$1 AND digest=$2 AND reference=$3 AND NOT EXISTS
            (SELECT 1 FROM clade.work_reviews r JOIN clade.people p USING(workspace,account) WHERE r.workspace=w.workspace AND r.digest=w.digest AND (p.revoked OR p.passkey IS NULL OR p.duty<>r.event->>'role'))",&[&ws,&orig,&reference])?.ok_or_else(||invalid("renewal_denied"))?;
        let original: Value = row.get(0);
        require(
            original["scope_digest"] == b["scope_digest"]
                && original["order"] == b["order"]
                && original["authority_digest"] == b["authority_digest"]
                && original["expires_at"].as_u64() <= b["not_before"].as_u64(),
            "renewal_denied",
        )?;
        b["restricted"] = restriction.clone();
        b["effects"] = json!(["forensics"]);
        Ok(b)
    }
}
