//! Trusted host for a structured, offline editor. Only approved baseline bytes
//! enter the model request. Neither untrusted child can write the snapshot.
mod checkout;
use super::{Client, Result, container::Container};
use clade_engine::{
    delivery::sha256,
    device::{
        Capability, Failure, Fence, Mode,
        context::{Operation, Part, assemble},
    },
    project::candidate::{CHUNK, Chunk, EDITOR, EditPlan, Edits, Execution, Upload, hash, hex},
};
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn step<T>(end: Instant, task: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout_at(end.into(), task)
        .await
        .unwrap_or(Err("timeout"))
}

struct Session<'a> {
    client: &'a Client,
    host: &'a str,
    fence: Fence,
    until: Instant,
}
impl Session<'_> {
    async fn call(&self, command: Operation) -> Result<Value> {
        let client = self.client.clone();
        let end = self.until;
        tokio::task::spawn_blocking(move || client.context_call(command, end))
            .await
            .map_err(|_| "client_failed")?
            .map(|(_, v)| v)
    }
    async fn renew(&mut self) -> Result<()> {
        let start = Instant::now();
        let reply = self
            .call(Operation::Heartbeat {
                fence: self.fence.clone(),
            })
            .await?;
        self.until = start
            + Duration::from_millis(
                reply["remaining_ms"]
                    .as_u64()
                    .ok_or("invalid_grant")?
                    .min(30000),
            );
        Ok(())
    }
    async fn execute(
        &mut self,
        image: &str,
        dir: Option<&Path>,
        input: &[u8],
    ) -> Result<(Vec<u8>, u8)> {
        self.renew().await?;
        let container = Container::isolated(
            self.host,
            image,
            self.fence.instance.as_str(),
            dir,
            self.until,
        )
        .await?;
        let step_end = Instant::now() + Duration::from_secs(20);
        let task = async {
            self.renew().await?;
            let args = if dir.is_some() {
                ["node", "--test"]
            } else {
                ["node", "/opt/clade/session.cjs"]
            };
            let mut child = container.exec(&args)?;
            let mut stdin = child.stdin.take().ok_or("stdio")?;
            let mut stdout = child.stdout.take().ok_or("stdio")?.take(524289);
            let job = async {
                stdin.write_all(input).await.map_err(|_| "stdio")?;
                drop(stdin);
                let mut out = Vec::new();
                stdout.read_to_end(&mut out).await.map_err(|_| "stdio")?;
                if out.len() > 524288 {
                    return Err("frame_limit");
                }
                let status = child.wait().await.map_err(|_| "executor_failed")?;
                let code = status
                    .code()
                    .filter(|c| matches!(c, 0 | 1))
                    .ok_or("executor_failed")?;
                if dir.is_none() && code != 0 {
                    return Err("executor_failed");
                }
                Ok((out, code as u8))
            };
            tokio::pin!(job);
            loop {
                tokio::select! {biased;
                    _=tokio::signal::ctrl_c()=>return Err("interrupted"),
                    _=tokio::time::sleep_until(self.until.min(step_end).into())=>return Err("timeout"),
                    _=tokio::time::sleep(Duration::from_secs(6))=>self.renew().await?,
                    result=&mut job=>return result,
                }
            }
        };
        let result = step(step_end, task).await;
        container.close().await.map_err(|_| "cleanup_failed")?;
        result
    }
    async fn collect(
        &mut self,
        repo: &Path,
        root: &Path,
        grant: &Value,
        plan: &EditPlan,
    ) -> Result<Value> {
        let parts: Vec<Part> =
            serde_json::from_value(grant["parts"].clone()).map_err(|_| "invalid_grant")?;
        let mut tree = tokio::time::timeout_at(
            self.until.into(),
            checkout::Snapshot::prepare(repo, root, &self.fence, plan, &parts),
        )
        .await
        .map_err(|_| "timeout")??;
        let wire = assemble(&self.fence, 1, &parts)?;
        let turn = self
            .call(Operation::Turn {
                fence: self.fence.clone(),
                previous: grant["scope_digest"]
                    .as_str()
                    .ok_or("invalid_grant")?
                    .to_string(),
                reads: vec![],
                wire: wire.clone(),
            })
            .await?;
        let consumed = turn["consumed"]
            .as_str()
            .ok_or("invalid_grant")?
            .to_string();
        let wire_sha256 = hash(wire.as_bytes());
        if turn["manifest"]["wire_sha256"] != wire_sha256 {
            return Err("input_mismatch");
        }
        let (reply, _) = self
            .execute(&plan.model_image, None, wire.as_bytes())
            .await?;
        let edits: Edits = serde_json::from_slice(&reply).map_err(|_| "invalid_edits")?;
        if serde_json::from_slice::<Value>(&reply).ok() != Some(json!(edits)) {
            return Err("invalid_edits");
        }
        self.renew().await?;
        tree.edit(plan, &edits)?;
        let response_sha256 = clade_engine::project::digest("edits", &edits)?;
        self.call(Operation::Edited {
            fence: self.fence.clone(),
            consumed: consumed.clone(),
            response_sha256: response_sha256.clone(),
        })
        .await?;
        let (_, exit) = self
            .execute(&plan.toolchain.image_digest, Some(&tree.dir), &[])
            .await?;
        let files = tree.collect()?;
        let execution = Execution {
            consumed: consumed.clone(),
            files: files.iter().map(Upload::from).collect(),
            test: edits.test,
            exit,
            wire_sha256,
            response_sha256,
        };
        self.call(Operation::Begin {
            fence: self.fence.clone(),
            execution,
        })
        .await?;
        let mut last = Instant::now();
        for file in &files {
            for (i, bytes) in file.text.as_bytes().chunks(CHUNK).enumerate() {
                if last.elapsed() >= Duration::from_secs(5) {
                    self.renew().await?;
                    last = Instant::now();
                }
                let chunk = Chunk {
                    path: file.path.clone(),
                    index: i as u32,
                    sha256: hash(bytes),
                    hex: hex(bytes),
                };
                self.call(Operation::Part {
                    fence: self.fence.clone(),
                    chunk,
                })
                .await?;
            }
        }
        if tree.collect()? != files {
            return Err("unexpected_changes");
        }
        let result = self
            .call(Operation::Seal {
                fence: self.fence.clone(),
                consumed,
            })
            .await?;
        if result["kind"] != "sealed" || !result["reference"].as_str().is_some_and(sha256) {
            return Err("invalid_receipt");
        }
        Ok(
            json!({"status":"sealed","reference":result["reference"],"tree":result["candidate_tree"],"diff":result["diff_digest"],"instance":self.fence.instance,"retained":true,"advisory_exit":exit}),
        )
    }
}
impl Client {
    pub async fn candidate_once(
        &self,
        cap: &Capability,
        repo: &Path,
        root: &Path,
        host: &str,
        model: String,
        test: String,
    ) -> Result<Value> {
        if !cap.valid()
            || cap.model.as_str() != EDITOR
            || cap.mode != Mode::Edit
            || !sha256(&model)
            || !sha256(&test)
        {
            return Err("invalid_editor");
        }
        let command = Operation::CandidatePoll {
            capability: cap.clone(),
            model_image: model.clone(),
            test_image: test.clone(),
        };
        let client = self.clone();
        let start = Instant::now();
        let (_, grant) = tokio::task::spawn_blocking(move || {
            client.context_call(command, start + Duration::from_secs(12))
        })
        .await
        .map_err(|_| "client_failed")??;
        if grant["idle"] == true {
            return Ok(json!({"idle":true}));
        }
        let plan: EditPlan =
            serde_json::from_value(grant["editor"].clone()).map_err(|_| "invalid_grant")?;
        if grant["kind"] != "leased"
            || grant["capability"] != json!(cap)
            || plan.snapshot.is_some() != self.native
            || plan.model_image != model
            || plan.toolchain.image_digest != test
            || !matches!(grant["origin"].as_str(), Some("fixture" | "lab"))
        {
            return Err("invalid_grant");
        }
        let fence = serde_json::from_value(grant["fence"].clone()).map_err(|_| "invalid_grant")?;
        let until = start
            + Duration::from_millis(
                grant["remaining_ms"]
                    .as_u64()
                    .ok_or("invalid_grant")?
                    .min(30000),
            );
        let mut session = Session {
            client: self,
            host,
            fence,
            until,
        };
        let result = session.collect(repo, root, &grant, &plan).await;
        if let Err(code) = result {
            // A disconnected seal may already be committed. Never send a
            // second attempt or label an unknown result as a known failure.
            if !matches!(
                code,
                "lease_lost" | "transport_error" | "invalid_receipt" | "busy"
            ) {
                let failure = Operation::Failed {
                    fence: session.fence.clone(),
                    reason: Failure::Executor,
                };
                if session.call(failure).await.is_err() {
                    eprintln!("failure receipt not acknowledged");
                }
            }
            eprintln!("retained instance {}", session.fence.instance.as_str());
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn step_deadline_includes_awaiting_renewal() {
        let result = step(Instant::now() + Duration::from_millis(25), async {
            tokio::time::sleep(Duration::from_millis(10)).await;
            std::future::pending::<Result<()>>().await
        })
        .await;
        assert_eq!(result, Err("timeout"));
    }
}
