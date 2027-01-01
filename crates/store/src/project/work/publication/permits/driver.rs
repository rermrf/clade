//! Isolated transition driver. No merge transport and no capability to
//! reconstruct a winning dispatch after commit. Omitted from normal builds.
use super::*;
use clade_engine::project::canonical;
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

#[derive(Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case", deny_unknown_fields)]
pub(in crate::project::work::publication) enum Injection {
    Mark { permit: String, version: i64 },
    Observe { body: Value, mac: String },
}

impl Store {
    pub(in crate::project::work::publication) fn exercise(
        &mut self,
        cmd: &Command,
        input: &Injection,
    ) -> Result<Value> {
        let isolated:bool=self.client.query_one("SELECT current_setting('data_directory') LIKE '/var/lib/postgresql/data/clade-pg-%' AND (current_database()='work_permits' OR
            ($1 AND current_database()='work_restored' AND EXISTS (SELECT FROM clade.snapshot_gate WHERE workspace=$2 AND frozen)))",
            &[&matches!(input,Injection::Observe{..}),&self.workspace.as_str()])?.get(0);
        require(isolated, "publication_disabled")?;
        match input {
            Injection::Mark { permit, version } => {
                require(
                    cmd.op == Op::Authorize && cmd.previous.is_none(),
                    "invalid_input",
                )?;
                let state = self.publication_lock(|c| {
                    let s = c.publication_state(&cmd.order, &cmd.reference)?;
                    require(
                        s.dev["origin"] == "fixture"
                            && s.binding.hosted()?.gateway == "loopback"
                            && s.binding.hosted()?.merge_proof.is_some(),
                        "publication_disabled",
                    )?;
                    c.submitted(&s)?;
                    c.dispatchable(&s, cmd, permit, *version)?;
                    Ok(s)
                })?;
                let evidence = self.observe(&state, Op::Authorize)?;
                self.publication_lock(|c| {
                    let s = c.same_state(cmd, &state, Op::Authorize)?;
                    require(s.evidence()? == &evidence, "stale_evidence")?;
                    let p = c.dispatchable(&s, cmd, permit, *version)?;
                    let proof = &p["request"];
                    let intent = text(&proof["intent"])?;
                    let expires: i64 = decode(p["expires_ms"].clone())?;
                    let row = c.tx.query_opt(
                        "WITH stamp AS MATERIALIZED (SELECT clade.now_ms() AS ms)
                         INSERT INTO clade.permit_events(workspace,reference,version,approval,kind,permit,intent,at_ms,detail)
                         SELECT $1,$2,$3,$4,'marked',$5,$6,ms,$7 FROM stamp WHERE ms<$8 RETURNING at_ms",
                        &[&c.workspace.as_str(), &s.reference, &(version+1), &cmd.approval,
                          &permit, &intent, proof, &expires],
                    )?.ok_or_else(|| invalid("approval_expired"))?;
                    let result = json!({"state":"possibly_sent","intent":intent,"request":proof,
                        "sent_ms":row.get::<_,i64>(0),"outbound":false});
                    c.note(Op::Authorize, &s.reference, &result)?;
                    Ok(result)
                })
            }
            Injection::Observe { body, mac } => {
                require(
                    cmd.op == Op::Check && cmd.previous.is_some(),
                    "invalid_input",
                )?;
                self.publication_tx(true, |c| c.record_observation(cmd, body, mac))
            }
        }
    }
}

