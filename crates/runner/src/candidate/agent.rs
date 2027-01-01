//! One isolated process per turn. The provider sees only the verified wire.
//! Never retry process creation to recover an uncertain inference.
use super::*;
use clade_engine::{
    EventId,
    device::context::agent::{self, Action, Response, Step},
    project::{
        candidate::File,
        processor::{Reason, Suite},
    },
};
fn parse(bytes: &[u8]) -> Result<Response> {
    let response: Response = serde_json::from_slice(bytes).map_err(|_| "invalid_response")?;
    if serde_json::from_slice::<Value>(bytes).ok() != Some(json!(response)) {
        return Err("invalid_response");
    }
    Ok(response)
}
fn receipt_key(permit: &Value) -> Result<String> {
    let secret = std::env::var("CLADE_MODEL_RECEIPT_KEY").map_err(|_| "model_capability_denied")?;
    if secret.len() < 32 || permit["receipt_key"] != hash(secret.as_bytes()) {
        return Err("model_capability_denied");
    }
    Ok(secret)
}
impl Session<'_> {
    async fn agent_step(&self, step: Step) -> Result<Value> {
        self.call(Operation::Agent {
            fence: self.fence.clone(),
            step: Box::new(step),
        })
        .await
    }
    async fn invoke(
        &mut self,
        suite: &Suite,
        request: &Value,
        grant: &Value,
    ) -> Result<(Response, Value)> {
        let id: EventId =
            serde_json::from_value(request["call_id"].clone()).map_err(|_| "invalid_request")?;
        let permit = grant["model_policy_ref"].as_str().ok_or("invalid_grant")?;
        let secret = receipt_key(&grant["model_permit"])?;
        let Some(wire) = request["parts"][0]["text"].as_str() else {
            // Exact request replay after a lost input ACK. No child has been started.
            let fingerprint = request["wire_sha256"].as_str().ok_or("invalid_request")?;
            let tag = agent::tag(
                secret.as_bytes(),
                permit,
                fingerprint,
                &json!({"aborted":id}),
                0,
            )?;
            self.agent_step(Step::Abort { call_id: id, tag }).await?;
            return Err("disconnected");
        };
        let fingerprint = hash(wire.as_bytes());
        if request["wire_sha256"] != fingerprint
            || request["permit"] != permit
            || wire.len() > suite.limits.input_window()?
        {
            return Err("invalid_request");
        }
        let output = self
            .execute(
                &suite.model.image_digest,
                None,
                wire.as_bytes(),
                Some(suite),
            )
            .await;
        let (bytes, _) = match output {
            Ok(o) => o,
            Err(e @ ("cleanup_failed" | "transport_error" | "lease_lost")) => return Err(e),
            Err(e) => {
                // Only an offline, one-shot process whose container is known closed.
                let tag = agent::tag(
                    secret.as_bytes(),
                    permit,
                    &fingerprint,
                    &json!({"aborted":id}),
                    0,
                )?;
                self.agent_step(Step::Abort { call_id: id, tag }).await?;
                return Err(e);
            }
        };
        let end_call = || -> Result<Step> {
            Ok(Step::Abort {
                call_id: id.clone(),
                tag: agent::tag(
                    secret.as_bytes(),
                    permit,
                    &fingerprint,
                    &json!({"aborted":id}),
                    0,
                )?,
            })
        };
        let response = match parse(&bytes) {
            Ok(r)
                if r.call_id == id
                    && r.thread.as_str() == request["thread"]
                    && r.draft == request["draft"] =>
            {
                r
            }
            _ => {
                self.agent_step(end_call()?).await?;
                return Err("invalid_response");
            }
        };
        let tag = agent::tag(
            secret.as_bytes(),
            permit,
            &fingerprint,
            &json!(response),
            bytes.len(),
        )?;
        let receipt = self
            .agent_step(Step::Reply {
                response: response.clone(),
                output_bytes: bytes.len(),
                tag,
            })
            .await;
        let mut status = match receipt {
            Ok(r) if r["kind"] == "consumed" => r,
            Err("transport_error") => {
                self.agent_step(Step::Lookup {
                    call_id: id.clone(),
                })
                .await?
            }
            Err(e @ ("context_overflow" | "request_refused")) => {
                self.agent_step(end_call()?).await?;
                return Err(e);
            }
            Err(e) => return Err(e),
            _ => return Err("invalid_receipt"),
        };
        let result = if status["manifest"].is_object() {
            &status["manifest"]
        } else {
            &status
        };
        if status["call_id"] != id.as_str()
            || status["pending"] == true
            || !status["consumed"].is_string()
            || result["turn"] != response.turn.as_str()
            || result["response_sha256"] != hash(json!(response).to_string().as_bytes())
        {
            return Err("call_pending");
        }
        status["state"] = result["state"].clone();
        Ok((response, status))
    }
    pub(super) async fn develop(
        &mut self,
        grant: &Value,
        plan: &EditPlan,
        mut tree: checkout::Snapshot,
        root: &Path,
    ) -> Result<Value> {
        let suite = plan
            .toolchain
            .processors
            .as_ref()
            .ok_or("invalid_processors")?;
        let permit = &grant["model_permit"];
        let id = clade_engine::project::digest_version("model_permit", permit, 2)?;
        if grant["model_policy_ref"] != id
            || std::env::var("CLADE_MODEL_PERMIT").as_deref() != Ok(&id)
            || permit["origin"] != grant["origin"]
            || permit["model_image"] != plan.model_image
            || permit["outbound"] != false
            || permit["fee_micros"] != 0
            || permit["adapter"] != agent::PROTOCOL
            || (permit["origin"] == "live"
                && std::env::var("CLADE_LIVE_MODEL_IMAGE").as_deref() != Ok(&plan.model_image))
        {
            return Err("model_capability_denied");
        }
        receipt_key(permit)?;
        let admission_only = permit["admission_only"] == true;
        let (raw,_)=self.execute(&plan.model_image,None,json!({"method":"initialize","protocol":agent::PROTOCOL,"admission_only":admission_only}).to_string().as_bytes(),Some(suite)).await?;
        let handshake: Value =
            serde_json::from_slice(&raw).map_err(|_| "model_capability_denied")?;
        let thread: EventId = serde_json::from_value(handshake["thread"].clone())
            .map_err(|_| "model_capability_denied")?;
        let probe = agent::probe(&grant["origin"], admission_only);
        if handshake != json!({"thread":thread,"probe":probe}) {
            return Err("model_capability_denied");
        }
        let tag = agent::tag(
            receipt_key(permit)?.as_bytes(),
            &id,
            grant["development"].as_str().ok_or("invalid_grant")?,
            &json!({"thread":thread,"probe":probe,"fence":self.fence}),
            0,
        )?;
        self.agent_step(Step::Open {
            thread: thread.clone(),
            probe,
            tag,
        })
        .await?;
        if admission_only {
            return Ok(json!({"status":"admission_only","thread":thread,"fence":self.fence}));
        }
        let mut previous = grant["scope_digest"]
            .as_str()
            .ok_or("invalid_grant")?
            .to_string();
        let mut reads = Vec::new();
        let mut issued_refs = std::collections::BTreeMap::<_, EventId>::new();
        let mut observed = None;
        for _ in 0..permit["max_calls"].as_u64().ok_or("invalid_grant")?.min(8) {
            self.renew().await?;
            let call_id: EventId = uuid::Uuid::new_v4().to_string().try_into()?;
            let req = self
                .agent_step(Step::Request {
                    call_id: call_id.clone(),
                    previous,
                    files: tree.collect()?,
                    reads: std::mem::take(&mut reads),
                })
                .await?;
            if req["thread"] != thread.as_str() || req["call_id"] != call_id.as_str() {
                return Err("invalid_request");
            }
            let (reply, status) = self.invoke(suite, &req, grant).await?;
            previous = status["consumed"].as_str().ok_or("call_pending")?.into();
            let state = &status["state"];
            match reply.result {
                Action::Read { ranges } => {
                    for r in ranges {
                        let key = (r.index, r.offset, r.limit);
                        if let Some(id) = issued_refs.get(&key) {
                            reads.push(id.clone());
                            continue;
                        }
                        if self.until.saturating_duration_since(Instant::now())
                            < Duration::from_secs(12)
                        {
                            self.renew().await?
                        }
                        let op = Operation::Read {
                            fence: self.fence.clone(),
                            source: serde_json::from_value(
                                grant["optional"][r.index]["source"].clone(),
                            )
                            .map_err(|_| "source_denied")?,
                            offset: r.offset,
                            limit: r.limit,
                        };
                        let client = self.client.clone();
                        let end = self.until;
                        let (id, issued) =
                            tokio::task::spawn_blocking(move || client.context_call(op, end))
                                .await
                                .map_err(|_| "client_failed")??;
                        if issued["kind"] != "issued" {
                            return Err("source_denied");
                        }
                        issued_refs.insert(key, id.clone());
                        reads.push(id)
                    }
                }
                Action::Apply { changes, test } => {
                    let edits = Edits {
                        test,
                        edits: changes
                            .into_iter()
                            .map(|e| File {
                                path: e.path,
                                text: e.text,
                            })
                            .collect(),
                    };
                    tree.edit(plan, &edits)?;
                    let files = tree.collect()?;
                    if json!(files.iter().map(Upload::from).collect::<Vec<_>>()) != state["files"] {
                        return Err("unexpected_changes");
                    }
                    let o = self
                        .test(
                            suite,
                            &tree,
                            root,
                            state["draft"].as_str().ok_or("invalid_receipt")?,
                            &files,
                        )
                        .await?;
                    if !matches!(
                        o.reason,
                        Reason::Pass | Reason::CompileFailed | Reason::TestFailed
                    ) {
                        return Err("execution_stopped");
                    }
                    observed = Some(o)
                }
                Action::Diff { .. } => {}
                Action::Stop {} => return Err("agent_stopped"),
                Action::Confirm { .. } => {
                    let observation = observed.ok_or("test_required")?;
                    if observation.reason != Reason::Pass
                        || state["phase"] != "frozen"
                        || observation.draft_or_commit != state["draft"]
                    {
                        return Err("unconfirmed");
                    }
                    let edits = Edits {
                        test: suite.test.id.clone(),
                        edits: tree.collect()?,
                    };
                    let response_sha256 = clade_engine::project::digest("edits", &edits)?;
                    self.call(Operation::Edited {
                        fence: self.fence.clone(),
                        consumed: previous.clone(),
                        response_sha256: response_sha256.clone(),
                    })
                    .await?;
                    let execution = Execution {
                        observation: Some(Box::new(observation)),
                        consumed: previous,
                        files: edits.edits.iter().map(Upload::from).collect(),
                        test: edits.test,
                        exit: 0,
                        wire_sha256: req["wire_sha256"].as_str().ok_or("invalid_receipt")?.into(),
                        response_sha256,
                    };
                    return self.upload(&tree, execution).await;
                }
            }
        }
        Err("context_overflow")
    }
}
