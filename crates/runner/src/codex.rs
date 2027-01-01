//! Pinned App Server stdio subset. A transport error never retries turn/start.
use super::{Client, Result, container::Container};
use clade_engine::device::{Change, Grant, Mode};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdout},
};

pub(crate) mod isolated;
struct Server {
    child: Child,
    input: BufReader<ChildStdout>,
    bytes: usize,
}

fn deny(frame: &Value) -> Value {
    let id = &frame["id"];
    match frame["method"].as_str() {
        Some("item/commandExecution/requestApproval" | "item/fileChange/requestApproval") => {
            json!({"id":id,"result":{"decision":"decline"}})
        }
        Some("item/permissions/requestApproval") => {
            json!({"id":id,"result":{"permissions":{},"scope":"turn"}})
        }
        _ => json!({"id":id,"error":{"code":-32601,"message":"Unsupported server request"}}),
    }
}

impl Server {
    async fn open(instance: &Container) -> Result<Self> {
        let mut child=instance.exec(&["codex","app-server","-c","model_provider=\"clade\"","-c",
            "model_providers.clade={name=\"Clade\",base_url=\"http://model:8080/v1\",wire_api=\"responses\",requires_openai_auth=false,request_max_retries=0,stream_max_retries=0}"])?;
        let input = BufReader::new(child.stdout.take().ok_or("stdio")?);
        let mut server = Self {
            child,
            input,
            bytes: 0,
        };
        let info = server
            .rpc(
                1,
                "initialize",
                json!({"clientInfo":{"name":"clade","version":"0.1.0"}}),
            )
            .await?;
        if !info["userAgent"]
            .as_str()
            .is_some_and(|s| s.starts_with("clade/0.180.0 "))
            || info["codexHome"] != "/state"
        {
            return Err("protocol_version");
        }
        server
            .write(json!({"method":"initialized","params":{}}))
            .await?;
        Ok(server)
    }

    async fn write(&mut self, msg: Value) -> Result<()> {
        let mut line = serde_json::to_vec(&msg).map_err(|_| "protocol")?;
        line.push(b'\n');
        self.child
            .stdin
            .as_mut()
            .ok_or("stdio")?
            .write_all(&line)
            .await
            .map_err(|_| "disconnected")
    }

    async fn raw_frame(&mut self) -> Result<Value> {
        let mut line = vec![];
        let n = (&mut self.input)
            .take(524289)
            .read_until(b'\n', &mut line)
            .await
            .map_err(|_| "disconnected")?;
        self.bytes += n;
        if n == 0 {
            return Err("disconnected");
        }
        if n > 524288 || self.bytes > 8 * 1024 * 1024 || !line.ends_with(b"\n") {
            return Err("frame_limit");
        }
        let v: Value = serde_json::from_slice(&line).map_err(|_| "protocol")?;
        if !v.is_object() {
            return Err("protocol");
        }
        Ok(v)
    }
    async fn frame(&mut self) -> Result<Value> {
        loop {
            let v = self.raw_frame().await?;
            if v.get("method").is_some() && v.get("id").is_some() {
                self.write(deny(&v)).await?;
                continue;
            }
            return Ok(v);
        }
    }

    async fn rpc(&mut self, id: u32, method: &str, params: Value) -> Result<Value> {
        self.write(json!({"id":id,"method":method,"params":params}))
            .await?;
        loop {
            let mut v = self.frame().await?;
            if v.get("id").is_some() {
                if v["id"] != id || !v["result"].is_object() {
                    return Err("rpc_rejected");
                }
                return Ok(v["result"].take());
            }
            if v["method"] == "turn/completed" {
                return Err("out_of_order");
            }
        }
    }

    async fn thread(&mut self, g: &Grant, resume: Option<&str>) -> Result<String> {
        let review = g.capability.mode == Mode::Review;
        let mut params = json!({"model":g.capability.model,"modelProvider":"clade","cwd":"/work","approvalPolicy":"never",
            "sandbox":if review{"read-only"}else{"workspace-write"}});
        if let Some(id) = resume {
            params["threadId"] = json!(id);
        }
        let opened = self
            .rpc(
                2,
                if resume.is_some() {
                    "thread/resume"
                } else {
                    "thread/start"
                },
                params,
            )
            .await?;
        let thread = opened["thread"]["id"].as_str().ok_or("protocol")?;
        if resume.is_some_and(|id| id != thread)
            || opened["cwd"] != "/work"
            || opened["approvalPolicy"] != "never"
            || opened["modelProvider"] != "clade"
            || opened["model"] != g.capability.model.as_str()
            || opened["sandbox"]["type"] != if review { "readOnly" } else { "workspaceWrite" }
        {
            return Err("unsafe_thread");
        }
        Ok(thread.into())
    }