impl Context<'_, '_> {
    fn dispatchable(
        &mut self,
        s: &State,
        cmd: &Command,
        permit: &str,
        version: i64,
    ) -> Result<Value> {
        self.lock_series(&s.reference)?;
        let p = self
            .permit_status(&s.reference, None)?
            .ok_or_else(|| invalid("not_approved"))?;
        require(
            p["digest"] == permit && p["state"] == "unsent" && p["version"] == version,
            "approval_used",
        )?;
        let card = self.approval(s, cmd, Op::Authorize)?;
        require(
            p["available"] == true
                && p["approval"] == card.hash
                && p["legacy"] == false
                && card.consumed == ["merge"]
                && p["q"] == sum("proposal", s.proposal()?)?,
            "not_approved",
        )?;
        self.check_key(&s.reference, &card.bundle["merge_slot"])?;
        let mut result = p;
        result["request"] = request_for(&card.bundle, permit)?;
        Ok(result)
    }
    fn record_observation(&mut self, cmd: &Command, body: &Value, tag: &str) -> Result<Value> {
        let r = &cmd.reference;
        self.lock_series(r)?;
        let row=self.tx.query_opt("SELECT to_jsonb(i),e.detail,w.repo_id,w.bundle FROM clade.permit_status i
            JOIN clade.permit_events e ON i.intent=e.intent JOIN clade.work_orders w ON (w.workspace,w.digest)=(i.workspace,i.approval)
            WHERE i.workspace=$1 AND i.reference=$2 AND i.intent=$3 AND w.work_order=$4 AND NOT i.legacy",
            &[&self.workspace.as_str(),r,&cmd.previous,&cmd.order.as_str()])?.ok_or_else(||invalid("not_pending"))?;
        let p: Value = row.get(0);
        let request: Value = row.get(1);
        let b: Value = row.get(3);
        let binding = self.publication_binding(&decode(json!(row.get::<_, &str>(2)))?)?;
        require(
            b["origin"] == "fixture"
                && binding.gateway == "loopback"
                && b["destination"]["binding"] == request["binding"],
            "publication_disabled",
        )?;
        let key = provider::credential(
            "MERGE_PROOF",
            binding
                .merge_proof
                .as_deref()
                .ok_or_else(|| invalid("wrong_service"))?,
        )?;
        let mut verifier =
            Hmac::<Sha256>::new_from_slice(key.as_bytes()).map_err(|_| Error::Configuration)?;
        verifier.update(&canonical("merge_result", body).map_err(invalid)?);
        require(
            sha256(tag) && body.to_string().len() < 8192,
            "invalid_attestation",
        )?;
        let raw = (0..64)
            .step_by(2)
            .map(|i| {
                u8::from_str_radix(&tag[i..i + 2], 16).map_err(|_| invalid("invalid_attestation"))
            })
            .collect::<Result<Vec<_>>>()?;
        verifier
            .verify_slice(&raw)
            .map_err(|_| invalid("invalid_attestation"))?;
        require(
            body["request"]["intent"] == request["intent"],
            "target_mismatch",
        )?;
        let mismatch = body["request"] != request;
        let proof = json!({"body":body,"mac":tag});
        let outcome = text(&body["outcome"])?;
        let complete = match outcome {
            "not_applied" => {
                let watermark = body["closed_ms"].as_i64().unwrap_or(-1);
                p["sent_ms"].as_i64().is_some_and(|sent| watermark >= sent)
                    && watermark <= sql_number(self.now()?)?
                    && body
                        == &json!({"request":request,"outcome":"not_applied","closed_ms":watermark,
                        "request_digest":sum("merge_request",&request)?,"terminal":true,"applied":false,
                        "sealed":true,"in_flight":false,"late_effects_excluded":true})
            }
            "confirmed" => true,
            "timeout" | "404" | "unknown" | "conflict" => false,
            _ => return refuse("invalid_observation"),
        };
        let permit = text(&p["digest"])?;
        let approval = text(&p["approval"])?;
        if p["receipt"] == proof {
            return Ok(json!({"state":p["state"],"replay":true,"frozen":p["frozen"]}));
        }
        let kind = if mismatch || outcome == "conflict" {
            "conflict"
        } else if !complete {
            "observed"
        } else if p["state"] != "possibly_sent"
            || (outcome == "confirmed"
                && self.tx.query_opt(
                    "SELECT FROM clade.permit_events WHERE workspace=$1 AND reference=$2 AND kind='confirmed'",
                    &[&self.workspace.as_str(), r],
                )?.is_some())
        {
            // A lagging copy can have several uncertain generations. Retain
            // the second success report without violating one_success.
            "conflict"
        } else {
            outcome
        };
        let mut frozen = p["frozen"] == true || kind == "conflict";
        if kind == "confirmed" {
            frozen |= !eligible(
                &request,
                body,
                &p,
                binding.merge_actor.ok_or(Error::Configuration)?,
                sql_number(self.now()?)?,
            )?;
        }
        self.event(r, approval, kind, Some(permit), None, &proof)?;
        if frozen && kind == "confirmed" {
            self.event(
                r,
                approval,
                "conflict",
                Some(permit),
                None,
                &json!({"reason":"ineligible_result"}),
            )?;
        }
        let result = json!({"state":if matches!(kind,"confirmed"|"not_applied"){json!(kind)}else{p["state"].clone()},"frozen":frozen,"outbound":false});
        self.note(Op::Check, r, &result)?;
        Ok(result)
    }
}

// A real effect can be late or ineligible. It is still a terminal fact.
fn eligible(request: &Value, body: &Value, p: &Value, actor: u64, now: i64) -> Result<bool> {
    let applied = body["applied_ms"].as_i64().unwrap_or(-1);
    let commit = decode::<GitOid>(body["commit"].clone()).ok();
    let base = decode::<GitOid>(request["base"].clone())?;
    let head = decode::<GitOid>(request["key"]["head"].clone())?;
    Ok(commit.is_some_and(|m| {
        m.valid()
            && json!(m) == body["commit"]
            && m.algorithm == head.algorithm
            && m != base
            && m != head
    }) && body["actor"] == actor
        && body["parents"] == json!([request["base"], request["key"]["head"]])
        && body["tree"] == request["tree"]
        && p["sent_ms"].as_i64().is_some_and(|sent| applied >= sent)
        && applied < decode::<i64>(p["expires_ms"].clone())?
        && applied <= now
        && p["revoked"] == false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn receipt_needs_distinct_actor_exact_parents_tree_and_effect_window() {
        for (algorithm, n) in [("sha1", 40), ("sha256", 64)] {
            let oid = |c: &str| json!({"algorithm":algorithm,"value":c.repeat(n)});
            let key = MergeKey::github(701, 42, decode(oid("b")).unwrap()).unwrap();
            let request = json!({"base":oid("a"),"key":key,"tree":oid("c")});
            let body = json!({"applied_ms":50,"actor":706,"commit":oid("d"),"parents":[oid("a"),oid("b")],"tree":oid("c")});
            let p = json!({"sent_ms":50,"expires_ms":70,"revoked":false});
            assert!(eligible(&request, &body, &p, 706, 100).unwrap());
            for (field, value) in [
                ("actor", json!(703)),
                ("parents", json!([oid("b"), oid("a")])),
                ("tree", oid("a")),
                ("commit", oid("0")),
                ("commit", oid("a")),
                ("commit", oid("b")),
                ("commit", json!([algorithm, "a".repeat(n)])),
                ("commit", json!([algorithm, "d".repeat(n)])),
                ("applied_ms", json!(49)),
                ("applied_ms", json!(70)),
            ] {
                let mut bad = body.clone();
                bad[field] = value;
                assert!(!eligible(&request, &bad, &p, 706, 100).unwrap());
            }
            assert!(!eligible(&request, &body, &p, 706, 49).unwrap());
            let mut revoked = p.clone();
            revoked["revoked"] = json!(true);
            assert!(!eligible(&request, &body, &revoked, 706, 100).unwrap());
        }
    }
}
