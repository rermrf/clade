//! One isolated process per turn. The provider sees only the verified wire.
//! Never retry process creation to recover an uncertain inference.
use super::*;
use clade_engine::{
    EventId,
    device::context::agent::{self, Action, Response, Step, v2},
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
    async fn codex_turn(
        &mut self,
        suite: &Suite,
        request: &Value,
        tree: &checkout::Snapshot,
    ) -> Result<(Response, Value)> {
        let call_id: EventId =
            serde_json::from_value(request["call_id"].clone()).map_err(|_| "invalid_request")?;
        let wire = request["parts"][0]["text"].as_str().ok_or("call_pending")?;
        if request["wire_sha256"] != hash(wire.as_bytes())
            || wire.len() > suite.limits.input_window()?
            || suite.model.image_digest != v2::IMAGE
        {
            return Err("invalid_request");
        }
        let frame: Value = serde_json::from_str(wire).map_err(|_| "invalid_request")?;
        let files = tree.collect()?;
        let deadline = self
            .until
            .min(Instant::now() + Duration::from_millis(suite.limits.step_ms.into()));
        let container = Container::isolated(
            self.host,
            v2::IMAGE,
            self.fence.instance.as_str(),
            None,
            deadline,
        )
        .await?;
        let result=step(deadline,async{
            self.renew().await?;
            let mut server=crate::codex::isolated::Turn::open(&container).await?;
            let result= {
                let run=async{
                    let raw=server.request(wire).await?;
                    let sent=self.agent_step(Step::Dispatch{call_id:call_id.clone(),process:container.identity().to_string(),thread:server.thread.clone(),turn:server.turn.clone(),raw}).await?;
                    let receipt=&sent["parts"][0]["receipt"];
                    let key=std::env::var("CLADE_MODEL_RECEIPT_KEY").map_err(|_|"model_capability_denied")?;
                    let (item,terminal)=server.complete(receipt,key.as_bytes(),request["permit"].as_str().ok_or("invalid_grant")?,request["wire_sha256"].as_str().ok_or("invalid_request")?).await?;
                    let response=Response{
                        thread:serde_json::from_value(request["thread"].clone()).map_err(|_|"invalid_grant")?,
                        turn:server.turn.clone().try_into()?,
                        call_id:call_id.clone(),
                        draft:request["draft"].as_str().ok_or("invalid_grant")?.into(),
                        result:v2::translate(receipt["text"].as_str().ok_or("invalid_receipt")?,&frame,&tree.issued_files(&frame)?,&files,suite.test.id.clone())?,
                    };
                    let completion=Step::Complete{call_id:call_id.clone(),wire:wire.into(),files,receipt:receipt.clone(),item,terminal};
                    let mut status=match self.agent_step(completion).await{
                        Ok(v)=>v,
                        Err("transport_error")=>self.agent_step(Step::Lookup{call_id:call_id.clone()}).await?,
                        Err(e)=>return Err(e)
                    };
                    let m=if status["manifest"].is_object(){&status["manifest"]}else{&status};
                    if status["call_id"]!=call_id.as_str()||!status["consumed"].is_string()||m["turn"]!=server.turn||
                        m["response_sha256"]!=hash(json!(response).to_string().as_bytes())||m["provider"]!=receipt["fact"]{return Err("invalid_receipt")}
                    status["state"]=m["state"].clone();
                    Ok((response,status))
                };
                tokio::pin!(run);
                loop{
                    tokio::select!{biased;
                        _=tokio::signal::ctrl_c()=>break Err("cancelled"),
                        _=tokio::time::sleep_until((deadline-Duration::from_millis(200)).into())=>break Err("timeout"),
                        r=&mut run=>break r,
                        _=tokio::time::sleep(Duration::from_secs(5))=>{
                            if let Err(e)=self.call(Operation::Heartbeat{fence:self.fence.clone()}).await{break Err(e)}
                        }
                    }
                }
            };
            if result.is_err(){server.interrupt().await}
            result
        }).await;
        container.close().await.map_err(|_| "cleanup_failed")?;
        result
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
        let codex = permit["adapter"] == v2::PROTOCOL;
        let id = clade_engine::project::digest_version(v2::experiment::domain(permit), permit, 2)?;
        if grant["model_policy_ref"] != id
            || std::env::var("CLADE_MODEL_PERMIT").as_deref() != Ok(&id)
            || permit["origin"] != grant["origin"]
            || permit["model_image"] != plan.model_image
            || (permit.get("experiment").is_none()
                && (permit["outbound"] != false || permit["fee_micros"] != 0))
            || (permit.get("experiment").is_some()
                && (v2::experiment::Policy::parse(permit).is_err()
                    || plan.model_image != v2::IMAGE))
            || (!codex && permit["adapter"] != agent::PROTOCOL)
            || (codex
                && permit.get("experiment").is_none()
                && (permit["offline"]["profile"]
                    != v2::contract(permit["offline"]["profile"]["handoff"] == true)
                    || permit["origin"] != "fixture"
                    || plan.model_image != v2::IMAGE))
            || (permit["origin"] == "live"
                && std::env::var("CLADE_LIVE_MODEL_IMAGE").as_deref() != Ok(&plan.model_image))
        {
            return Err("model_capability_denied");
        }
        receipt_key(permit)?;
        let admission_only = permit["admission_only"] == true;
        let (thread, probe) = if codex {
            (
                uuid::Uuid::new_v4().to_string().try_into()?,
                v2::probe(&grant["origin"], &v2::experiment::profile(permit)),
            )
        } else {
            let (raw,_)=self.execute(&plan.model_image,None,json!({"method":"initialize","protocol":agent::PROTOCOL,"admission_only":admission_only}).to_string().as_bytes(),Some(suite)).await?;
            let handshake: Value =
                serde_json::from_slice(&raw).map_err(|_| "model_capability_denied")?;
            let thread: EventId = serde_json::from_value(handshake["thread"].clone())
                .map_err(|_| "model_capability_denied")?;
            let probe = agent::probe(&grant["origin"], admission_only);
            if handshake != json!({"thread":thread,"probe":probe}) {
                return Err("model_capability_denied");
            }
            (thread, probe)
        };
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
            let (reply, status) = if codex {
                self.codex_turn(suite, &req, &tree).await?
            } else {
                self.invoke(suite, &req, grant).await?
            };
            previous = status["consumed"].as_str().ok_or("call_pending")?.into();
            let state = &status["state"];
            match reply.result {
                Action::Read { ranges } => {
                    for r in ranges {
                        if codex
                            && r.index >= grant["optional"].as_array().ok_or("invalid_grant")?.len()
                        {
                            continue;
                        }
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
