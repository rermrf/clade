//! One durable dispatch per authorised effect. No transaction spans an RPC.
//! Reconciliation only needs the read credential and the matching proof keys.
mod acceptance;
pub(super) use acceptance::merged;
mod plan;
mod renewal;
use super::*;
use clade_engine::project::{
    canonical,
    service::{
        digest as v2,
        release::{Action, Artifact, Build, Operation, Preview, Source},
    },
};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use std::collections::BTreeMap;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Services {
    version: u8,
    merge_key: String,
    post_merge_key: String,
    hook: String,
    build_key: String,
    build_proof: String,
    stage_key: String,
    stage_proof: String,
    promote_key: String,
    promote_proof: String,
    rollback_key: String,
    rollback_proof: String,
    release: EventId,
}
impl Services {
    pub(super) fn valid(&self, b: &Binding, used: &[&String]) -> bool {
        let all = [
            &self.merge_key,
            &self.post_merge_key,
            &self.hook,
            &self.build_key,
            &self.build_proof,
            &self.stage_key,
            &self.stage_proof,
            &self.promote_key,
            &self.promote_proof,
            &self.rollback_key,
            &self.rollback_proof,
        ];
        self.version == 2
            && self.release.as_str() == "isolated-release"
            && b.merge_proof.is_some()
            && all.iter().enumerate().all(|(i, k)| {
                sha256(k)
                    && !used.contains(k)
                    && !all[..i].contains(k)
                    && b.merge_proof.as_ref() != Some(k)
            })
    }
    fn writer(&self, op: &str) -> Result<(&'static str, &str)> {
        Ok(match op {
            "post_merge" => ("POST_MERGE", &self.post_merge_key),
            "merge" => ("MERGE", &self.merge_key),
            "build" => ("BUILD", &self.build_key),
            "stage" => ("STAGE", &self.stage_key),
            "promote" => ("PROMOTE", &self.promote_key),
            "rollback" => ("ROLLBACK", &self.rollback_key),
            _ => return refuse("invalid_operation"),
        })
    }
    fn proof(&self, op: &str) -> Result<(&'static str, &str)> {
        Ok(match op {
            "post_merge" | "build" => ("BUILD_PROOF", &self.build_proof),
            "stage" => ("STAGE_PROOF", &self.stage_proof),
            "promote" => ("PROMOTE_PROOF", &self.promote_proof),
            "rollback" => ("ROLLBACK_PROOF", &self.rollback_proof),
            _ => return refuse("invalid_operation"),
        })
    }
}
impl Binding {
    fn services(&self) -> Result<&Services> {
        self.delivery
            .as_ref()
            .ok_or_else(|| invalid("publication_disabled"))
    }
}
fn authenticate(key: (&str, &str), envelope: &Value) -> Result<()> {
    let secret = provider::credential(key.0, key.1)?;
    let mut verifier =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).map_err(|_| Error::Configuration)?;
    verifier.update(&canonical("delivery_result", &envelope["body"]).map_err(invalid)?);
    let tag = text(&envelope["mac"])?;
    require(sha256(tag), "invalid_attestation")?;
    let raw = (0..64)
        .step_by(2)
        .map(|i| u8::from_str_radix(&tag[i..i + 2], 16).map_err(|_| invalid("invalid_attestation")))
        .collect::<Result<Vec<_>>>()?;
    verifier
        .verify_slice(&raw)
        .map_err(|_| invalid("invalid_attestation"))
}
fn verify_preview(b: &Binding, r: &Value, proof: &Value, now: u64) -> Result<()> {
    let action = text(&r["action"])?;
    authenticate(b.services()?.proof(action)?, proof)?;
    let plan = &proof["body"];
    let preview: Preview = decode(plan["preview"].clone())?;
    let changes = decode(plan["changes"].clone())?;
    let until: u64 = decode(plan["until"].clone())?;
    require(
        plan["action"] == action
            && (action != "promote"
                || plan["staged"]
                    == json!({"intent":r["stage"],"sha256":r["operation"]["artifact"],"target":b.preview}))
            && plan["repository_id"] == b.repository_id
            && plan["installation"] == b.installation
            && plan["preview"] == r["preview"]
            && plan["changes"] == r["changes"]
            && preview.inspect(&changes).map_err(invalid)?
                == r["operation"]["input_evidence_refs"][1]
            && until >= decode(r["expires_ms"].clone())?
            && until <= now + 900000
            && now < until,
        "unsafe_preview",
    )
}
fn fingerprint(domain: &str, value: &impl Serialize) -> Result<String> {
    v2(domain, value).map_err(invalid)
}

