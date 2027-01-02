//! A controlled GitHub gateway. Only the gateway holds installation rights.
//! It owns a private Git cache, atomically publishes a new ref, and returns
//! complete normalized REST facts, including closed PRs and revoked reviews.
use super::*;
use std::time::Duration;
use ureq::Agent;

pub(super) fn credential(role: &str, expected: &str) -> Result<String> {
    let key = crate::setting(&format!("CLADE_PUBLICATION_{role}"))?;
    require(
        key.len() >= 32 && hash(key.as_bytes()) == expected,
        "wrong_service",
    )?;
    Ok(key)
}
impl Binding {
    pub(super) fn validate(&self, id: i64) -> Result<()> {
        let keys = [
            &self.read_key,
            &self.verify_key,
            &self.review_key,
            &self.ci_key,
            &self.review_proof,
            &self.verify_proof,
            &self.ref_key,
            &self.pr_key,
        ];
        require(
            self.valid_live()
                && self.delivery.as_ref().is_none_or(|d| d.valid(self, &keys))
                && self.repository_id == id
                && id > 0
                && self.merge_actor.is_some() == self.merge_proof.is_some()
                && self.merge_actor.is_none_or(|id| {
                    id > 0 && ![self.author_id, self.reviewer_id, self.check_app].contains(&id)
                })
                && self.merge_proof.as_ref().is_none_or(|key| {
                    (self.gateway == "loopback" || self.delivery.is_some())
                        && sha256(key)
                        && !keys.contains(&key)
                })
                && self.installation > 0
                && self.reviewer_id != self.author_id
                && self.reviewer_id > 0
                && self.author_id > 0
                && self.check_app > 0
                && sha256(&self.protection)
                && sha256(&self.build_policy)
                && self.preview.as_str() == "isolated-preview"
                && keys
                    .iter()
                    .enumerate()
                    .all(|(i, k)| sha256(k) && !keys[..i].contains(k))
                && (if self.local_port != 0 {
                    self.gateway == "loopback"
                        && self.checker_port > 0
                        && self.local_port != self.checker_port
                } else {
                    self.checker_port == 0
                        && self.gateway.contains('.')
                        && self.gateway.split('.').all(|p| {
                            !p.is_empty()
                                && p.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                        })
                }),
            "invalid_publication_binding",
        )
    }
}
pub(super) struct Endpoint<'a> {
    policy: &'a Route,
    agent: Agent,
    base: String,
}
impl<'a> Endpoint<'a> {
    pub(super) fn new(s: &'a State) -> Result<Self> {
        Self::connect(&s.binding, &s.dev["origin"])
    }
    pub(super) fn connect(policy: &'a Route, origin: &Value) -> Result<Self> {
        if let Route::Local(s) = policy {
            let agent = Agent::config_builder()
                .proxy(None)
                .max_redirects(0)
                .max_idle_connections(0)
                .timeout_global(Some(Duration::from_secs(3)))
                .build()
                .into();
            return Ok(Self {
                policy,
                agent,
                base: format!(
                    "http://127.0.0.1:{}/v1/local/{}",
                    s.checker_port,
                    text(origin)?
                ),
            });
        }
        let p = policy.hosted()?;
        // A read-only recovery also checks the original transport binding.
        // There is no implicit upgrade of an old installation to v2.
        p.validate(p.repository_id)?;
        require(p.same_domain(origin), "invalid_origin")?;
        let address = if p.local_port > 0 {
            require(*origin == "fixture", "invalid_origin")?;
            format!("http://127.0.0.1:{}", p.local_port)
        } else {
            format!("https://{}", p.gateway)
        };
        let base = format!(
            "{address}/v1/installations/{}/repositories/{}",
            p.installation, p.repository_id
        );
        let agent = Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .max_idle_connections(0)
            .timeout_global(Some(Duration::from_secs(if p.local_port == 0 {
                15
            } else {
                3
            })))
            .build()
            .into();
        Ok(Self {
            policy,
            base,
            agent,
        })
    }
    // Fetch by the expected build key, never by a URL returned in a proof.
    // Keep large binaries out of JSON, PostgreSQL and approval cards.
    pub(super) fn artifact_hash(&self, key: &str) -> Result<String> {
        use sha2::{Digest, Sha256};
        use std::io::Read;
        require(sha256(key), "wrong_build")?;
        let mut response = self
            .agent
            .get(format!("{}/artifacts/{key}", self.base))
            .header(
                "Authorization",
                format!(
                    "Bearer {}",
                    credential("READ", self.policy.credential("READ")?)?
                ),
            )
            .call()
            .map_err(|_| invalid("artifact_unavailable"))?;
        require(
            response.status().as_u16() == 200 && !response.headers().contains_key("content-range"),
            "artifact_unavailable",
        )?;
        let mut input = response.body_mut().as_reader().take(64 * 1024 * 1024 + 1);
        let mut hash = Sha256::new();
        let mut buf = [0_u8; 32768];
        let mut total = 0;
        loop {
            let n = input
                .read(&mut buf)
                .map_err(|_| invalid("artifact_unavailable"))?;
            if n == 0 {
                break;
            }
            total += n;
            hash.update(&buf[..n]);
        }
        require((1..=64 * 1024 * 1024).contains(&total), "artifact_size")?;
        Ok(clade_engine::project::candidate::hex(&hash.finalize()))
    }
    pub(super) fn call(
        &self,
        op: Op,
        path: &str,
        write: Option<(&str, &str, Value)>,
    ) -> Result<Value> {
        let mut url = format!("{}{path}", self.base);
        if matches!(self.policy, Route::Local(_)) {
            require(
                matches!(op, Op::Verify | Op::Review),
                "publication_disabled",
            )?;
        } else if matches!(op, Op::Verify | Op::Review | Op::Ci) {
            let p = self.policy.hosted()?;
            url = if p.local_port != 0 {
                url.replacen(
                    &format!(":{}/", p.local_port),
                    &format!(":{}/", p.checker_port),
                    1,
                )
            } else {
                url.replacen("https://", "https://checks.", 1)
            };
        }
        let status = if write.is_some() { 201 } else { 200 };
        let slow: Agent;
        let agent = if path.starts_with("/delivery/") {
            slow = Agent::config_builder()
                .proxy(None)
                .max_redirects(0)
                .max_idle_connections(0)
                .timeout_global(Some(Duration::from_secs(120)))
                .build()
                .into();
            &slow
        } else {
            &self.agent
        };
        let mut response = if let Some((role, expected, body)) = write {
            self.enable_write()?;
            agent
                .post(&url)
                .header(
                    "Authorization",
                    format!("Bearer {}", credential(role, expected)?),
                )
                .send_json(body)
        } else {
            agent
                .get(&url)
                .header(
                    "Authorization",
                    format!(
                        "Bearer {}",
                        credential("READ", self.policy.credential("READ")?)?
                    ),
                )
                .call()
        }
        .map_err(|_| invalid("provider_unavailable"))?;
        require(
            response.status().as_u16() == status && !response.headers().contains_key("link"),
            "provider_response",
        )?;
        let reply: Value = response
            .body_mut()
            .with_config()
            .limit(2 * 1024 * 1024)
            .read_json()
            .map_err(|_| invalid("provider_response"))?;
        require(
            !crate::contains_nul(&reply)
                && match self.policy {
                    Route::Local(_) => {
                        reply["binding"] == self.policy.hash()?
                            && reply.get("installation").is_none()
                            && reply.get("repository_id").is_none()
                    }
                    Route::Hosted(p) => {
                        reply["repository_id"] == p.repository_id
                            && reply["installation"] == p.installation
                    }
                },
            "repository_mismatch",
        )?;
        Ok(reply)
    }
    // The immutable installation and origin are pinned on reads too. Only
    // new effects require the operator's current write enablement.
    pub(super) fn enable_write(&self) -> Result<()> {
        if matches!(self.policy, Route::Hosted(b) if b.live.is_some()) {
            require(
                std::env::var("CLADE_PUBLICATION_LIVE_BINDING")
                    .ok()
                    .as_deref()
                    == Some(self.policy.hash()?.as_str()),
                "publication_disabled",
            )?;
        }
        Ok(())
    }
    pub(super) fn preflight(&self, op: Op) -> Result<()> {
        self.enable_write()?;
        let (role, key) = self.role(op)?;
        credential(role, key)?;
        credential("READ", self.policy.credential("READ")?)?;
        if op == Op::Review {
            credential("REVIEW_PROOF", self.policy.credential("REVIEW_PROOF")?)?;
        }
        if matches!(op, Op::Verify | Op::Ci) {
            credential("VERIFY_PROOF", self.policy.credential("VERIFY_PROOF")?)?;
        }
        Ok(())
    }
    fn role(&self, op: Op) -> Result<(&'static str, &str)> {
        if matches!(self.policy, Route::Local(_)) {
            let role = match op {
                Op::Review => "REVIEW",
                Op::Verify => "VERIFY",
                _ => return refuse("publication_disabled"),
            };
            return Ok((role, self.policy.credential(role)?));
        }
        let p = self.policy.hosted()?;
        let (role, key) = match op {
            Op::PublishRef => ("REF", &p.ref_key),
            Op::CreatePr => ("PR", &p.pr_key),
            Op::Ci => ("CI", &p.ci_key),
            Op::Verify => ("VERIFY", &p.verify_key),
            Op::Review => ("REVIEW", &p.review_key),
            _ => return refuse("invalid_operation"),
        };
        Ok((role, key))
    }
    pub(super) fn send(&self, s: &State, op: Op, req: &Value) -> Result<()> {
        let (role, key) = self.role(op)?;
        let mut body = json!({"request":req});
        if let Some(g) = req.get("verification_grant") {
            let grant: clade_engine::project::processor::CheckGrant = decode(g.clone())?;
            let key = credential(role, key)?;
            body["dispatch_mac"] = json!(clade_engine::project::candidate::hex(
                &grant.tag(key.as_bytes()).map_err(invalid)?
            ));
        }
        // The local checkers use a separate read-only service mount. Only an
        // approved publish_ref may transfer a complete candidate to hosting.
        if op == Op::PublishRef {
            body["commit"] = s.commit()?["commit"].clone();
            body["entries"] = json!(s.material.edits);
        }
        let reply = self.call(op, &format!("/{}", op.name()), Some((role, key, body)))?;
        require(reply["intent"] == req["intent"], "provider_response")
    }
    pub(super) fn receipt(&self, op: Op, request: &Value) -> Result<(Value, u64)> {
        let id = text(&request["intent"])?;
        let reply = self.call(op, &format!("/receipts/{id}"), None)?;
        require(
            reply["intent"] == id
                && reply["action"] == op.name()
                && reply["request_digest"] == sum("publication_request", request)?,
            "receipt_conflict",
        )?;
        let result = &reply["result"];
        let applied = reply["applied_ms"]
            .as_u64()
            .ok_or_else(|| invalid("receipt_conflict"))?;
        require(
            applied >= decode(request["started_ms"].clone())?
                && applied < decode(request["expires_ms"].clone())?,
            "receipt_conflict",
        )?;
        if matches!(op, Op::PublishRef | Op::CreatePr) {
            require(
                result["head"] == request["head"]
                    && result["branch"] == request["branch"]
                    && result["base"] == request["base"]
                    && result["intent"] == id,
                "receipt_conflict",
            )?;
            require(
                result
                    .as_object()
                    .is_some_and(|o| o.len() == if op == Op::CreatePr { 5 } else { 4 }),
                "receipt_conflict",
            )?;
            let snap = self.call(
                Op::Snapshot,
                &format!("/snapshot/{}?state=all", text(&request["reference"])?),
                None,
            )?;
            let pulls = snap["pulls"]
                .as_array()
                .ok_or_else(|| invalid("incomplete_snapshot"))?;
            require(
                snap["complete"] == true && snap["total"] == pulls.len(),
                "incomplete_snapshot",
            )?;
            require(
                snap["ref"]["branch"] == result["branch"]
                    && snap["ref"]["head"] == result["head"]
                    && snap["ref"]["base"] == result["base"],
                "ref_conflict",
            )?;
            if op == Op::PublishRef {
                require(snap["ref"] == *result && pulls.is_empty(), "ref_conflict")?;
            }
            if op == Op::CreatePr {
                require(pulls.len() == 1, "pr_conflict")?;
                let pr = &pulls[0];
                require(
                    pr["number"] == result["number"]
                        && pr["intent"] == id
                        && pr["head"] == request["head"]
                        && pr["base"] == request["base"]
                        && pr["branch"] == request["branch"]
                        && pr["target"] == "main"
                        && pr["body"] == request["pr"]
                        && pr["head_repo"] == self.policy.hosted()?.repository_id
                        && pr["base_repo"] == self.policy.hosted()?.repository_id
                        && pr["user"] == self.policy.hosted()?.author_id
                        && pr["complete"] == true
                        && pr["files"] == request["files"]
                        && pr["changed_files"]
                            == pr["files"].as_array().ok_or(Error::CorruptData)?.len(),
                    "pr_conflict",
                )?;
                require(
                    result["number"].as_i64().is_some_and(|n| n > 0),
                    "receipt_conflict",
                )?;
            }
        }
        Ok((result.clone(), applied))
    }
    pub(super) fn current(&self, s: &State, op: Op) -> Result<Value> {
        let p = s.binding.hosted()?;
        let h = s.commit()?;
        let state = self.call(
            Op::Snapshot,
            &format!("/snapshot/{}?state=all", s.reference),
            None,
        )?;
        require(
            state["base"] == s.dev["base"]
                && state["protected"] == true
                && state["strict"] == true
                && state["protection"] == p.protection
                && state["base_guard"] == true,
            "base_mismatch",
        )?;
        let prs = state["pulls"]
            .as_array()
            .ok_or_else(|| invalid("incomplete_snapshot"))?;
        require(
            state["complete"] == true && state["total"] == prs.len(),
            "incomplete_snapshot",
        )?;
        if op == Op::PublishRef {
            require(state["ref"] == false && prs.is_empty(), "ref_conflict")?;
            return Ok(json!({"absent":true}));
        }
        require(
            state["ref"] == *s.fact(Op::PublishRef)? && state["ref"]["head"] == h["head"],
            "ref_conflict",
        )?;
        if op == Op::CreatePr {
            require(prs.is_empty(), "pr_conflict")?;
            return Ok(state["ref"].clone());
        }
        require(prs.len() == 1, "pr_conflict")?;
        let pr = &prs[0];
        let link = s.fact(Op::CreatePr)?;
        require(
            pr["number"] == link["number"]
                && pr["intent"] == link["intent"]
                && pr["head"] == h["head"]
                && pr["branch"] == s.branch()
                && pr["target"] == "main"
                && pr["base"] == s.dev["base"]
                && pr["head_repo"] == p.repository_id
                && pr["base_repo"] == p.repository_id
                && pr["user"] == p.author_id
                && pr["body"] == s.pr_body()?
                && pr["open"] == true
                && pr["draft"] == false
                && pr["mergeable"] == true,
            "pr_conflict",
        )?;
        let files = s.file_facts()?;
        require(
            pr["files"] == files
                && pr["changed_files"] == files.as_array().ok_or(Error::CorruptData)?.len()
                && pr["complete"] == true,
            "file_mismatch",
        )?;
        let q = json!({"schema":"clade.proposal.v1","order":s.dev["order"],"change":s.reference,"subject":s.subject()?,"branch":s.branch(),"base":s.dev["base"],"head":h["head"],"tree":h["tree"],"diff":h["diff"],"number":link["number"],"files":files,"policy":s.dev["policy_ref"],"flow":s.dev["flow_ref"],"protection":p.protection,"binding":s.binding_hash()?,"preview":p.preview,"build_policy":p.build_policy,"serial":s.round().max(1)});
        if op == Op::Snapshot {
            return Ok(q);
        }
        require(*s.proposal()? == q, "stale_proposal")?;
        if op == Op::Ci {
            return Ok(q);
        }
        let ci = s.fact(Op::Ci)?;
        let qid = sum("proposal", &q)?;
        let check = &state["check"];
        let review = &state["review"];
        require(
            check["id"] == ci["check_id"]
                && check["app"] == p.check_app
                && check["name"] == "clade/verify-v2"
                && check["q"] == qid
                && check["head"] == h["head"]
                && check["conclusion"] == "success"
                && check["proof"] == ci["proof"]
                && state["checks_complete"] == true
                && state["check_count"] == 1,
            "untrusted_check",
        )?;
        require(
            review["id"].as_u64().is_some_and(|i| i > 0)
                && review["user"] == p.reviewer_id
                && review["q"] == qid
                && review["head"] == h["head"]
                && review["after_check"] == check["id"]
                && review["decision"] == "approved"
                && state["outstanding"] == 0
                && state["reviews_complete"] == true,
            "missing_review",
        )?;
        let evidence = json!({"q":qid,"check":check,"review":review,"ci":sum("publication_receipt",ci)?,"protection":p.protection});
        if op == Op::Authorize {
            require(*s.evidence()? == evidence, "stale_evidence")?;
        }
        Ok(evidence)
    }
}
