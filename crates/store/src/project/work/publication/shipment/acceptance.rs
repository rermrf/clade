use super::*;
use clade_engine::project::{EvidenceSet, Verification, service::release::Installation};

pub(in crate::project::work::publication) fn merged(r: &Value, body: &Value) -> bool {
    let Some(raw) = body["raw"].as_str() else {
        return false;
    };
    let Ok(m) = decode::<GitOid>(body["commit"].clone()) else {
        return false;
    };
    let header = format!(
        "tree {}\nparent {}\nparent {}\n",
        r["tree"]["value"].as_str().unwrap_or_default(),
        r["base"]["value"].as_str().unwrap_or_default(),
        r["head"]["value"].as_str().unwrap_or_default()
    );
    let Some(rest) = raw.strip_prefix(&header) else {
        return false;
    };
    let Some((author, message)) = rest.split_once("\n\n") else {
        return false;
    };
    let mut lines = author.lines();
    m.valid()
        && m.algorithm.object("commit", raw.as_bytes()) == m
        && lines.next().is_some_and(|l| l.starts_with("author "))
        && lines.next().is_some_and(|l| l.starts_with("committer "))
        && lines.next().is_none()
        && message
            == format!(
                "Merge PR #{}\n\nClade-Intent: {}\n",
                r["proposal"]["number"],
                r["intent"].as_str().unwrap_or_default()
            )
        && body["guard"] == "atomic_base_head"
        && body["closed"] == true
        && body["request"] == r["permit"]
        && body["request_digest"] == sum("publication_request", r).unwrap_or_default()
}
fn evidence(b: &Binding, r: &Value, body: &Value, now: u64) -> Result<bool> {
    let envelope = &body["verification"];
    authenticate(("VERIFY_PROOF", &b.verify_proof), envelope)?;
    let v = &envelope["body"];
    if let Some(live) = &b.live {
        super::super::proof::verify_independent(&live.ci, v, true)?;
    }
    let record: Record<EvidenceSet> = decode(v["evidence"].clone())?;
    let statement = &record.body.statement;
    let reg: Record<Registry> = decode(r["registry"].clone())?;
    let spec: Record<AcceptanceSpec> = decode(r["spec"].clone())?;
    let profile: Record<ProjectProfile> = decode(r["profile"].clone())?;
    let mut materials = vec![
        fingerprint("delivery_request", r)?,
        fingerprint("merge_fact", &r["merge"])?,
    ];
    let renewal = r["action"] == "post_merge";
    let stage: Stage = if renewal {
        Stage::Pr
    } else {
        decode(r["action"].clone())?
    };
    let facts = if renewal {
        require(
            body["main"] == r["merge"]["commit"]
                && body["closed"] == true
                && body["protection"] == r["protection"],
            "base_mismatch",
        )?;
        fingerprint("reverified", &r["merge"])?
    } else if stage == Stage::Build {
        materials.push(text(&body["artifact"]["sha256"])?.into());
        fingerprint("artifact", &body["artifact"])?
    } else {
        materials.push(text(&r["operation"]["artifact"])?.into());
        fingerprint(
            "installation",
            &json!({"operation":r["operation"],"applied_ms":body["applied_ms"],"smoke":body["smoke"],"readback":body["readback"]}),
        )?
    };
    use clade_engine::project::GitMaterial;
    let mut git: Vec<GitMaterial> = decode(r["git"].clone())?;
    git.push(GitMaterial {
        role: "merge".into(),
        object_kind: "commit".into(),
        oid: decode(r["merge"]["commit"].clone())?,
        raw_sha256: hash(text(&r["merge"]["raw"])?.as_bytes()),
    });
    for item in &git {
        materials.push(item.digest().map_err(invalid)?);
    }
    materials.sort();
    let inputs = Inputs {
        subject: decode(r["subject"].clone())?,
        stage,
        change_ref: text(&r["source"])?.into(),
        subject_facts: facts,
        environment: r["operation"]["environment"]
            .as_str()
            .map(|s| s.to_owned().try_into())
            .transpose()
            .map_err(invalid)?,
        invocation_id: decode(r["intent"].clone())?,
        attempt: decode(r["attempt"].clone())?,
        git_materials: Some(git),
        materials,
        previous_evidence: vec![fingerprint("merge_fact", &r["merge"])?],
    };
    let excluded = vec![
        decode(r["author"].clone())?,
        decode(r["device"].clone())?,
        decode(r["reviewer"].clone())?,
    ];
    let started: u64 = decode(r["started_ms"].clone())?;
    let applied: u64 = decode(body["applied_ms"].clone())?;
    require(
        statement.started_ms >= started
            && (stage == Stage::Build || statement.started_ms >= applied)
            && v["attestation"] == r["intent"]
            && statement.finished_ms <= now
            && statement.results.iter().all(|x| x.exit.is_some()),
        "invalid_evidence",
    )?;
    // A missing independent report cannot turn an installation into an
    // accepted one. Only signed, exact results are eligible for the appendix.
    let protected = reg.body.inspection_package.is_some() && stage != Stage::Build;
    let installed = protected && !renewal;
    let inspected = !protected
        || (b.live.is_some()
            && inspection::check(
                &reg,
                r,
                &v["inspection"],
                if renewal { "pr" } else { text(&r["action"])? },
            )
            .is_ok());
    let safe = !installed
        || (body["smoke"] == json!({"exit":0,"log":"ok","sha256":hash(b"ok")})
            && statement.results.iter().all(|x| {
                sha256(x.log_ref.as_str())
                    && matches!(x.actual, clade_engine::project::Observation::Exit(0))
            }));
    // Reconcile a late fact at its signed execution time. New authorisations
    // separately check current authority, validity and the live pointer.
    Verification {
        registry: &reg,
        profile: &profile,
        spec: &spec,
        expected: &inputs,
        excluded_principals: &excluded,
        now_ms: statement.finished_ms,
        deadline_ms: decode(r["expires_ms"].clone())?,
    }
    .inspect(
        &record,
        &proof::Attestation {
            statement: text(&v["statement"])?.into(),
            id: decode(v["attestation"].clone())?,
            logs: &v["logs"],
            processor_log: None,
        },
    )
    .map(|passed| passed && inspected && safe)
    .map_err(invalid)
}
fn verify(b: &Binding, r: &Value, reply: &Value, sent: u64, now: u64) -> Result<bool> {
    let body = &reply["body"];
    require(body["outcome"] == "completed", "incomplete_result")?;
    let applied: u64 = decode(body["applied_ms"].clone())?;
    require(
        body["intent"] == r["intent"]
            && body["request_digest"] == fingerprint("delivery_request", r)?
            && applied >= sent
            && sent >= decode(r["started_ms"].clone())?
            && body["verification"]["body"]["evidence"]["body"]["started_ms"]
                .as_u64()
                .is_some_and(|t| t >= sent)
            && applied < decode(r["expires_ms"].clone())?
            && applied <= now,
        "invalid_receipt",
    )?;
    if r["action"] == "post_merge" {
        let ok = evidence(b, r, body, now)?;
        if r["existing"].is_null() {
            return Ok(ok);
        }
        let old = &r["existing"];
        let rechecked = &body["rechecked"];
        let mut check = r.clone();
        check["action"] = json!("build");
        check["build"] = old["build"].clone();
        check["intent"] = json!(fingerprint("build_recheck", &(&r["intent"], &old["key"]))?);
        require(
            rechecked["outcome"] == "completed"
                && rechecked["artifact"] == *old
                && rechecked["applied_ms"] == applied
                && reply["readback_sha256"] == old["sha256"]
                && rechecked["verification"]["body"]["evidence"]["body"]["started_ms"]
                    .as_u64()
                    .is_some_and(|t| t >= sent)
                && rechecked["request_digest"] == fingerprint("delivery_request", &check)?,
            "artifact_mismatch",
        )?;
        return Ok(evidence(b, &check, rechecked, now)? && ok);
    }
    if r["action"] == "build" {
        let k: Build = decode(r["build"].clone())?;
        let a: Artifact = decode(body["artifact"].clone())?;
        require(
            a.build == k
                && a.key == k.key().map_err(invalid)?
                && sha256(&a.sha256)
                && reply["readback_sha256"] == a.sha256
                && a.evidence == fingerprint("build_proof", &(&r["merge"], &a.key, &k.inputs))?
                && body["main"] == r["merge"]["commit"],
            "artifact_mismatch",
        )?;
    } else {
        let op: Operation = decode(r["operation"].clone())?;
        let receipt: Installation = decode(body["receipt"].clone())?;
        let result = fingerprint("delivery_evidence", &body["verification"])?;
        let issuer = format!("{}-v2", text(&r["action"])?);
        require(
            receipt.schema == "receipt.v2"
                && receipt.operation_ref == op.intent
                && receipt.operation_digest == fingerprint("operation", &op)?
                && receipt.applied_ms == applied
                && receipt.actual_previous == op.previous
                && receipt.installed_sha256 == op.artifact
                && receipt.issuer == issuer
                && receipt.result_evidence_ref == result
                && receipt.attestation_ref
                    == fingerprint("installation_proof", &(&op.intent, &result, &issuer))?
                && body["preview"] == r["preview"]
                && body["changes"] == r["changes"]
                && body["readback"]
                    == json!({"delivery":op.delivery_id,"intent":op.intent,"sha256":op.artifact})
                && body["main"] == *r.get("main").unwrap_or(&r["operation"]["m"])
                && body["smoke"]["exit"].is_i64()
                && hash(text(&body["smoke"]["log"])?.as_bytes()) == body["smoke"]["sha256"],
            "installation_conflict",
        )?;
    }
    let ok = evidence(b, r, body, now)?;
    Ok(ok && (r["action"] == "build" || body["smoke"]["exit"] == 0))
}

