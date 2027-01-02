//! Local, credential-separated execution agent.
#![forbid(unsafe_code)]
mod candidate;
pub use candidate::processor::{IndependentCheck, VerifierLedger};
mod codex;
mod container;
mod context;
mod worktree;
use clade_engine::device::{Capability, Change, Failure, Grant, Mode, Operation, Request, Tool};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

type Result<T> = std::result::Result<T, &'static str>;

pub async fn discard_created(host: &str, instance: &str, id: &str) -> Result<()> {
    container::Container::discard_created(host, instance, id).await
}

#[derive(Clone)]
pub struct Client {
    pub(crate) native: bool,
    pub(crate) agent: bool,
    pub(crate) experiment: bool,
    pub(crate) metered: bool,
    port: u16,
    token: String,
}

impl Client {
    pub fn new(port: u16, token: String) -> Result<Self> {
        if port == 0 || token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid_device_config");
        }
        Ok(Self {
            port,
            token,
            native: false,
            agent: false,
            experiment: false,
            metered: false,
        })
    }

    pub fn agent_snapshot(mut self) -> Self {
        self.agent = true;
        self.native_snapshot()
    }
    pub fn native_snapshot(mut self) -> Self {
        self.native = true;
        self
    }
    pub fn send(&self, request: &Request) -> Result<Value> {
        self.send_message(request, None, false)
    }

    fn send_message(
        &self,
        request: &impl serde::Serialize,
        deadline: Option<std::time::Instant>,
        dispatch: bool,
    ) -> Result<Value> {
        let mut timeout = Duration::from_secs(if self.metered && dispatch { 20 } else { 6 });
        if let Some(end) = deadline {
            timeout = timeout.min(end.saturating_duration_since(std::time::Instant::now()));
            if timeout.is_zero() {
                return Err("lease_lost");
            }
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .timeout_global(Some(timeout))
            .http_status_as_error(false)
            .build()
            .into();
        let mut response = agent
            .post(format!("http://127.0.0.1:{}/device", self.port))
            .header("Content-Type", "application/json")
            .header("Authorization", format!("Bearer {}", self.token))
            .send_json(request)
            .map_err(|_| "transport_error")?;
        let data: Value = response
            .body_mut()
            .with_config()
            .limit(512 * 1024)
            .read_json()
            .map_err(|_| "transport_error")?;
        if response.status().is_success() && data.get("result").is_some() {
            Ok(data["result"].clone())
        } else {
            Err(match data["error"].as_str() {
                Some("device_busy") => "device_busy",
                Some("unauthorized") => "unauthorized",
                Some("context_overflow") if deadline.is_some() => "context_overflow",
                Some("busy") if deadline.is_some() => "busy",
                Some("busy" | "database_error") => "transport_error",
                Some("stale_attempt" | "lease_expired" | "stale_binding" | "not_approved") => {
                    "lease_lost"
                }
                _ => "request_refused",
            })
        }
    }

    pub fn call(&self, command: Operation) -> Result<Value> {
        let request = Request {
            id: uuid::Uuid::new_v4().to_string().try_into()?,
            command,
        };
        match self.send(&request) {
            Err("transport_error") => self.send(&request),
            other => other,
        }
    }

    async fn async_call(&self, op: Operation) -> Result<Value> {
        let client = self.clone();
        tokio::task::spawn_blocking(move || client.call(op))
            .await
            .map_err(|_| "client_failed")?
    }

    async fn update(&self, g: &Grant, change: Change) -> Result<Value> {
        self.async_call(Operation::Update {
            fence: g.fence.clone(),
            change,
        })
        .await
    }

    pub async fn once(
        &self,
        cap: &Capability,
        repo: &Path,
        root: &Path,
        host: &str,
        network: Option<&str>,
    ) -> Result<Value> {
        let start = Instant::now();
        let v = self
            .async_call(Operation::Poll {
                capability: cap.clone(),
            })
            .await?;
        if v["idle"] == true {
            return Ok(v);
        }
        let g: Grant = serde_json::from_value(v).map_err(|_| "invalid_grant")?;
        if &g.capability != cap || !cap.valid() {
            return Err("invalid_grant");
        }
        let end = start + Duration::from_millis(g.remaining_ms.min(3_600_000));
        let outcome = self.perform(&g, repo, root, host, network, end).await;
        if let Err(code) = outcome {
            let reason = match code {
                "timeout" => Failure::Timeout,
                "interrupted" => Failure::Interrupted,
                "transport_error" | "disconnected" | "outcome_unknown" => Failure::Unknown,
                "invalid_file" | "unexpected_changes" => Failure::Scope,
                "invalid_repo" | "tree_exists" | "git_failed" => Failure::Preparation,
                _ => Failure::Executor,
            };
            if self.update(&g, Change::Failed { reason }).await.is_err() {
                eprintln!("failure receipt not acknowledged");
            }
        }
        outcome
    }

    async fn perform(
        &self,
        g: &Grant,
        repo: &Path,
        root: &Path,
        host: &str,
        network: Option<&str>,
        end: Instant,
    ) -> Result<Value> {
        let tree = timeout_at(end, worktree::Tree::prepare(repo, root, g))
            .await
            .map_err(|_| "timeout")??;
        let sent = Instant::now();
        let ack = timeout_at(
            end,
            self.update(
                g,
                Change::Prepared {
                    tree: g.fence.instance.clone(),
                    head: g.head.clone(),
                },
            ),
        )
        .await
        .map_err(|_| "timeout")??;
        let remaining = ack["remaining_ms"].as_u64().ok_or("invalid_grant")?;
        let end = end.min(sent + Duration::from_millis(remaining.min(3_600_000)));
        let mut grant = g.clone();
        grant.remaining_ms = end.saturating_duration_since(Instant::now()).as_millis() as u64;
        if grant.remaining_ms < 1000 {
            return Err("timeout");
        }
        // Creation starts only an inert sleep. Do not drop creation mid-flight
        // and lose the immutable ID needed for cleanup.
        let instance = container::Container::launch(&tree, &grant, host, network).await?;
        let result = self.supervise(&instance, g, end).await;
        instance.close().await?;
        let report = result?;
        if report.len() > 4096 || report.trim().is_empty() {
            return Err("invalid_report");
        }
        let digest = tree.verify(g).await?;
        let changed = digest != tree.before;
        if g.capability.mode == Mode::Review && changed {
            return Err("unexpected_changes");
        }
        let mut receipt = self
            .update(
                g,
                Change::Submit {
                    head: g.head.clone(),
                    digest,
                    changed,
                    report,
                },
            )
            .await?;
        receipt["instance"] = serde_json::json!(g.fence.instance);
        receipt["released"] = match if changed {
            Ok(false)
        } else {
            tree.release(repo, g).await
        } {
            Ok(released) => Value::Bool(released),
            Err(error) => {
                receipt["cleanup_error"] = serde_json::json!(error);
                Value::Bool(false)
            }
        };
        Ok(receipt)
    }

    async fn supervise(
        &self,
        instance: &container::Container,
        g: &Grant,
        end: Instant,
    ) -> Result<String> {
        if Instant::now() >= end {
            return Err("timeout");
        }
        timeout_at(end, self.update(g, Change::Heartbeat {}))
            .await
            .map_err(|_| "timeout")??;
        let (stop, mut cancel) = tokio::sync::oneshot::channel();
        let task = async {
            if Instant::now() >= end || cancel.try_recv().is_ok() {
                return Err("interrupted");
            }
            match g.capability.tool {
                Tool::Codex => codex::execute(self, instance, g, &mut cancel, end).await,
                Tool::Prettier => {
                    let target = format!(
                        "target.{}",
                        g.path.rsplit('.').next().ok_or("invalid_path")?
                    );
                    let flag = if g.capability.mode == Mode::Edit {
                        "--write"
                    } else {
                        "--check"
                    };
                    let mut child = instance.exec(&[
                        "prettier",
                        "--no-config",
                        "--no-editorconfig",
                        flag,
                        &target,
                    ])?;
                    let status = child.wait().await.map_err(|_| "executor_failed")?;
                    if status.success() {
                        Ok(format!("Prettier {flag}: completed"))
                    } else if status.code() == Some(1) && g.capability.mode == Mode::Review {
                        Ok("Prettier: formatting differences".into())
                    } else {
                        Err("executor_failed")
                    }
                }
            }
        };
        tokio::pin!(task);
        let monitor = async {
            loop {
                tokio::time::sleep(Duration::from_secs(6)).await;
                if let Err(error) = self.update(g, Change::Heartbeat {}).await {
                    return error;
                }
            }
        };
        let reason = tokio::select! {
            biased;
            _=tokio::time::sleep_until(end)=>"timeout",
            _=tokio::signal::ctrl_c()=>"interrupted",
            error=monitor=>error,
            result=&mut task=>return result,
        };
        let _ = stop.send(());
        if g.capability.tool == Tool::Codex {
            let _ = tokio::time::timeout(Duration::from_secs(2), task).await;
        }
        Err(reason)
    }
}