struct Dispatch {
    route: Route,
    request: Value,
    // Only the initial caller owns the send capability.
    send: bool,
}
impl Dispatch {
    fn exchange(&self) -> Result<Value> {
        let r = &self.request;
        let path = format!("/delivery/{}", text(&r["intent"])?);
        let endpoint = Endpoint::connect(&self.route, &r["origin"])?;
        let write = if self.send {
            let (role, key) = self
                .route
                .hosted()?
                .services()?
                .writer(text(&r["action"])?)?;
            Some((role, key, r.clone()))
        } else {
            None
        };
        let reply = endpoint
            .call(Op::Check, &path, write)
            .map_err(|_| invalid("outcome_unknown"))?;
        let mut result = reply["result"].clone();
        if r["action"] == "post_merge"
            && r["existing"].is_object()
            && result["body"]["outcome"] != "not_applied"
        {
            result["readback_sha256"] =
                json!(endpoint.artifact_hash(text(&r["existing"]["key"])?)?);
        }
        if r["action"] == "build" && result["body"]["outcome"] != "not_applied" {
            let build: Build = decode(r["build"].clone())?;
            let key = build.key().map_err(invalid)?;
            require(result["body"]["artifact"]["key"] == key, "wrong_build")?;
            result["readback_sha256"] = json!(endpoint.artifact_hash(&key)?);
        }
        Ok(result)
    }
}
fn preview_path(r: &Value) -> Result<String> {
    let key = text(&r["operation"]["k"])?;
    let proof = text(&r["operation"]["input_evidence_refs"][0])?;
    require(sha256(key) && sha256(proof), "invalid_provenance")?;
    Ok(format!("/preview/{}/{key}/{proof}", text(&r["action"])?))
}
fn check_artifacts(r: &Value, mut read: impl FnMut(&str) -> Result<String>) -> Result<()> {
    let op = &r["operation"];
    require(
        read(text(&op["k"])?)? == op["artifact"],
        "artifact_mismatch",
    )?;
    if r["registry"]["body"].get("inspection_package").is_some()
        && op["action"] == "promote"
        && op["previous"] != "empty"
    {
        let p = &r["recovery_artifact"];
        require(
            p["delivery"] == op["previous"]
                && p["key"] != op["k"]
                && p["sha256"] != op["artifact"]
                && read(text(&p["key"])?)? == p["sha256"],
            "ineligible_predecessor",
        )?;
    }
    Ok(())
}
impl Store {
    // A signed plan cannot stand in for a fresh read of the target or P.
    pub(super) fn check_release(&mut self, s: &State, r: &Value) -> Result<()> {
        self.check_closed(s)?;
        let endpoint = Endpoint::new(s)?;
        let proof = endpoint.call(Op::Check, &preview_path(r)?, None)?;
        check_artifacts(r, |key| endpoint.artifact_hash(key))?;
        let now = self.publication_lock(|c| c.now())?;
        verify_preview(s.binding.hosted()?, r, &proof["result"], now)
    }
    /// Route on immutable physical identity before loading legacy credentials.
    /// An authenticated delivery is an observation only, never a vote.
    pub(crate) fn publication_hook(
        &mut self,
        id: &str,
        signature: &str,
        bytes: &[u8],
    ) -> Result<Option<Value>> {
        let payload: Value = serde_json::from_slice(bytes).map_err(|_| Error::Unauthorized)?;
        let Some(repository) = payload["repository"]["id"].as_i64() else {
            return Ok(None);
        };
        let Some(row)=self.client.query_opt("SELECT repo_id FROM clade.publication_bindings WHERE workspace=$1 AND repository_id=$2",
             &[&self.workspace.as_str(),&repository])? else{return Ok(None)};
        let repo: RepositoryId = decode(json!(row.get::<_, &str>(0)))?;
        self.publication_tx(true,|c|{
            let b=c.publication_binding(&repo)?;
            let secret=provider::credential("HOOK",&b.services()?.hook)?;
            let tag=signature.strip_prefix("sha256=").filter(|s|sha256(s)).ok_or(Error::Unauthorized)?;
            let raw=(0..64).step_by(2).map(|i|u8::from_str_radix(&tag[i..i+2],16).map_err(|_|Error::Unauthorized)).collect::<Result<Vec<_>>>()?;
            let mut mac=Hmac::<Sha256>::new_from_slice(secret.as_bytes()).map_err(|_|Error::Configuration)?;
            mac.update(bytes);
            mac.verify_slice(&raw).map_err(|_|Error::Unauthorized)?;
            let pr=&payload["pull_request"];
            let number=payload["number"].as_i64().filter(|n|*n>0).ok_or_else(||invalid("invalid_input"))?;
            require(payload["installation"]["id"]==b.installation&&payload["repository"]["full_name"]==format!("{}/{}",b.owner.as_str(),b.repository.as_str())
                &&pr["number"]==number&&pr["base"]["ref"]=="main"&&pr["base"]["repo"]["id"]==repository&&pr["head"]["repo"]["id"]==repository,"target_mismatch")?;
            let ws=c.workspace.as_str();
            let h:Value=c.tx.query_opt("SELECT r.result->'head' FROM clade.publication_receipts r JOIN clade.publication_intents i USING(workspace,intent)
                WHERE i.workspace=$1 AND i.action='create_pr' AND i.request->>'binding'=$2 AND r.result->>'number'=$3 AND r.result#>>'{head,value}'=$4 AND r.result->>'branch'=$5",
                &[&ws,&sum("publication_binding",&b)?,&number.to_string(),&pr["head"]["sha"].as_str(),&pr["head"]["ref"].as_str()])?.ok_or_else(||invalid("target_mismatch"))?.get(0);
            let digest=hash(bytes);
            let n=c.tx.execute("INSERT INTO clade.shipment_hooks VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT DO NOTHING",&[&ws,&id,&repository,&number,&h,&digest])?;
            if n==0{require(c.tx.query_one("SELECT payload_sha256=$3 FROM clade.shipment_hooks WHERE workspace=$1 AND delivery=$2",&[&ws,&id,&digest])?.get(0),"delivery_conflict")?;}
            let fact=json!({"delivery":id,"head":h,"pr":number,"protocol":"v2","outbound":false});
            if n==1{audit(c.tx,ws,c.request,&json!({"github":id,"sha256":digest}),&fact)?;}
            Ok(Some(fact))
        })
    }
    pub(super) fn ship(&mut self, cmd: &Command) -> Result<Value> {
        #[cfg(feature = "delivery-lab")]
        require(cmd.lab.is_none(), "invalid_input")?;
        require(
            sha256(&cmd.reference)
                && cmd.previous.as_deref().is_none_or(sha256)
                && cmd.approval.as_deref().is_none_or(sha256)
                && cmd.approval.is_some()
                    == matches!(cmd.op, Op::Merge | Op::Promote | Op::Rollback)
                && (cmd.previous.is_none()
                    || matches!(
                        cmd.op,
                        Op::Stage | Op::Reconcile | Op::Merge | Op::PostMerge | Op::PlanPostMerge
                    )),
            "invalid_input",
        )?;
        let d = match cmd.op {
            Op::PostMerge => {
                let s = self.publication_lock(|c| {
                    c.load_for_delivery(&cmd.order, &cmd.reference, true, true)
                })?;
                self.check_closed(&s)?;
                self.publication_lock(|c| c.reverify(cmd))?
            }
            Op::PlanPostMerge => return self.publication_lock(|c| c.plan_renewal(cmd)),
            Op::History => return self.publication_tx(true, |c| c.shipment_history(cmd)),
            Op::Reconcile => self.publication_tx(true, |c| c.lookup_dispatch(cmd))?,
            Op::Merge => {
                let permit = cmd
                    .previous
                    .as_deref()
                    .ok_or_else(|| invalid("invalid_input"))?;
                let (s, version) = self.publication_lock(|c| {
                    let s = c.publication_state(&cmd.order, &cmd.reference)?;
                    let v = c.permit_version(&cmd.reference)?;
                    c.submitted(&s)?;
                    c.dispatchable(&s, cmd, permit, v)?;
                    s.delivery_ready()?;
                    Ok((s, v))
                })?;
                let facts = self.observe(&s, Op::Authorize)?;
                self.publication_lock(|c| {
                    let s = c.same_state(cmd, &s, Op::Authorize)?;
                    require(s.evidence()? == &facts, "stale_evidence")?;
                    let p = c.dispatchable(&s, cmd, permit, version)?;
                    let mut r =
                        s.delivery_request(cmd, c.now()?, decode(p["expires_ms"].clone())?)?;
                    r["permit"] = p["request"].clone();
                    r["intent"] = p["request"]["intent"].clone();
                    r["evidence"] = facts;
                    r["proposal"] = s.proposal()?.clone();
                    c.mark_permit(&s, cmd, &p, permit, version)?;
                    c.mark_shipment(cmd, &s, r, text(&p["approval"])?, None)
                })?
            }
            Op::PlanPromote | Op::PlanRollback => {
                let (s, action, serial, bundle) =
                    self.publication_lock(|c| c.proposed_release(cmd))?;
                self.check_release(&s, &bundle["shipment"])?;
                return self.publication_lock(|c| c.plan_release(cmd, action, serial, bundle));
            }
            Op::Build => self.publication_lock(|c| c.prepare(cmd, None))?,
            Op::Stage | Op::Promote | Op::Rollback => {
                let prepare = |c: &mut Context<'_, '_>, preview: Option<&Value>| {
                    if cmd.op == Op::Stage {
                        c.prepare(cmd, preview)
                    } else {
                        c.release(cmd, preview)
                    }
                };
                let proposed = self.publication_lock(|c| prepare(c, None))?;
                let r = &proposed.request;
                let endpoint = Endpoint::connect(&proposed.route, &r["origin"])?;
                let path = preview_path(r)?;
                if r["registry"]["body"].get("inspection_package").is_some() {
                    check_artifacts(r, |key| endpoint.artifact_hash(key))?;
                }
                let response = endpoint.call(Op::Check, &path, None)?;
                self.publication_lock(|c| prepare(c, Some(&response["result"])))?
            }
            _ => return refuse("invalid_operation"),
        };
        let result = d.exchange()?;
        self.publication_tx(true, |c| c.settle(cmd, &d, &result))
    }
}