impl Context<'_, '_> {
    pub(super) fn settle(&mut self, cmd: &Command, d: &Dispatch, reply: &Value) -> Result<Value> {
        let r = &d.request;
        let b = d.route.hosted()?;
        let body = &reply["body"];
        let id = text(&r["intent"])?;
        let ws = self.workspace.as_str();
        let now = self.now()?;
        if let Some(row) = self.tx.query_opt(
            "SELECT proof,state FROM clade.shipment_results WHERE workspace=$1 AND intent=$2",
            &[&ws, &id],
        )? {
            if row.get::<_, &str>(1) == "conflict" && r["action"] == "merge" && !d.send {
                // A contradictory authenticated terminal effect never restores
                // eligibility. Retain later signed facts for operator review.
                let check = Command {
                    op: Op::Check,
                    order: cmd.order.clone(),
                    reference: cmd.reference.clone(),
                    previous: Some(id.into()),
                    approval: None,
                    #[cfg(feature = "delivery-lab")]
                    lab: None,
                };
                self.record_observation(&check, body, text(&reply["mac"])?, true)?;
                self.tx.execute("INSERT INTO clade.shipment_observations(workspace,intent,digest,proof) VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING",&[&ws,&id,&fingerprint("observation",reply)?,&reply])?;
                return Ok(
                    json!({"intent":id,"state":"conflict","frozen":true,"outbound":false,"matches_request":merged(r,body)}),
                );
            }
            require(row.get::<_, Value>(0) == *reply, "conflict")?;
            return Ok(json!({"intent":id,"state":row.get::<_,&str>(1),"replay":true}));
        }
        let state = if r["action"] == "merge" {
            let check = Command {
                op: Op::Check,
                order: cmd.order.clone(),
                reference: cmd.reference.clone(),
                previous: Some(id.into()),
                approval: None,
                #[cfg(feature = "delivery-lab")]
                lab: None,
            };
            let result = self.record_observation(&check, body, text(&reply["mac"])?, true)?;
            if result["state"] == "not_applied" && result["frozen"] == false {
                "not_applied"
            } else if result["state"] == "confirmed" && result["frozen"] == false && merged(r, body)
            {
                "confirmed"
            } else if result["state"] == "possibly_sent" && result["frozen"] == false {
                return Ok(result);
            } else {
                "conflict"
            }
        } else {
            authenticate(b.services()?.proof(text(&r["action"])?)?, reply)?;
            let sent = self
                .tx
                .query_one(
                    "SELECT sent_ms FROM clade.shipments WHERE workspace=$1 AND intent=$2",
                    &[&ws, &id],
                )?
                .get::<_, i64>(0) as u64;
            if body["outcome"] == "installed" {
                let op: Operation = decode(r["operation"].clone())?;
                require(
                    body["operation"] == r["operation"]
                        && body["intent"] == id
                        && body["request_digest"] == fingerprint("delivery_request", r)?
                        && body["applied_ms"]
                            .as_u64()
                            .is_some_and(|t| sent <= t && t <= now && t < op.expires_ms)
                        && body["readback"]
                            == json!({"intent":id,"delivery":op.delivery_id,"sha256":op.artifact}),
                    "installation_conflict",
                )?;
                self.tx.execute("INSERT INTO clade.shipment_observations(workspace,intent,digest,proof) VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING",
                    &[&ws,&id,&fingerprint("observation",reply)?,&reply])?;
                return Ok(
                    json!({"intent":id,"state":"possibly_sent","installed":body["readback"],"reason":"verification_incomplete"}),
                );
            }
            let installed=self.tx.query_opt("SELECT FROM clade.shipment_observations
                WHERE workspace=$1 AND intent=$2 AND proof#>>'{body,outcome}'='installed'
                AND (proof#>'{body,readback}' IS DISTINCT FROM $3 OR proof#>'{body,applied_ms}' IS DISTINCT FROM $4) LIMIT 1",
                &[&ws,&id,&body["readback"],&body["applied_ms"]])?;
            if installed.is_some() && body["outcome"] == "not_applied" {
                return refuse("installation_conflict");
            }
            if body["outcome"] == "not_applied"
                && body["closed_ms"]
                    .as_u64()
                    .is_some_and(|end| sent <= end && end <= now)
                && body
                    == &json!({"intent":id,"request_digest":fingerprint("delivery_request",r)?,"closed_ms":body["closed_ms"],"outcome":"not_applied","terminal":true,"applied":false,"sealed":true,"in_flight":false,"late_effects_excluded":true})
            {
                "not_applied"
            } else {
                match verify(b, r, reply, sent, now) {
                    Ok(_) if installed.is_some() => "conflict",
                    Ok(true) => "confirmed",
                    Ok(false) => "failed",
                    Err(Error::Refused(_)) => {
                        self.tx.execute("INSERT INTO clade.shipment_observations(workspace,intent,digest,proof) VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING",&[&ws,&id,&fingerprint("observation",reply)?,&reply])?;
                        return Ok(
                            json!({"intent":id,"state":"possibly_sent","reason":"conflicting_proof"}),
                        );
                    }
                    Err(e) => return Err(e),
                }
            }
        };
        let state = if state == "confirmed"
            && r["registry"]["body"].get("inspection_package").is_some()
            && matches!(r["action"].as_str(), Some("stage" | "promote" | "rollback"))
        {
            let inspected = &body["verification"]["body"]["inspection"];
            let reused=self.tx.query_opt("SELECT FROM clade.shipment_results WHERE workspace=$1 AND
                 (proof#>>'{body,verification,body,inspection,observations}'=$2 OR proof#>>'{body,verification,body,inspection,redaction}'=$3) LIMIT 1",
                 &[&ws,&text(&inspected["observations"])?,&text(&inspected["redaction"])?])?.is_some();
            if reused { "failed" } else { state }
        } else {
            state
        };
        self.tx.execute(
            "INSERT INTO clade.shipment_results(workspace,intent,proof,state) VALUES($1,$2,$3,$4)",
            &[&ws, &id, &reply, &state],
        )?;
        let mut summary = json!({"intent":id,"action":r["action"],"state":state,"outbound":d.send});
        if state == "confirmed" && r["action"] == "stage" {
            let row=self.tx.query_one("SELECT w.bundle,w.digest,p.revoked OR p.frozen FROM clade.shipments i JOIN clade.work_orders w ON i.workspace=w.workspace AND i.approval=w.digest JOIN clade.permit_status p ON p.approval=coalesce(w.bundle#>>'{post_merge,original}',i.approval) AND p.workspace=i.workspace WHERE i.workspace=$1 AND i.intent=$2",&[&ws,&id])?;
            let card: Value = row.get(0);
            let approval: &str = row.get(1);
            let mut source = r["provenance"].clone();
            // The source refers to the signed stage evidence, not its own future locator.
            source["appendix"] = json!(fingerprint("stage_fact", reply)?);
            let mut note = json!({"schema":"as_built.v2","reference":r["reference"],"origin":r["origin"],"order":cmd.order,
                "repository":card["repository"],"repo_id":r["repo_id"],"paths":r["paths"],"subject":r["subject"],"authority_rev":card["authority_rev"],
                "binding":r["binding"],"registry":r["subject"]["policy_digest"],"development":card["development_digest"],"submission":card["parent_digest"],
                "merge_approval":card["post_merge"]["original"].as_str().unwrap_or(approval),"qualification":approval,"proposal":card["target"]["proposal"],"pr_evidence":card["target"]["ci"],"review":card["target"]["candidate"]["review"],
                "base":r["base"],"head":r["head"],"tree":r["tree"],"diff":r["diff"],"commit":r["merge"]["commit"],"provenance":source,
                "stage":id,"preview":r["preview"],"operation":r["operation"],"receipt":body["receipt"],"smoke":body["smoke"],
                "results":body["verification"]["body"]["evidence"]["body"]["results"]});
            note["delivery_id"] = r["source"].clone();
            note["change_ref"] = r["reference"].clone();
            note["context_refs"] = json!([r["consumed"]]);
            note["pr"] = card["proposal"]["number"].clone();
            note["merge"] = r["merge"]["commit"].clone();
            note["build"] = r["operation"]["k"].clone();
            note["artifact"] = r["operation"]["artifact"].clone();
            note["approval_refs"] = json!([
                note["development"],
                note["submission"],
                note["merge_approval"],
                approval
            ]);
            note["evidence_refs"] = json!([
                r["verified_build"],
                fingerprint("preview_proof", &r["plan_proof"])?,
                body["receipt"]["result_evidence_ref"]
            ]);
            note["criteria"]=Value::Array(note["results"].as_array().ok_or(Error::CorruptData)?.iter().map(|res|{
                let rule=r["spec"]["body"]["criteria"].as_array().ok_or(Error::CorruptData)?.iter().find(|c|c["id"]==res["criterion_id"]).ok_or(Error::CorruptData)?;
                Ok(json!({"id":rule["id"],"declared_ref":fingerprint("criterion",rule)?,"observed_refs":[res["log_sha256"],fingerprint("observed",res)?],"derived":res["verdict"],"matcher_ref":rule["matcher_ref"]}))
            }).collect::<Result<Vec<_>>>()?);
            if r["registry"]["body"].get("inspection_package").is_some() {
                note["inspection"] = body["verification"]["body"]["inspection"].clone();
            }
            let digest = fingerprint("as_built", &note)?;
            let paths: Vec<String> = decode(r["paths"].clone())?;
            self.tx.execute(
                "INSERT INTO clade.shipment_notes VALUES($1,$2,$3,$4,$5,$6,$7)",
                &[
                    &ws,
                    &cmd.reference,
                    &id,
                    &text(&card["repository"])?,
                    &paths,
                    &digest,
                    &note,
                ],
            )?;
            self.tx.execute("INSERT INTO clade.shipment_events(workspace,reference,seq,reason,actor) VALUES($1,$2,1,'admitted',$3)",&[&ws,&cmd.reference,&approval])?;
            if row.get::<_, bool>(2) {
                self.tx.execute("INSERT INTO clade.shipment_events(workspace,reference,seq,reason,actor) VALUES($1,$2,2,'revoked',$3)",&[&ws,&cmd.reference,&approval])?;
            }
            summary["appendix"] = json!(digest);
        }
        self.note(cmd.op, &cmd.reference, &summary)?;
        Ok(summary)
    }
}
