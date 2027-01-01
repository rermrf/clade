//! One physical App Server and one empty ephemeral thread per reservation.
use super::*;
use clade_engine::device::context::agent::v2;
const BIN: &str =
    "/opt/tools/node_modules/@openai/codex-linux-x64/vendor/x86_64-unknown-linux-musl/bin/codex";
pub(crate) struct Turn {
    app: Server,
    bridge: Server,
    pub thread: String,
    pub turn: String,
}
fn process(container: &Container, cmd: &[&str]) -> Result<Server> {
    let mut args = vec![
        "env",
        "-i",
        "PATH=/usr/local/bin:/usr/bin:/bin",
        "CODEX_HOME=/tmp",
        "HOME=/tmp",
    ];
    args.extend_from_slice(cmd);
    let mut child = container.exec(&args)?;
    let input = BufReader::new(child.stdout.take().ok_or("stdio")?);
    Ok(Server {
        child,
        input,
        bytes: 0,
    })
}
fn isolated(r: &Value) -> Result<String> {
    let t = &r["thread"];
    if r["isolatedDynamicTools"] != true
        || t["ephemeral"] != true
        || t["environments"] != json!([])
        || t["turns"] != json!([])
        || t["cliVersion"] != "0.180.0"
        || r["instructionSources"] != json!([])
        || r["runtimeWorkspaceRoots"] != json!([])
        || r["modelProvider"] != "clade"
        || r["model"] != "clade-local"
        || r["cwd"] != "/work"
        || t["cwd"] != r["cwd"]
        || t["model"] != r["model"]
        || t["modelProvider"] != r["modelProvider"]
        || r["approvalPolicy"] != "never"
        || r["sandbox"] != json!({"type":"readOnly","networkAccess":false})
    {
        return Err("unsafe_thread");
    }
    Ok(v2::id(&t["id"])?.into())
}
fn event(v: &Value, thread: &str, turn: &str) -> Result<()> {
    let p = &v["params"];
    if v.get("id").is_some()
        || p.get("threadId").is_some_and(|s| s != thread)
        || p.get("turnId").is_some_and(|s| s != turn)
    {
        return Err("out_of_order");
    }
    match v["method"].as_str() {
        Some(
            "configWarning"
            | "warning"
            | "account/rateLimits/updated"
            | "thread/status/changed"
            | "thread/tokenUsage/updated",
        ) => Ok(()),
        Some("remoteControl/status/changed") if p["status"] == "disabled" => Ok(()),
        Some("thread/started") if p["thread"]["id"] == thread => Ok(()),
        Some("turn/started")
            if p["threadId"] == thread
                && p["turn"]["id"] == turn
                && p["turn"]["status"] == "inProgress" =>
        {
            Ok(())
        }
        Some("item/started" | "item/completed")
            if p["threadId"] == thread
                && p["turnId"] == turn
                && (p["item"]["type"] != "agentMessage"
                    || p["item"]["phase"] == "final_answer")
                && matches!(
                    p["item"]["type"].as_str(),
                    Some("agentMessage" | "userMessage")
                ) =>
        {
            Ok(())
        }
        Some("turn/completed")
            if p["threadId"] == thread
                && p["turn"]["id"] == turn
                && p["turn"]["status"] == "completed"
                && p["turn"].get("error") == Some(&Value::Null) =>
        {
            Ok(())
        }
        _ => Err("unexpected_codex_event"),
    }
}
impl Server {
    async fn strict_rpc(
        &mut self,
        id: u8,
        method: &str,
        params: Value,
        thread: &str,
    ) -> Result<Value> {
        self.write(json!({"id":id,"method":method,"params":params}))
            .await?;
        let mut waiting = Vec::new();
        loop {
            let mut v = self.raw_frame().await?;
            if v.get("id").is_some() {
                if v["id"] != id
                    || v.get("method").is_some()
                    || v.get("error").is_some()
                    || !v["result"].is_object()
                {
                    return Err("rpc_rejected");
                }
                let r = v["result"].take();
                for e in waiting {
                    event(
                        &e,
                        r["thread"]["id"].as_str().unwrap_or(thread),
                        r["turn"]["id"].as_str().unwrap_or(""),
                    )?;
                    if e["method"] == "turn/completed"
                        || e["params"]["item"]["type"] == "agentMessage"
                    {
                        return Err("out_of_order");
                    }
                }
                return Ok(r);
            }
            if waiting.len() >= 16 {
                return Err("frame_limit");
            }
            waiting.push(v)
        }
    }
}
impl Turn {
    pub async fn open(c: &Container) -> Result<Self> {
        let script = include_str!("relay.cjs").replace("\r\n", "\n");
        if v2::contract(false)["bridge"]
            != clade_engine::project::candidate::hash(script.as_bytes())
        {
            return Err("protocol_version");
        }
        let mut bridge = process(c, &["node", "-e", &script])?;
        let mut ready = String::new();
        (&mut bridge.input)
            .take(8)
            .read_line(&mut ready)
            .await
            .map_err(|_| "stdio")?;
        if ready != "ready\n" {
            return Err("proxy_unavailable");
        }
        let mut app = process(
            c,
            &[
                BIN,
                "app-server",
                "-c",
                "model_provider=\"clade\"",
                "-c",
                v2::CONFIG,
                "-c",
                "analytics.enabled=false",
                "-c",
                "feedback.enabled=false",
            ],
        )?;
        let info=app.strict_rpc(1,"initialize",json!({"clientInfo":{"name":"clade","version":"1"},"capabilities":{"experimentalApi":true}}),"").await?;
        if info["codexHome"] != "/tmp"
            || !info["userAgent"]
                .as_str()
                .is_some_and(|s| s.starts_with("clade/0.180.0 "))
        {
            return Err("protocol_version");
        }
        app.write(json!({"method":"initialized","params":{}}))
            .await?;
        let thread = isolated(
            &app.strict_rpc(2, "thread/start", v2::thread_params(), "")
                .await?,
        )?;
        Ok(Self {
            app,
            bridge,
            thread,
            turn: String::new(),
        })
    }
    pub async fn request(&mut self, wire: &str) -> Result<String> {
        let t=self.app.strict_rpc(3,"turn/start",json!({"threadId":self.thread,"input":[{"type":"text","text":wire}],"outputSchema":v2::schema()}),&self.thread).await?;
        if t["turn"]["status"] != "inProgress" || !t["turn"]["error"].is_null() {
            return Err("out_of_order");
        }
        self.turn = v2::id(&t["turn"]["id"])?.into();
        let mut line = String::new();
        (&mut self.bridge.input)
            .take(v2::INPUT as u64 + 2)
            .read_line(&mut line)
            .await
            .map_err(|_| "stdio")?;
        if line.pop() != Some('\n') {
            return Err("frame_limit");
        }
        v2::normalize(&line, &self.thread, &self.turn, wire)?;
        Ok(line)
    }
    pub async fn complete(
        &mut self,
        receipt: &Value,
        host_key: &[u8],
        permit: &str,
        wire: &str,
    ) -> Result<(String, String)> {
        v2::strict(receipt["text"].as_str().ok_or("invalid_receipt")?)?;
        self.bridge.write(receipt.clone()).await?;
        let mut done = Value::Null;
        let mut started = false;
        loop {
            let frame = self.app.raw_frame().await?;
            event(&frame, &self.thread, &self.turn)?;
            let p = &frame["params"];
            if p["item"]["type"] == "agentMessage" {
                let item = &p["item"];
                if item["phase"] != "final_answer"
                    || item["id"] != receipt["fact"]["item"]
                    || item["text"] != receipt["text"]
                    || !done.is_null()
                {
                    return Err("invalid_response");
                }
                match frame["method"].as_str() {
                    Some("item/started") if !started => started = true,
                    Some("item/completed") if started => done = item.clone(),
                    _ => return Err("invalid_response"),
                }
            }
            if frame["method"] == "turn/completed" {
                if done.is_null() || p["turn"]["items"] != json!([done]) {
                    return Err("invalid_response");
                }
                let item = v2::id(&done["id"])?;
                let tag = clade_engine::device::context::agent::tag(
                    host_key,
                    permit,
                    wire,
                    &v2::terminal(&receipt["fact"]),
                    0,
                )?;
                return Ok((item.into(), tag));
            }
        }
    }
    pub async fn interrupt(&mut self) {
        if !self.turn.is_empty() {
            let _=self.app.write(json!({"id":4,"method":"turn/interrupt","params":{"threadId":self.thread,"turnId":self.turn}})).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordinary_read_only_thread_is_not_an_isolation_ack() {
        let mut r = json!({"isolatedDynamicTools":true,"thread":{"ephemeral":true,"environments":[],"turns":[],"cliVersion":"0.180.0","cwd":"/work","id":"physical","model":"clade-local","modelProvider":"clade"},"modelProvider":"clade","model":"clade-local","instructionSources":[],"runtimeWorkspaceRoots":[],"cwd":"/work","approvalPolicy":"never","sandbox":{"type":"readOnly","networkAccess":false}});
        assert_eq!(isolated(&r).unwrap(), "physical");
        for (k, v) in [
            ("isolatedDynamicTools", json!(false)),
            ("cwd", json!("/tmp")),
            ("instructionSources", json!(["custom"])),
            ("model", json!("other")),
        ] {
            let mut wrong = r.clone();
            wrong[k] = v;
            assert!(isolated(&wrong).is_err());
        }
        r.as_object_mut().unwrap().remove("isolatedDynamicTools");
        assert!(isolated(&r).is_err());
    }
    #[test]
    fn reject_reverse_requests_tools_cross_turns_and_ambiguous_completion() {
        let check = |e| event(&e, "t", "u");
        let mut item = json!({"method":"item/completed","params":{"threadId":"t","turnId":"u","item":{"type":"agentMessage","phase":"final_answer"}}});
        assert!(check(item.clone()).is_ok());
        for ptr in [
            "/params/threadId",
            "/params/turnId",
            "/params/item/type",
            "/params/item/phase",
        ] {
            let mut wrong = item.clone();
            *wrong.pointer_mut(ptr).unwrap() = json!("commentary");
            assert!(check(wrong).is_err());
        }
        item["id"] = json!(17);
        assert!(check(item).is_err());
        assert!(check(json!({"id":5,"method":"item/tool/call","params":{}})).is_err());
        for status in ["interrupted", "failed", "partial", "unknown"] {
            assert!(check(json!({"method":"turn/completed","params":{"threadId":"t","turn":{"id":"u","status":status,"error":null}}})).is_err());
        }
    }
}