impl State {
    pub(super) fn delivery_ready(&self) -> Result<()> {
        let b = self.binding.hosted()?;
        let d = b.services()?;
        require(
            self.dev["scope"]["model_permit"]["experiment"].is_null()
                && b.same_domain(&self.dev["origin"])
                && (b.live.is_none()
                    || self.dev["scope"]["model_permit"]["delivery"]["purpose"] == "delivery"),
            "ineligible",
        )?;
        let cap = &self.profile.body.selected;
        for (stage, name, target) in [
            (Stage::Staging, "preview", &b.preview),
            (Stage::Promote, "release", &d.release),
            (Stage::Rollback, "release", &d.release),
        ] {
            require(
                cap.handlers.iter().any(|h| {
                    h.stage == stage
                        && cap.environments.iter().any(|e| {
                            e.logical.as_str() == name
                                && &e.controlled_target == target
                                && e.handler_ref == h.component
                        })
                }),
                "environment_mismatch",
            )?;
        }
        require(
            cap.handlers.iter().any(|h| h.stage == Stage::Build),
            "missing_check",
        )
    }
    fn delivery_request(&self, cmd: &Command, start: u64, end: u64) -> Result<Value> {
        self.delivery_ready()?;
        require(end > start, "approval_expired")?;
        let b = self.binding.hosted()?;
        let h = self.commit()?;
        Ok(
            json!({"schema":"clade.delivery.v2","workspace":self.dev["workspace"],"repo_id":self.dev["repo_id"],
        "order":cmd.order,"reference":cmd.reference,"origin":self.dev["origin"],"action":cmd.op.name(),
        "installation":b.installation,"repository_id":b.repository_id,"binding":self.binding_hash()?,
        "head":h["head"],"tree":h["tree"],"base":self.dev["base"],"diff":h["diff"],"git":self.material.git_materials(h)?,
        "protection":b.protection,"started_ms":start,"expires_ms":end,"subject":self.subject()?,
        "paths":h["paths"],"consumed":self.change["body"]["consumed_context_ref"],"device":self.change["body"]["device"],"author":self.dev["author"],
        "reviewer":self.fact(Op::Review)?["reviewer"],"profile":self.profile,"spec":self.spec,"registry":self.reg}),
        )
    }
}
impl Context<'_, '_> {
    fn shipment_history(&mut self, cmd: &Command) -> Result<Value> {
        let rows=self.tx.query("SELECT i.intent,i.action,i.prior,r.state,i.request->'operation',i.sent_ms,r.recorded_ms,n.digest
            FROM clade.shipments i LEFT JOIN clade.shipment_results r USING(workspace,intent)
            LEFT JOIN clade.shipment_notes n USING(workspace,intent) WHERE i.workspace=$1 AND i.reference=$2 AND i.work_order=$3
            ORDER BY i.seq",&[&self.workspace.as_str(),&cmd.reference,&cmd.order.as_str()])?;
        let items=rows.iter().map(|r|json!({"intent":r.get::<_,&str>(0),"action":r.get::<_,&str>(1),"prior":r.get::<_,Option<&str>>(2),
            "state":r.get::<_,Option<&str>>(3).unwrap_or("possibly_sent"),"operation":r.get::<_,Option<Value>>(4),"sent_ms":r.get::<_,i64>(5),
            "recorded_ms":r.get::<_,Option<i64>>(6),"appendix":r.get::<_,Option<&str>>(7)})).collect::<Vec<_>>();
        Ok(json!({"items":items,"outbound":false}))
    }
    fn lookup_dispatch(&mut self, cmd: &Command) -> Result<Dispatch> {
        let r:Value=self.tx.query_opt("SELECT request FROM clade.open_shipments WHERE workspace=$1 AND reference=$2 AND work_order=$3 AND intent=$4",
            &[&self.workspace.as_str(),&cmd.reference,&cmd.order.as_str(),&cmd.previous])?.ok_or_else(||invalid("not_pending"))?.get(0);
        let b = self.publication_binding(&decode(r["repo_id"].clone())?)?;
        require(
            sum("publication_binding", &b)? == r["binding"],
            "target_mismatch",
        )?;
        Ok(Dispatch {
            route: Route::Hosted(Box::new(b)),
            request: r,
            send: false,
        })
    }
    fn mark_shipment(
        &mut self,
        cmd: &Command,
        s: &State,
        r: Value,
        approval: &str,
        prior: Option<&str>,
    ) -> Result<Dispatch> {
        let b = s.binding.hosted()?;
        let svc = b.services()?;
        if b.live.is_some() {
            Endpoint::new(s)?.enable_write()?;
        }
        let action = text(&r["action"])?;
        let (role, key) = svc.writer(action)?;
        provider::credential(role, key)?;
        let (role, key) = if action == "merge" {
            (
                "MERGE_PROOF",
                b.merge_proof.as_deref().ok_or(Error::Configuration)?,
            )
        } else {
            svc.proof(action)?
        };
        provider::credential(role, key)?;
        if action != "merge" {
            provider::credential("VERIFY_PROOF", &b.verify_proof)?;
        }
        let slot = match action {
            "promote" | "rollback" => "release",
            "stage" => "preview",
            _ => action,
        };
        let id = text(&r["intent"])?;
        let ws = self.workspace.as_str();
        require(
            sha256(id) && r.to_string().len() <= 1048576,
            "invalid_input",
        )?;
        require(
            self.tx
                .query_opt(
                    "SELECT FROM clade.open_shipments WHERE repository_id=$1 LIMIT 1",
                    &[&b.repository_id],
                )?
                .is_none(),
            "possibly_sent",
        )?;
        let expires = sql_number(decode(r["expires_ms"].clone())?)?;
        let n=self.tx.execute("INSERT INTO clade.shipments(workspace,reference,work_order,repository_id,intent,action,slot,prior,approval,request)
            SELECT $1,$2,$3,$4,$5,$6,$7,$8,$9,$10 WHERE clade.now_ms()<$11 ON CONFLICT DO NOTHING",
            &[&ws,&cmd.reference,&cmd.order.as_str(),&b.repository_id,&id,&action,&slot,&prior,&approval,&r,&expires])?;
        require(n == 1, "approval_used")?;
        let result = json!({"state":"possibly_sent","intent":id});
        self.note(cmd.op, &s.reference, &result)?;
        Ok(Dispatch {
            route: Route::Hosted(Box::new(b.clone())),
            request: r,
            send: true,
        })
    }
}

#[cfg(test)]
mod tests_artifacts {
    use super::*;
    #[test]
    fn promote_requires_an_independently_readable_predecessor() {
        let mut request = json!({"registry":{"body":{"inspection_package":"p"}},
            "operation":{"action":"promote","previous":"first","k":"b","artifact":"B"},
            "recovery_artifact":{"delivery":"first","key":"a","sha256":"A"}});
        let mut reads = Vec::new();
        check_artifacts(&request, |k| {
            reads.push(k.to_owned());
            Ok(k.to_uppercase())
        })
        .unwrap();
        assert_eq!(reads, ["b", "a"]);
        assert!(check_artifacts(&request, |_| Ok("B".into())).is_err());
        assert!(
            check_artifacts(&request, |k| match k {
                "b" => Ok("B".into()),
                _ => refuse("artifact_unavailable"),
            })
            .is_err()
        );
        request.as_object_mut().unwrap().remove("recovery_artifact");
        assert!(check_artifacts(&request, |k| Ok(k.to_uppercase())).is_err());
        request["operation"]["previous"] = json!("empty");
        check_artifacts(&request, |k| Ok(k.to_uppercase())).unwrap();
    }
}