    async fn complete(
        &mut self,
        client: &Client,
        g: &Grant,
        thread: &str,
        turn: &str,
    ) -> Result<String> {
        let mut last = None;
        let mut items = 0;
        loop {
            let frame = self.frame().await?;
            let p = &frame["params"];
            if p["threadId"] != thread {
                continue;
            }
            match frame["method"].as_str() {
                Some("item/completed") if p["turnId"] == turn => {
                    let item = &p["item"];
                    items += 1;
                    if items > 128 {
                        return Err("item_budget");
                    }
                    let id = item["id"]
                        .as_str()
                        .ok_or("protocol")?
                        .to_owned()
                        .try_into()?;
                    client.update(g, Change::Progress { item: id }).await?;
                    if item["type"] == "agentMessage" {
                        last = item["text"].as_str().map(str::to_owned);
                    }
                }
                Some("turn/completed") if p["turn"]["id"] == turn => {
                    if p["turn"]["status"] != "completed" || !p["turn"]["error"].is_null() {
                        return Err("turn_failed");
                    }
                    return last.ok_or("missing_result");
                }
                _ => {}
            }
        }
    }
}

pub async fn execute(
    client: &Client,
    instance: &Container,
    g: &Grant,
    cancel: &mut tokio::sync::oneshot::Receiver<()>,
    end: tokio::time::Instant,
) -> Result<String> {
    let mut server = Server::open(instance).await?;
    if cancel.try_recv().is_ok() {
        return Err("interrupted");
    }
    let thread = server.thread(g, None).await?;
    client
        .update(
            g,
            Change::Thread {
                thread: thread.clone().try_into()?,
            },
        )
        .await?;
    let action = if g.capability.mode == Mode::Review {
        "Read-only review; do not write any files."
    } else {
        "Edit only the supplied target file."
    };
    let prompt = format!(
        "{action} Return a short public report, no secrets. The sole target.* in /work is {}.\n{}",
        g.path, g.instruction
    );
    if cancel.try_recv().is_ok() {
        return Err("interrupted");
    }
    let result = server
        .rpc(
            3,
            "turn/start",
            clade_engine::device::context::turn_params(&thread, &prompt),
        )
        .await?;
    let turn = result["turn"]["id"].as_str().ok_or("protocol")?;
    client
        .update(
            g,
            Change::Turn {
                turn: turn.to_owned().try_into()?,
            },
        )
        .await?;
    let output = tokio::select! {
        biased;
        _=&mut *cancel=>{
            let _=server.write(json!({"id":4,"method":"turn/interrupt","params":{"threadId":thread,"turnId":turn}})).await;
            return Err("interrupted");
        }
        result=server.complete(client,g,&thread,turn)=>result,
    };
    if !matches!(output, Err("disconnected")) {
        return output;
    }
    // Same isolated instance, same thread and turn only. No new inference.
    guarded_recovery(cancel, end, async {
        let live = client.update(g, Change::Recover {}).await?;
        if live["details"]["thread"] != thread || live["details"]["turn"] != turn {
            return Err("outcome_unknown");
        }
        if tokio::time::Instant::now() >= end {
            return Err("timeout");
        }
        restore(instance, g, &thread, turn).await
    })
    .await
}

async fn guarded_recovery(
    cancel: &mut tokio::sync::oneshot::Receiver<()>,
    end: tokio::time::Instant,
    work: impl Future<Output = Result<String>>,
) -> Result<String> {
    if tokio::time::Instant::now() >= end {
        return Err("timeout");
    }
    tokio::select! {
        biased;
        _=cancel=>Err("interrupted"),
        _=tokio::time::sleep_until(end)=>Err("timeout"),
        result=work=>result,
    }
}

