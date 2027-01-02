use super::*;
use clade_engine::project::service::release::{Eligibility, Reason};

pub(super) fn build(s: &State, merge: &Value) -> Result<Build> {
    let b = s.binding.hosted()?;
    let tool = &s.profile.body.selected.toolchain;
    let target = s
        .profile
        .body
        .selected
        .targets
        .iter()
        .find(|t| t.id == s.spec.body.target_id)
        .ok_or_else(|| invalid("wrong_target"))?;
    Ok(Build {
        merge: decode(merge["commit"].clone())?,
        tree: decode(merge["tree"].clone())?,
        build_policy: b.build_policy.clone(),
        platform: target.platform.as_str().into(),
        toolchain: fingerprint("toolchain", tool)?,
        lock: fingerprint("locks", &tool.lock_inputs)?,
        profile_ref: s.profile.reference().map_err(invalid)?.digest,
        spec_ref: s.spec.reference().map_err(invalid)?.digest,
        inputs: vec![
            s.reference.clone(),
            fingerprint("merge_fact", merge)?,
            sum("proposal", s.proposal()?)?,
        ],
    })
}
// A pair policy signs both exact write sets, in order, before either
// delivery. Preserve each actual path list on its request and appendix.
fn path_policy(r: &Value) -> Result<String> {
    if r["registry"]["body"].get("iterations").is_none() {
        return fingerprint("paths", &r["paths"]);
    }
    let registry: Record<Registry> = decode(r["registry"].clone())?;
    let profile: Record<ProjectProfile> = decode(r["profile"].clone())?;
    registry.validate_profile(&profile.body).map_err(invalid)?;
    let subject: Subject = decode(r["subject"].clone())?;
    let policy = registry.reference().map_err(invalid)?;
    let actual = profile
        .body
        .selected
        .write_rules
        .iter()
        .map(|w| &w.path)
        .collect::<Vec<_>>();
    require(
        subject.profile == profile.reference().map_err(invalid)?
            && subject.policy_digest == policy.digest
            && r["paths"] == json!(actual),
        "path_binding_mismatch",
    )?;
    fingerprint(
        "iteration_paths",
        &(policy, subject.binding.design, subject.binding.generation),
    )
}

fn iteration_pair(
    rules: &[Vec<clade_engine::project::WriteRule>; 2],
    prior: &Value,
    next: &Value,
) -> Result<clade_engine::fixed::Binding> {
    let first: clade_engine::fixed::Binding = decode(prior["subject"]["binding"].clone())?;
    let second: clade_engine::fixed::Binding = decode(next["subject"]["binding"].clone())?;
    require(
        first.design == second.design
            && first.generation == second.generation
            && first.plan.id != second.plan.id
            && prior["artifact"] != next["artifact"]
            && prior["order"] != next["order"]
            && [prior, next].into_iter().zip(rules).all(|(note, set)| {
                note["paths"] == json!(set.iter().map(|w| &w.path).collect::<Vec<_>>())
            }),
        "ineligible_predecessor",
    )?;
    Ok(first)
}

fn install(
    r: &mut Value,
    action: Action,
    a: Artifact,
    previous: &Value,
    source: Option<&str>,
    b: &Binding,
) -> Result<()> {
    let stage = action == Action::Stage;
    let environment = if stage { "preview" } else { "release" };
    let target = if stage {
        &b.preview
    } else {
        &b.services()?.release
    };
    let old = previous["delivery_id"].as_str().unwrap_or("empty");
    let state = fingerprint(
        "installed_state",
        &(
            environment,
            target,
            previous["intent"].as_str().unwrap_or("empty"),
        ),
    )?;
    let preview = Preview {
        state_ref: state,
        artifact: a.clone(),
        environment: environment.into(),
        target_id: target.as_str().into(),
        previous: old.into(),
        resources: vec![target.as_str().into()],
    };
    let changes = BTreeMap::from([(
        target.as_str().to_owned(),
        if old == "empty" {
            "create".to_owned()
        } else {
            "update".to_owned()
        },
    )]);
    let preview_id = preview.inspect(&changes).map_err(invalid)?;
    let operation = Operation {
        schema: "operation.v2".into(),
        workspace: text(&r["workspace"])?.into(),
        repo_id: text(&r["repo_id"])?.into(),
        intent: text(&r["intent"])?.into(),
        action,
        environment: environment.into(),
        target_id: target.as_str().into(),
        previous: old.into(),
        delivery_id: text(&r["source"])?.into(),
        m: a.build.merge.clone(),
        k: a.key.clone(),
        artifact: a.sha256.clone(),
        profile_ref: a.build.profile_ref.clone(),
        spec_ref: a.build.spec_ref.clone(),
        input_evidence_refs: vec![a.evidence.clone(), preview_id],
        source_appendix_ref: source.map(str::to_owned),
        policy_digest: b.protection.clone(),
        expires_ms: decode(r["expires_ms"].clone())?,
    };
    let origin = Source {
        delivery: operation.delivery_id.clone(),
        artifact: a,
        appendix: source.unwrap_or("").into(),
        design: fingerprint("design", &r["subject"]["binding"]["design"])?,
        epoch: decode(r["subject"]["access_epoch"].clone())?,
        policy: b.protection.clone(),
        paths: path_policy(r)?,
    };
    operation
        .authorize_attempt(&preview, &changes, old, &origin, r["retry_of"].as_str())
        .map_err(invalid)?;
    r["operation"] = json!(operation);
    r["preview"] = json!(preview);
    r["changes"] = json!(changes);
    r["provenance"] = json!(origin);
    Ok(())
}
impl Context<'_, '_> {
    pub(super) fn result_for(&mut self, reference: &str, action: &str) -> Result<Value> {
        Ok(self.tx.query_opt("SELECT r.proof->'body' FROM clade.shipments i JOIN clade.shipment_results r USING(workspace,intent)
            WHERE i.workspace=$1 AND i.reference=$2 AND i.action=$3 AND r.state='confirmed'",
            &[&self.workspace.as_str(),&reference,&action])?.ok_or_else(||invalid("not_ready"))?.get(0))
    }
    fn pointer(&mut self, repo: i64, slot: &str) -> Result<Value> {
        let row=self.tx.query_opt("SELECT i.request->'operation',r.state FROM clade.shipments i LEFT JOIN clade.shipment_results r USING(workspace,intent)
            WHERE i.repository_id=$1 AND i.slot=$2 AND r.state IS DISTINCT FROM 'not_applied'
            ORDER BY i.seq DESC LIMIT 1",&[&repo,&slot])?;
        let Some(row) = row else { return Ok(json!({})) };
        let mut v: Value = row.get(0);
        let state = row.get::<_, Option<&str>>(1);
        require(
            matches!(state, Some("confirmed" | "failed")),
            "possibly_sent",
        )?;
        v["accepted"] = json!(state == Some("confirmed"));
        Ok(v)
    }
    fn active_merge(
        &mut self,
        s: &State,
        order: &RunId,
        rollback: bool,
    ) -> Result<super::super::super::review::Card> {
        let c = self.work_card(order, Purpose::Merge, None)?;
        let p = self
            .permit_status(
                &s.reference,
                Some(
                    c.bundle["post_merge"]["original"]
                        .as_str()
                        .unwrap_or(&c.hash),
                ),
            )?
            .ok_or_else(|| invalid("not_approved"))?;
        require(
            (if rollback {
                c.accepted()?
            } else {
                c.approved()?
            }) && c.bundle["delivery_binding"].is_object()
                && c.bundle["publication"] == s.reference
                && p["state"] == "confirmed"
                && p["revoked"] == false
                && p["frozen"] == false,
            "not_approved",
        )?;
        Ok(c)
    }
    pub(super) fn prepare(&mut self, cmd: &Command, preview: Option<&Value>) -> Result<Dispatch> {
        let s = self.load_for_delivery(&cmd.order, &cmd.reference, true, true)?;
        let card = self.active_merge(&s, &cmd.order, false)?;
        let now = self.now()?;
        let end = decode::<u64>(card.bundle["expires_at"].clone())?.min(now + 900000);
        let mut r = s.delivery_request(cmd, now, end)?;
        let merged = self.result_for(&s.reference, "merge")?;
        let k = build(&s, &merged)?;
        r["merge"] = merged;
        r["build"] = json!(k);
        r["source"] = json!(s.reference);
        r["attempt"] = json!(1);
        r["intent"] = json!(fingerprint(
            "shipment",
            &(
                &s.reference,
                &card.hash,
                cmd.op.name(),
                cmd.previous.as_deref().unwrap_or("first"),
                k.key().map_err(invalid)?
            )
        )?);
        if cmd.op == Op::Stage {
            let built = self.result_for(&s.reference, "build")?;
            let mut a: Artifact = decode(built["artifact"].clone())?;
            let mut until: u64 = decode(
                built["verification"]["body"]["evidence"]["body"]["valid_until_ms"].clone(),
            )?;
            let mut verified = fingerprint("verified_build", &(&a, &built["verification"]))?;
            if let Some(id) = card.bundle["post_merge"]["invocation"].as_str()
                && let Some(row)=self.tx.query_opt("SELECT proof#>'{body,rechecked}' FROM clade.shipment_results
                    WHERE workspace=$1 AND intent=$2 AND state='confirmed' AND proof#>'{body,rechecked,artifact}'=$3",
                    &[&self.workspace.as_str(),&id,&built["artifact"]])?
            {
                let renewed:Value=row.get(0);
                until = decode(
                    renewed["verification"]["body"]["evidence"]["body"]["valid_until_ms"].clone(),
                )?;
                verified = fingerprint("build_recheck_proof", &renewed)?;
            }
            require(now < until, "evidence_expired")?;
            r["expires_ms"] = json!(end.min(until));
            a.evidence = verified;
            r["verified_build"] = json!(a.evidence);
            require(a.build == k, "wrong_build")?;
            let attempts=self.tx.query("SELECT i.intent,r.state FROM clade.shipments i LEFT JOIN clade.shipment_results r USING(workspace,intent)
                WHERE i.workspace=$1 AND i.reference=$2 AND i.action='stage' ORDER BY i.seq",
                &[&self.workspace.as_str(),&s.reference])?;
            require(
                attempts.len() < 3.min(usize::from(s.profile.body.selected.budgets.attempts)),
                "attempts_exhausted",
            )?;
            require(
                attempts.last().map(|x| x.get::<_, &str>(0)) == cmd.previous.as_deref()
                    && attempts
                        .iter()
                        .all(|x| x.get::<_, Option<&str>>(1) == Some("failed")),
                "invalid_predecessor",
            )?;
            r["attempt"] = json!(attempts.len() + 1);
            if let Some(prior) = &cmd.previous {
                r["retry_of"] = json!(prior);
            }
            let b = s.binding.hosted()?;
            let pointer = self.pointer(b.repository_id, "preview")?;
            if !attempts.is_empty() {
                require(
                    pointer["intent"] == json!(cmd.previous) && pointer["artifact"] == a.sha256,
                    "deployment_drift",
                )?;
            }
            install(&mut r, Action::Stage, a, &pointer, None, b)?;
            if let Some(proof) = preview {
                verify_preview(b, &r, proof, now)?;
                r["plan_proof"] = proof.clone();
            } else {
                return Ok(Dispatch {
                    route: s.binding,
                    request: r,
                    send: false,
                });
            }
        }
        self.mark_shipment(cmd, &s, r, &card.hash, cmd.previous.as_deref())
    }

    // Replay the three original signed envelopes at their observed time,
    // selecting the exact proposal that was promoted, never the newest one.
    fn predecessor_proofs(&mut self, reference: &str, prior: &Value) -> Result<()> {
        let repo = decode(prior["repo_id"].clone())?;
        let rows = self.tx.query(
            "SELECT i.action,i.request,r.result,r.digest,r.applied_ms
             FROM clade.publication_intents i JOIN clade.publication_receipts r USING(workspace,intent)
             WHERE i.workspace=$1 AND i.reference=$2 AND
               ((i.action IN ('review','verify') AND i.round=0) OR
                (i.action='ci' AND i.round=(SELECT serial FROM clade.proposals
                    WHERE workspace=$1 AND reference=$2 AND digest=$3)))",
            &[&self.workspace.as_str(), &reference, &text(&prior["proposal"])?],
        )?;
        let mut needed = std::collections::BTreeSet::from(["review", "verify", "ci"]);
        for row in rows {
            let action: &str = row.get(0);
            let request: Value = row.get(1);
            let result: Value = row.get(2);
            require(
                needed.remove(action)
                    && request["action"] == action
                    && request["reference"] == reference
                    && request["head"] == prior["head"]
                    && request["tree"] == prior["tree"]
                    && request["diff"] == prior["diff"]
                    && result["historical"] != true
                    && sum("publication_receipt", &result)? == row.get::<_, &str>(3)
                    && (action != "review"
                        || (result["blocking"] == false
                            && prior["review"] == sum("review", &result)?))
                    && (action != "ci"
                        || prior["proposal"] == sum("proposal", &request["proposal"])?),
                "ineligible_predecessor",
            )?;
            self.verify_envelope(&repo, &request, &result, row.get(4))?;
        }
        require(needed.is_empty(), "missing_history")
    }

    fn source_note(&mut self, reference: &str) -> Result<(Value, String, Vec<Eligibility>, u64)> {
        let ws = self.workspace.as_str();
        let row=self.tx.query_opt("SELECT n.appendix,n.digest,m.seq FROM clade.shipment_notes n JOIN clade.shipment_watermarks m USING(workspace,reference)
          JOIN clade.workspaces ws USING(workspace) JOIN clade.permit_status p ON n.workspace=p.workspace AND n.reference=p.reference AND p.approval=n.appendix->>'merge_approval'
          WHERE n.workspace=$1 AND n.reference=$2 AND NOT p.frozen AND p.state='confirmed' AND ws.access_epoch=(n.appendix#>>'{subject,access_epoch}')::bigint
          AND (NOT p.revoked OR (m.seq=2 AND EXISTS(SELECT FROM clade.shipment_events e WHERE e.workspace=n.workspace AND e.reference=n.reference AND seq=2 AND reason='baseline_advanced')))
          AND NOT EXISTS(SELECT FROM clade.work_withdrawals x WHERE x.workspace=n.workspace AND x.digest IN(n.appendix->>'qualification',n.appendix->>'development',n.appendix->>'submission',p.approval) AND reason<>'work_authorities')
          AND NOT EXISTS (SELECT FROM clade.work_reviews r JOIN clade.people a USING(workspace,account)
          WHERE r.workspace=$1 AND r.digest IN (n.appendix->>'development',n.appendix->>'submission',n.appendix->>'qualification',p.approval)
          AND (a.revoked OR a.passkey IS NULL OR a.duty<>r.event->>'role'))",&[&ws,&reference])?.ok_or_else(||invalid("ineligible_predecessor"))?;
        let a: Value = row.get(0);
        let d: String = row.get(1);
        require(fingerprint("as_built", &a)? == d, "invalid_receipt")?;
        let events=self.tx.query("SELECT seq,reason,actor,at_ms FROM clade.shipment_events WHERE workspace=$1 AND reference=$2 ORDER BY seq",&[&ws,&reference])?;
        let watermark = row.get::<_, i64>(2) as u64;
        require(
            watermark >= 1 && events.len() as u64 == watermark,
            "missing_history",
        )?;
        let mut history = Vec::new();
        for (n, e) in events.iter().enumerate() {
            require(
                e.get::<_, i64>(0) == n as i64 + 1
                    && e.get::<_, &str>(1)
                        == if n == 0 {
                            "admitted"
                        } else {
                            "baseline_advanced"
                        },
                "ineligible_predecessor",
            )?;
            if n > 0 {
                history.push(Eligibility {
                    delivery: reference.into(),
                    reason: Reason::BaselineAdvanced,
                    actor: e.get(2),
                    epoch: decode(a["provenance"]["epoch"].clone())?,
                    time: e.get::<_, i64>(3) as u64,
                    seq: n as u64,
                });
            }
        }
        Ok((a, d, history, watermark - 1))
    }
    pub(in crate::project::work) fn iteration_base(&mut self, dev: &Value) -> Result<()> {
        if dev["scope"].get("inspection_package").is_none() {
            return Ok(());
        }
        let reg = self.registry(&decode(dev["repo_id"].clone())?)?;
        let Some(pair) = &reg.body.iterations else {
            return Ok(());
        };
        if dev["scope"]["writes"] != json!(pair[1]) {
            return Ok(());
        }
        let b = self.publication_binding(&reg.repo_id)?;
        let current = self.pointer(b.repository_id, "release")?;
        require(
            current["accepted"] == true
                && current["action"] == "promote"
                && current["previous"] == "empty",
            "ineligible_predecessor",
        )?;
        let (prior, d, _, _) = self.source_note(text(&current["delivery_id"])?)?;
        require(
            prior["commit"] == dev["base"]
                && prior["registry"] == dev["policy_ref"]["digest"]
                && prior["binding"] == sum("publication_binding", &b)?
                && prior["artifact"] == current["artifact"]
                && d == current["source_appendix_ref"]
                && prior["paths"] == json!(pair[0].iter().map(|w| &w.path).collect::<Vec<_>>())
                && prior["subject"]["binding"]["design"] == dev["binding"]["design"]
                && prior["subject"]["binding"]["generation"] == dev["binding"]["generation"]
                && prior["subject"]["binding"]["plan"]["id"] != dev["binding"]["plan"]["id"],
            "ineligible_predecessor",
        )
    }

    pub(in crate::project::work) fn shipment_bundle(
        &mut self,
        order: &RunId,
        reference: &str,
        purpose: Purpose,
        serial: i64,
        start: u64,
    ) -> Result<Value> {
        let s = self.load_for_delivery(order, reference, true, true)?;
        let card = self.active_merge(&s, order, purpose == Purpose::Rollback)?;
        let b = s.binding.hosted()?;
        let current = self.pointer(b.repository_id, "release")?;
        let stage = self.pointer(b.repository_id, "preview")?;
        let (a, appendix, _, _) = self.source_note(reference)?;
        let rollback = purpose == Purpose::Rollback;
        let second = s
            .reg
            .body
            .iterations
            .as_ref()
            .is_some_and(|it| it[1] == s.profile.body.selected.write_rules);
        if s.reg.body.iterations.is_some() && !second {
            require(!rollback && current == json!({}), "ineligible_predecessor")?;
        }
        // Admission, vote and dispatch rebuild this bundle. A cannot be
        // promoted until P is still installed and independently recoverable.
        let predecessor = if rollback || second {
            let p = if rollback {
                require(
                    current["delivery_id"] == reference && current["action"] == "promote",
                    "deployment_drift",
                )?;
                text(&current["previous"])?
            } else {
                require(
                    current["accepted"] == true
                        && current["action"] == "promote"
                        && current["previous"] == "empty",
                    "ineligible_predecessor",
                )?;
                text(&current["delivery_id"])?
            };
            let (prior, d, events, watermark) = self.source_note(p)?;
            let parent: Source = decode(prior["provenance"].clone())?;
            let child: Source = decode(a["provenance"].clone())?;
            require(prior["binding"]==a["binding"]&&prior["authority_rev"].as_u64().and_then(|old|old.checked_add(watermark))==a["authority_rev"].as_u64()&&a["base"]==prior["commit"]&&prior["registry"]==a["registry"]
                && self.tx.query_opt("SELECT FROM clade.shipments i JOIN clade.shipment_results r USING(workspace,intent) WHERE i.workspace=$1 AND i.reference=$2 AND i.action='promote' AND r.state='confirmed' AND i.request#>>'{operation,source_appendix_ref}'=$3",&[&self.workspace.as_str(),&p,&d])?.is_some(),"ineligible_predecessor")?;
            if let Some(pair) = &s.reg.body.iterations {
                let binding = iteration_pair(pair, &prior, &a)?;
                require(
                    rollback
                        || (current["source_appendix_ref"] == d
                            && current["artifact"] == prior["artifact"]),
                    "ineligible_predecessor",
                )?;
                let registry = s.reg.reference().map_err(invalid)?;
                let policy = fingerprint(
                    "iteration_paths",
                    &(&registry, &binding.design, binding.generation),
                )?;
                require(
                    prior["registry"] == registry.digest
                        && parent.paths == policy
                        && child.paths == policy,
                    "ineligible_predecessor",
                )?;
                for w in &s.reg.body.allowed.write_rules {
                    let rules = self.rules(&s.reg.body.allowed.repository, &w.path)?;
                    require(
                        rules.len() == 1
                            && !rules[0].suspended
                            && rules[0].document == binding.design
                            && rules[0].generation == sql_number(binding.generation.get())?,
                        "path_binding_mismatch",
                    )?;
                }
            }
            if b.live.is_some() {
                // A normal baseline advance stops execution of the predecessor.
                // Check its retained authority and facts without reactivating it.
                let material = self.restore_material(p)?;
                let change = &material.record["body"];
                let old: Value = self.tx.query_one(
                    "SELECT bundle FROM clade.work_orders WHERE workspace=$1 AND digest=$2 AND action='develop'",
                    &[&self.workspace.as_str(), &text(&change["development_grant"])?],
                )?.get(0);
                let old_route = self.route(&old, true)?;
                require(
                    old_route.hash()? == prior["binding"]
                        && prior["context_refs"] == json!([change["consumed_context_ref"]])
                        && prior["tree"] == change["candidate_tree"]
                        && prior["diff"] == change["diff_digest"],
                    "ineligible_predecessor",
                )?;
                self.delivery_provenance(&old, change)?;
                self.predecessor_proofs(p, &prior)?;
            }
            parent
                .rollback(&child, p, &events, watermark)
                .map_err(invalid)?;
            Some((prior, d))
        } else {
            None
        };
        let recovery = if second && !rollback {
            let (prior, _) = predecessor.as_ref().ok_or(Error::CorruptData)?;
            require(current["k"] == prior["build"], "ineligible_predecessor")?;
            Some(
                json!({"delivery":current["delivery_id"],"key":current["k"],"sha256":current["artifact"]}),
            )
        } else {
            None
        };
        let (source, note, action) = if rollback {
            let (prior, d) = predecessor.ok_or(Error::CorruptData)?;
            (prior, d, Action::Rollback)
        } else {
            require(
                stage["intent"] == a["stage"]
                    && stage["accepted"] == true
                    && current["accepted"] != false,
                "deployment_drift",
            )?;
            (a, appendix, Action::Promote)
        };
        let end = if rollback {
            start + purpose.max_ms()
        } else {
            let end = (start + purpose.max_ms()).min(decode(card.bundle["expires_at"].clone())?);
            let staged = self.result_for(reference, "stage")?;
            let until: u64 = decode(
                staged["verification"]["body"]["evidence"]["body"]["valid_until_ms"].clone(),
            )?;
            require(until > self.now()?, "evidence_expired")?;
            end.min(until)
        };
        let cmd = Command {
            order: order.clone(),
            reference: reference.into(),
            op: if rollback { Op::Rollback } else { Op::Promote },
            approval: None,
            previous: None,
            #[cfg(feature = "delivery-lab")]
            lab: None,
        };
        let mut r = s.delivery_request(&cmd, start, end)?;
        r["intent"] = json!(fingerprint(
            "release",
            &(
                reference, &card.hash, purpose, serial, start, &current, &note
            )
        )?);
        r["source"] = source["reference"].clone();
        if let Some(proof) = recovery {
            r["recovery_artifact"] = proof;
        }
        r["attempt"] = json!(1);
        r["stage"] = source["stage"].clone();
        r["main"] = self.result_for(reference, "merge")?["commit"].clone();
        let prior = self
            .tx
            .query_one(
                "SELECT request FROM clade.shipments WHERE workspace=$1 AND intent=$2",
                &[&self.workspace.as_str(), &text(&source["stage"])?],
            )?
            .get::<_, Value>(0);
        for field in [
            "profile",
            "spec",
            "subject",
            "device",
            "author",
            "reviewer",
            "registry",
            "paths",
            "build",
            "merge",
            "base",
            "head",
            "tree",
            "diff",
            "verified_build",
            "git",
            "consumed",
        ] {
            r[field] = prior[field].clone();
        }
        let artifact: Artifact = decode(source["provenance"]["artifact"].clone())?;
        install(&mut r, action, artifact, &current, Some(&note), b)?;
        let op = &r["operation"];
        let previous = if current["intent"].is_string() {
            json!({"state":"installed","id":current["delivery_id"],"artifact":current["artifact"]})
        } else {
            json!({"state":"empty"})
        };
        let deployment = json!({"intent":r["intent"],"environment":op["target_id"],"commit":op["m"],"build":op["k"],"artifact":op["artifact"],"appendix":note,
            "acceptance":op["spec_ref"],"merge_signer":card.signer().ok_or(Error::CorruptData)?,"previous":previous});
        let target = if rollback {
            json!({"action":purpose,"deployment":deployment,"predecessor":current["previous"],"current_parent":current["previous"]})
        } else {
            json!({"action":purpose,"deployment":deployment,"stage":source["stage"]})
        };
        let mut bundle = s.dev.clone();
        for (key,value) in json!({"serial":serial,"action":purpose,"class":purpose.class(),"effects":purpose.effects(),
            "risk":if rollback{"切回前驱制品并执行前驱原套件"}else{"隔离发布目标将切换至已验收制品"},"cost":"一次安装和独立验收",
            "parent_digest":card.hash,"target":target,"target_key":fingerprint("release_key",&(b.repository_id,reference,purpose))?,
            "publication":reference,"destination":card.bundle["destination"],"difference":card.bundle["difference"],"subject_ref":fingerprint("deployment",&r)?,"shipment":r,"not_before":start,"expires_at":end}).as_object().unwrap(){
            bundle[key]=value.clone();
        }
        validate_target(&bundle, &decode(target)?, None)?;
        Ok(bundle)
    }
    pub(super) fn proposed_release(
        &mut self,
        cmd: &Command,
    ) -> Result<(State, Purpose, i64, Value)> {
        let action = if cmd.op == Op::PlanPromote {
            Purpose::Promote
        } else {
            Purpose::Rollback
        };
        let last:i64=self.tx.query_one("SELECT coalesce(max(serial),0) FROM clade.work_orders WHERE workspace=$1 AND work_order=$2 AND action=$3",&[&self.workspace.as_str(),&cmd.order.as_str(),&action.name()])?.get(0);
        if last > 0 {
            let prior = self.work_card(&cmd.order, action, None)?;
            require(
                prior.replaceable()?
                    && (prior.consumed.is_empty() || prior.bundle["publication"] != cmd.reference),
                "approval_used",
            )?;
        }
        let now = self.now()?;
        let b = self.shipment_bundle(&cmd.order, &cmd.reference, action, last + 1, now)?;
        let s = self.load_for_delivery(&cmd.order, &cmd.reference, true, true)?;
        Ok((s, action, last + 1, b))
    }
    pub(super) fn plan_release(
        &mut self,
        cmd: &Command,
        action: Purpose,
        serial: i64,
        b: Value,
    ) -> Result<Value> {
        let last:i64=self.tx.query_one("SELECT coalesce(max(serial),0) FROM clade.work_orders WHERE workspace=$1 AND work_order=$2 AND action=$3",&[&self.workspace.as_str(),&cmd.order.as_str(),&action.name()])?.get(0);
        require(
            last + 1 == serial
                && self.now()? < decode(b["expires_at"].clone())?
                && self.shipment_bundle(
                    &cmd.order,
                    &cmd.reference,
                    action,
                    serial,
                    decode(b["not_before"].clone())?,
                )? == b,
            "stale_card",
        )?;
        self.unused_trial(&b)?;
        self.insert_work(&cmd.order, action, serial, b)
    }
    pub(super) fn release(&mut self, cmd: &Command, preview: Option<&Value>) -> Result<Dispatch> {
        let action = if cmd.op == Op::Promote {
            Purpose::Promote
        } else {
            Purpose::Rollback
        };
        let card = self.work_card(&cmd.order, action, None)?;
        require(
            cmd.approval.as_ref() == Some(&card.hash)
                && card.approved()?
                && card.consumed.is_empty()
                && card.bundle["publication"] == cmd.reference
                && card.bundle["shipment"].is_object(),
            "not_approved",
        )?;
        let s = self.load_for_delivery(&cmd.order, &cmd.reference, true, true)?;
        inspection::display(&card)?;
        let mut request = card.bundle["shipment"].clone();
        if let Some(proof) = preview {
            verify_preview(s.binding.hosted()?, &request, proof, self.now()?)?;
            request["plan_proof"] = proof.clone();
        } else {
            return Ok(Dispatch {
                route: s.binding,
                request,
                send: false,
            });
        }
        let seq: i32 = self
            .tx
            .query_one(
                "SELECT max(seq) FROM clade.work_reviews WHERE workspace=$1 AND digest=$2",
                &[&self.workspace.as_str(), &card.hash],
            )?
            .get(0);
        let key = text(&card.bundle["target_key"])?;
        require(self.tx.execute("INSERT INTO clade.work_grants(workspace,digest,effect,seq,target_key) VALUES($1,$2,$3,$4,$5) ON CONFLICT DO NOTHING",
            &[&self.workspace.as_str(),&card.hash,&action.name(),&seq,&key])?==1,"approval_used")?;
        self.mark_shipment(cmd, &s, request, &card.hash, None)
    }
}

#[cfg(test)]
mod iteration_tests {
    use super::*;
    #[test]
    fn predecessor_requires_exact_ordered_pair_and_same_design() {
        let pair = decode(
            json!([[{"path":"a","ops":["add"]},{"path":"b","ops":["modify"]}],
            [{"path":"a","ops":["modify"]},{"path":"c","ops":["add"]}]]),
        )
        .unwrap();
        let note = |n: &str, paths: Value| json!({"subject":{"binding":{"design":{"id":"design","revision":1},"generation":1,"plan":{"id":n,"revision":1}}},"artifact":n,"order":n,"paths":paths});
        let first = note("first", json!(["a", "b"]));
        let second = note("second", json!(["a", "c"]));
        iteration_pair(&pair, &first, &second).unwrap();
        assert!(iteration_pair(&pair, &second, &first).is_err());
        for (path, v) in [
            ("/subject/binding/generation", json!(2)),
            ("/subject/binding/plan/id", json!("first")),
            ("/subject/binding/design/revision", json!(2)),
            ("/paths", json!(["a"])),
            ("/paths", json!(["a", "c", "d"])),
            ("/order", json!("first")),
            ("/artifact", json!("first")),
        ] {
            let mut wrong = second.clone();
            *wrong.pointer_mut(path).unwrap() = v;
            assert!(iteration_pair(&pair, &first, &wrong).is_err(), "{path}");
        }
    }
}