async fn restore(instance: &Container, g: &Grant, thread: &str, turn: &str) -> Result<String> {
    let mut restored = Server::open(instance).await?;
    restored.thread(g, Some(thread)).await?;
    let read = restored
        .rpc(
            4,
            "thread/read",
            json!({"threadId":thread,"includeTurns":true}),
        )
        .await?;
    recovered_report(&read, thread, turn)
}

fn recovered_report(read: &Value, thread: &str, turn: &str) -> Result<String> {
    if read["thread"]["id"] != thread {
        return Err("outcome_unknown");
    }
    let turns = read["thread"]["turns"]
        .as_array()
        .ok_or("outcome_unknown")?;
    let last = turns
        .last()
        .filter(|t| t["id"] == turn && t["status"] == "completed" && t["error"].is_null())
        .ok_or("outcome_unknown")?;
    last["items"]
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .rev()
                .find(|item| item["type"] == "agentMessage")
        })
        .and_then(|item| item["text"].as_str())
        .map(str::to_owned)
        .ok_or("outcome_unknown")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn cancelled_recovery_does_not_launch_a_new_server() {
        let (stop, mut cancel) = tokio::sync::oneshot::channel();
        let (ack, pending) = tokio::sync::oneshot::channel();
        let live = async {
            pending.await.unwrap();
            panic!("late recovery started")
        };
        let end = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        let guarded = guarded_recovery(&mut cancel, end, live);
        let (_, result) = tokio::join!(
            async {
                tokio::task::yield_now().await;
                stop.send(()).unwrap();
                ack.send(()).unwrap();
            },
            guarded
        );
        assert_eq!(result, Err("interrupted"));
    }
    #[test]
    fn wrong_thread_or_turn_is_not_a_receipt() {
        let read = json!({"thread":{"id":"T2","turns":[{"id":"turn","status":"completed","items":[{"type":"agentMessage","text":"ok"}]}]}});
        assert_eq!(
            recovered_report(&read, "T1", "turn"),
            Err("outcome_unknown")
        );
        assert_eq!(
            recovered_report(&read, "T2", "other"),
            Err("outcome_unknown")
        );
    }
    #[tokio::test]
    #[ignore = "requires Compose fixture model"]
    async fn reconnect_reads_the_exact_persisted_turn() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("target.json");
        std::fs::write(&file, "{}").unwrap();
        let tree = crate::worktree::Tree {
            dir: root.path().into(),
            file,
            before: String::new(),
        };
        let host = std::env::var("CLADE_DOCKER_ENDPOINT").unwrap();
        let network = std::env::var("CLADE_MODEL_NETWORK").unwrap();
        let grant:Grant=serde_json::from_value(json!({
            "capability":{"repository":"sample","pool":"A","tool":"codex","mode":"review","model":"clade-local","platform":"linux-amd64"},
            "fence":{"instance":"restore","epoch":1,"run":"test"},"head":"h","base":"b","path":"target.json","instruction":"test","remaining_ms":60000
        })).unwrap();
        let instance = Container::launch(&tree, &grant, &host, Some(&network))
            .await
            .unwrap();
        let check = async {
            let mut connection = Server::open(&instance).await?;
            let thread = connection.thread(&grant, None).await?;
            let reply = connection
                .rpc(
                    3,
                    "turn/start",
                    json!({"threadId":thread,"input":[{"type":"text","text":"Review sample."}]}),
                )
                .await?;
            let turn = reply["turn"]["id"].as_str().ok_or("missing_turn")?;
            loop {
                let frame = connection.frame().await?;
                if frame["method"] == "turn/completed" {
                    break;
                }
            }
            drop(connection.child.stdin.take());
            connection.child.wait().await.map_err(|_| "wait_failed")?;
            restore(&instance, &grant, &thread, turn).await
        };
        let result = tokio::time::timeout(std::time::Duration::from_secs(30), check).await;
        instance.close().await.unwrap();
        assert_eq!(
            result.unwrap().unwrap(),
            "Fixture review: inspect the selected file."
        );
    }
    #[test]
    fn requests_never_grant_privileges() {
        for id in [1, 2] {
            let v = deny(
                &json!({"id":id,"method":"item/fileChange/requestApproval","params":{"itemId":"same"}}),
            );
            assert_eq!(v, json!({"id":id,"result":{"decision":"decline"}}));
        }
        assert!(deny(&json!({"id":3,"method":"unknown"}))["error"].is_object());
    }
}
