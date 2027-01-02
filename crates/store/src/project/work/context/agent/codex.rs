//! Controller-owned single dispatch to a local authenticated gateway. Only
//! independently authorized, purpose-specific permits may reach the live gateway.
use super::*;
use clade_engine::device::context::agent::{Response, v2};
pub(in crate::project::work::context) fn enabled(scope: &Value) -> bool {
    scope["model_permit"]["adapter"] == v2::PROTOCOL
}
pub(super) fn probe(scope: &Value, origin: &Value) -> Value {
    if enabled(scope) {
        v2::probe(origin, &v2::experiment::profile(&scope["model_permit"]))
    } else {
        agent::probe(origin, scope["model_permit"]["admission_only"] == true)
    }
}
// Coordinates and codes are released only for model-created files or
// complete preimages previously consumed on this exact draft chain. A
// partial read never authorizes reporting errors from an unseen suffix.
pub(super) fn known_files(state: &Value, issued: &Value, base: &[File], files: &[Upload]) -> Value {
    let known = files
        .iter()
        .filter(|file| {
            let path = &file.path;
            let Some(original) = base.iter().find(|f| f.path == *path) else {
                return true;
            };
            if state["known_files"]
                .as_array()
                .is_some_and(|paths| paths.iter().any(|p| p == path))
            {
                return true;
            }
            let current = state["files"]
                .as_array()
                .and_then(|prior| prior.iter().find(|p| p["path"] == *path));
            let (digest, len) = current.map_or_else(
                || {
                    (
                        json!(hash(original.text.as_bytes())),
                        json!(original.text.len()),
                    )
                },
                |f| (f["sha256"].clone(), f["bytes"].clone()),
            );
            issued.as_array().is_some_and(|references| {
                references.iter().any(|r| {
                    r["path"] == *path
                        && r["before"] == digest
                        && r["range"] == json!([0, len])
                        && r["slice"] == digest
                })
            })
        })
        .map(|file| &file.path)
        .collect::<Vec<_>>();
    json!(known)
}
fn grant_part(
    frame: &mut Value,
    path: &str,
    before: Option<String>,
    offset: usize,
    text: &str,
) -> Result<()> {
    let before = before.unwrap_or_else(|| "absent".into());
    let range = [offset, offset + text.len()];
    let slice = hash(text.as_bytes());
    let reference = proof(
        "codex_slice",
        &(
            &frame["draft"],
            &frame["seq"],
            &frame["call_id"],
            path,
            &before,
            range,
            &slice,
        ),
    )?;
    frame["issued"].as_array_mut().ok_or(Error::CorruptData)?.push(json!({"path":path,"range":range,"slice":slice,"before":before,"reference":&reference[..24]}));
    Ok(())
}
pub(super) fn fill(
    payload: &mut Value,
    scope: &Value,
    state: &Value,
    files: &[File],
    inputs: &[Part],
    usage: &mut Usage,
) -> Result<()> {
    let profile = &v2::experiment::profile(&scope["model_permit"]);
    payload["protocol"] = json!(v2::PROTOCOL);
    payload["instructions"] = json!(v2::DEV);
    payload["goal"] = profile["task"].clone();
    payload["seq"] = state["seq"].clone();
    payload["files"] = state["files"].clone();
    payload["writes"] = scope["editor"]["writes"].clone();
    payload["issued"] = json!([]);
    let mut available: Vec<Value> = decode(scope["optional"].clone())?;
    let pivot = available.len();
    for file in files {
        available.push(json!({"source":{"kind":"draft","path":file.path,"draft_ref":state["draft"]},"sha256":hash(file.text.as_bytes()),"byte_range":[0,file.text.len()]}));
    }
    for rule in scope["editor"]["writes"]
        .as_array()
        .ok_or(Error::CorruptData)?
    {
        let p = key(&rule["path"])?;
        if files.iter().any(|f| f.path == p) {
            continue;
        }
        if let Some(base) = available
            .iter()
            .find(|a| a["source"]["kind"] == "code" && a["source"]["path"] == p)
        {
            for part in inputs
                .iter()
                .filter(|part| part.reference["source"] == base["source"])
            {
                grant_part(
                    payload,
                    p,
                    Some(key(&base["sha256"])?.into()),
                    decode(part.reference["byte_range"][0].clone())?,
                    &part.text,
                )?;
            }
        } else if rule["ops"]
            .as_array()
            .is_some_and(|ops| ops.iter().any(|op| op == "add"))
        {
            grant_part(payload, p, None, 0, "")?;
        }
    }
    let mut selected = vec![];
    if state["phase"] == "read" {
        for piece in decode::<Vec<Piece>>(state["draft_ranges"].clone())? {
            let file = files
                .get(
                    piece
                        .index
                        .checked_sub(pivot)
                        .ok_or_else(|| invalid("source_denied"))?,
                )
                .ok_or_else(|| invalid("source_denied"))?;
            let start = piece.offset;
            let mut end = start.saturating_add(piece.limit).min(file.text.len());
            while end > start && !file.text.is_char_boundary(end) {
                end -= 1
            }
            let text = file
                .text
                .get(start..end)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| invalid("invalid_range"))?;
            grant_part(
                payload,
                &file.path,
                Some(hash(file.text.as_bytes())),
                start,
                text,
            )?;
            selected.push(json!({"index":piece.index,"offset":start,"text":text}));
            usage.reads += 1;
            usage.actions += 1;
            usage.bytes += text.len();
        }
    }
    payload["available"] = json!(available);
    payload["selected"] = json!(selected);
    payload["remaining"] = json!({"turns":8u8.saturating_sub(usage.turns+1),"tests":3usize.saturating_sub(usage.tests),"output_bytes":v2::OUTPUT});
    Ok(())
}
mod delivery;
mod experiment;
pub(super) fn approval(
    allowed: &Value,
    scope: &Value,
    grant: &str,
    scope_digest: &Value,
) -> Result<bool> {
    let permit = &scope["model_permit"];
    let expected = json!({"permit":permit,"scope_digest":scope_digest,"development":grant});
    if !v2::experiment::metered(permit) {
        return Ok(*allowed == expected);
    }
    experiment::approvals(allowed, expected, key(&scope["model_policy_ref"])?)
}
fn secret(permit: &str, expected: &Value) -> Result<Vec<u8>> {
    ensure(sha256(permit), "invalid_receipt")?;
    let root = std::env::var_os("CLADE_MODEL_PERMITS").ok_or(Error::Configuration)?;
    let path = std::path::Path::new(&root).join(format!("proxy-{permit}.key"));
    let meta = path
        .symlink_metadata()
        .map_err(|_| invalid("model_capability_denied"))?;
    ensure(
        meta.is_file() && (32..=128).contains(&meta.len()),
        "model_capability_denied",
    )?;
    let bytes = std::fs::read(path).map_err(|_| invalid("model_capability_denied"))?;
    ensure(hash(&bytes) == *expected, "model_capability_denied")?;
    Ok(bytes)
}
pub(super) fn authorized(scope: &Value) -> Result<()> {
    if enabled(scope) {
        let p = &scope["model_permit"];
        if v2::experiment::metered(p) {
            let x = v2::experiment::Policy::parse(p).map_err(invalid)?;
            ensure(
                x.source != "real"
                    || (!cfg!(any(feature = "simulation", feature = "delivery-lab"))
                        && std::env::var(if x.purpose == "delivery" {
                            "CLADE_DELIVERY_MODEL_ENABLE"
                        } else {
                            "CLADE_A6_ENABLE"
                        })
                        .ok()
                        .as_deref()
                            == scope["model_policy_ref"].as_str()),
                "model_capability_denied",
            )?;
            secret(
                key(&scope["model_policy_ref"])?,
                &v2::experiment::binding(p)["proxy_key"],
            )?;
            return Ok(());
        }
        ensure(
            p["offline"]["profile"] == v2::contract(p["offline"]["profile"]["handoff"] == true)
                && p["origin"] == "fixture"
                && p["outbound"] == false,
            "model_capability_denied",
        )?;
        secret(key(&scope["model_policy_ref"])?, &p["offline"]["proxy_key"])?;
    }
    Ok(())
}
pub(in crate::project::work::context) fn time_floor(
    scope: &Value,
    calls: usize,
    tests: usize,
) -> Result<u64> {
    let step: u64 = decode(scope["context_budget"]["processor"]["step_ms"].clone())?;
    // Leave a clean verification step and ten seconds for release and cleanup.
    let recipe: clade_engine::project::processor::Recipe =
        decode(scope["editor"]["toolchain"]["processors"]["test"]["recipe"].clone())?;
    let check = u64::from(recipe.timeout(&decode(scope["context_budget"]["processor"].clone())?));
    // Protected pair: two compiler windows (H and the frozen tester),
    // 12 x 10s product cases, legacy CLI 30s, setup and transfer 120s.
    // No change to the model, device or compiler limits.
    let inspection = if scope.get("inspection_package").is_some() {
        450_000
    } else {
        0
    };
    Ok(step * calls as u64 + check * (tests + 1) as u64 + 10_000 + inspection)
}
pub(super) fn capacity(scope: &Value, parts: &[Part], reserve: &mut Usage) -> Result<()> {
    let limits = &scope["context_budget"];
    let profile = &v2::experiment::profile(&scope["model_permit"]);
    let mut edits = decode::<usize>(profile["edits"].clone())?;
    if v2::experiment::metered(&scope["model_permit"]) && reserve.turns > 0 {
        edits = edits.saturating_sub(reserve.tests);
        ensure(edits >= 2, "context_overflow")?;
    }
    let n = v2::rounds(
        decode(profile["reads"].clone())?,
        edits,
        decode(profile["pages"].clone())?,
        8usize.saturating_sub(usize::from(reserve.turns)),
    )
    .map_err(invalid)?;
    let mut frame = frame(scope, parts);
    frame["writes"] = scope["editor"]["writes"].clone();
    frame["goal"] = profile["task"].clone();
    // Reserve escaped instructions, metadata, manifest, three small issued
    // slices and the single-page review in this frozen micro-repository.
    let size = json!(frame.to_string()).to_string().len() + v2::schema().to_string().len() + 12288;
    ensure(
        time_floor(scope, n, edits)? <= decode::<u64>(scope["budget"]["seconds"].clone())? * 1000
            && size <= v2::INPUT
            && decode::<usize>(limits["window"].clone())? >= v2::INPUT
            && decode::<usize>(limits["processor"]["output"].clone())? >= v2::OUTPUT
            && limits["processor"]["tests"] == 3,
        "context_overflow",
    )?;
    reserve.turns += n as u8;
    reserve.tests += edits;
    reserve.actions += n * 2 + 12;
    reserve.reads += 6;
    reserve.tokens += n * v2::INPUT;
    reserve.bytes += n * v2::INPUT;
    reserve.output_reserved += n * decode::<usize>(limits["processor"]["output"].clone())?;
    Ok(())
}
impl Context<'_, '_> {
    pub(in crate::project::work::context) fn observe_codex(
        &mut self,
        device: &SourceId,
        summary: &Value,
    ) -> Result<()> {
        let ws = self.workspace.as_str();
        let grant = key(&summary["development"])?;
        let epoch = decode::<i64>(summary["fence"]["epoch"].clone())?;
        let call = key(&summary["call_id"])?;
        let mark:Value=self.tx.query_one("SELECT result FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND result->>'kind'='codex_sent' AND result->>'call_id'=$4",&[&ws,&grant,&epoch,&call])?.get(0);
        let receipt = &summary["parts"][0]["receipt"];
        let fact = verify(&mark, receipt)?;
        let event = json!({"kind":"codex_observed","schema":"clade.device.v3","development":grant,"usage":self.reader_usage(grant)?,
            "call_id":call,"fence":mark["fence"],"fact":fact,"tag":receipt["tag"],"dispatch":proof("codex_sent",&mark)?,"observed_ms":self.now()?});
        let id = format!("codex-observed:{call}");
        self.tx.execute("INSERT INTO clade.context_requests(workspace,device,request,fingerprint,digest,epoch,result) VALUES($1,$2,$3,$4,$5,$6,$7)",&[&ws,&device.as_str(),&id,&hash(id.as_bytes()),&grant,&epoch,&event])?;
        Ok(())
    }
    /// Only after the original fence is irrevocably closed. Local provider
    /// exports are read-only and have no power to initiate another POST.
    pub(super) fn reconcile_codex(
        &mut self,
        pending: &Value,
        device: &str,
        epoch: i64,
    ) -> Result<()> {
        let ws = self.workspace.as_str();
        let grant = key(&pending["development"])?;
        let call = key(&pending["call_id"])?;
        let now = sql_number(self.now()?)?;
        if self.tx.query_opt("SELECT FROM clade.work_attempts WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND status='leased' AND deadline>$4 AND expires>$4",&[&ws,&grant,&epoch,&now])?.is_some(){
            return Ok(())
        }
        let marker=self.tx.query_opt("SELECT result FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND result->>'kind'='codex_sent' AND result->>'call_id'=$4",&[&ws,&grant,&epoch,&call])?;
        let termination = if let Some(mark) = marker {
            let mark: Value = mark.get(0);
            let digest = key(&mark["body_sha256"])?;
            ensure(
                sha256(digest)
                    && mark["permit"] == pending["permit"]
                    && mark["wire_sha256"] == pending["wire_sha256"],
                "invalid_receipt",
            )?;
            let cert:Value=if let Some(r)=self.tx.query_opt("SELECT result FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND result->>'kind'='codex_observed' AND result->>'call_id'=$4",&[&ws,&grant,&epoch,&call])?{r.get(0)}else{
            let root = std::env::var_os("CLADE_MODEL_PERMITS").ok_or(Error::Configuration)?;
            let path = std::path::Path::new(&root).join(format!("observed-{digest}.json"));
            let Ok(meta) = path.symlink_metadata() else {
                return Ok(());
            };
            ensure(meta.is_file() && meta.len() < 4096, "invalid_receipt")?;
            let cert: Value = serde_json::from_slice(
                &std::fs::read(path).map_err(|_| invalid("invalid_receipt"))?,
            )
            .map_err(|_| invalid("invalid_receipt"))?;
            cert};
            if mark["experiment"].is_object() && cert["fact"]["status"] == "not_sent" {
                let fact = json!({"status":"not_sent","call_id":call,"body_sha256":digest,"binding":hash(experiment::binding(&mark).to_string().as_bytes()),"output_bytes":0});
                ensure(cert["fact"] == fact, "invalid_receipt")?;
                let permit = key(&mark["permit"])?;
                agent::verify(
                    &secret(permit, &mark["proxy_key"])?,
                    permit,
                    digest,
                    &fact,
                    0,
                    key(&cert["tag"])?,
                )
                .map_err(invalid)?;
                json!({"status":"not_sent","fact":fact,"tag":cert["tag"]})
            } else {
                validate_fact(&mark, &cert)?;
                json!({"status":"completed_discarded","fact":cert["fact"],"tag":cert["tag"]})
            }
        } else {
            // Same workspace lock as Dispatch, and no live attempt remains.
            json!({"status":"not_sent","wire_sha256":pending["wire_sha256"]})
        };
        let id = format!("codex-closed:{}", key(&pending["wire_sha256"])?);
        let event = json!({"kind":"agent_aborted","schema":"clade.device.v3","development":grant,"usage":self.reader_usage(grant)?,
            "call_id":call,"thread":pending["thread"],"fence":pending["fence"],"termination":termination});
        self.tx.execute("INSERT INTO clade.context_requests(workspace,device,request,fingerprint,digest,epoch,result) VALUES($1,$2,$3,$4,$5,$6,$7)",&[&ws,&device,&id,&hash(id.as_bytes()),&grant,&epoch,&event])?;
        Ok(())
    }
    pub(super) fn codex_dispatch(
        &mut self,
        l: &Lease,
        pending: &Value,
        step: &Step,
        usage: &mut Usage,
        parts: &mut Vec<Part>,
    ) -> Result<Value> {
        let Step::Dispatch {
            call_id,
            process,
            thread,
            turn,
            raw,
        } = step
        else {
            return refuse("invalid_transition");
        };
        let permit = &l.scope()["model_permit"];
        let p = v2::experiment::binding(permit);
        ensure(raw.len() <= v2::INPUT, "context_overflow")?;
        ensure(
            serde_json::from_str::<Value>(raw)
                .is_ok_and(|v| v["input"][2]["content"][0]["text"].is_string()),
            "unsafe_request",
        )?;
        let wire =
            serde_json::from_str::<Value>(raw).map_err(|_| invalid("unsafe_request"))?["input"][2]
                ["content"][0]["text"]
                .clone();
        let wire = key(&wire)?;
        ensure(
            pending["call_id"] == call_id.as_str()
                && pending["wire_sha256"] == hash(wire.as_bytes())
                && sha256(process)
                && [thread, turn].iter().all(|s| v2::id(&json!(s)).is_ok())
                && pending["thread"] != *thread,
            "invalid_request",
        )?;
        ensure(self.tx.query_opt("SELECT FROM clade.context_requests WHERE workspace=$1 AND result->>'kind'='codex_sent' AND (result->>'call_id'=$2 OR result->>'physical_thread'=$3 OR result->>'process'=$4 OR result->>'physical_turn'=$5) LIMIT 1",&[&self.workspace.as_str(),&call_id.as_str(),thread,process,turn])?.is_none(),"call_conflict")?;
        let body = v2::normalize(raw, thread, turn, wire).map_err(invalid)?;
        let mut binding = None;
        let body = if v2::experiment::metered(permit) {
            let x = v2::experiment::Policy::parse(permit).map_err(invalid)?;
            binding = Some(
                json!({"policy":x,"scope":l.bundle["scope_digest"],"thread":pending["thread"],"draft":pending["draft"],"previous":pending["previous"],"round":pending["round"],"reservation":pending["reserved"],"parts":proof(if x.purpose=="delivery"{"delivery_parts"}else{"experiment_parts"},&pending["inputs"])?}),
            );
            x.request(&body).map_err(invalid)?
        } else {
            body
        };
        let digest = hash(body.as_bytes());
        let now = self.now()?;
        let deadline = decode::<u64>(pending["requested_ms"].clone())?
            + decode::<u64>(l.scope()["context_budget"]["processor"]["step_ms"].clone())?;
        let deadline = deadline
            .min(decode(l.scope()["model_permit"]["expires_ms"].clone())?)
            .min(l.deadline as u64);
        ensure(now < deadline, "model_timeout")?;
        usage.actions += 1;
        let extra = body.len().saturating_sub(wire.len());
        usage.tokens += extra;
        usage.bytes += extra;
        parts.push(Part {
            reference: json!({"provider":digest}),
            text: body.clone(),
        });
        let mut event = json!({"kind":"codex_sent","call_id":call_id,"process":process,"physical_thread":thread,"physical_turn":turn,
          "rpc":[1,2,3],"permit":pending["permit"],"port":p["port"],"proxy_key":p["proxy_key"],
          "raw_sha256":hash(raw.as_bytes()),"body_sha256":digest,"wire_sha256":pending["wire_sha256"],
          "input_bytes":body.len(),"reserved_output":v2::OUTPUT,"marked_ms":now,"stop_ms":deadline});
        if let Some(binding) = binding {
            event["experiment"] = binding;
        }
        Ok(event)
    }
    pub(super) fn complete(
        &mut self,
        l: &Lease,
        pending: &Value,
        step: &Step,
        suite: &Suite,
    ) -> Result<(Response, usize, String, Value)> {
        let Step::Complete {
            call_id,
            wire,
            files,
            receipt,
            item,
            terminal,
        } = step
        else {
            return refuse("invalid_transition");
        };
        let mark = self.latest(l, "codex_sent")?;
        if mark["experiment"].is_object() {
            ensure(
                self.now()? < decode(mark["stop_ms"].clone())?,
                "model_timeout",
            )?;
        }
        ensure(
            mark["call_id"] == call_id.as_str()
                && pending["call_id"] == call_id.as_str()
                && pending["wire_sha256"] == hash(wire.as_bytes())
                && mark["wire_sha256"] == pending["wire_sha256"]
                && pending["edits"]
                    == digest(
                        "edits",
                        &Edits {
                            test: suite.test.id.clone(),
                            edits: files.clone(),
                        },
                    )
                    .map_err(invalid)?,
            "invalid_receipt",
        )?;
        let fact = verify(&mark, receipt)?;
        let response = key(&receipt["text"])?;
        let observed = self.latest(l, "codex_observed")?;
        ensure(
            fact["item"] == *item && observed["fact"] == fact && observed["tag"] == receipt["tag"],
            "invalid_receipt",
        )?;
        let secret = std::env::var("CLADE_MODEL_RECEIPT_KEY")
            .map_err(|_| invalid("model_capability_denied"))?;
        agent::verify(
            secret.as_bytes(),
            key(&mark["permit"])?,
            key(&mark["wire_sha256"])?,
            &v2::terminal(&fact),
            0,
            terminal,
        )
        .map_err(invalid)?;
        let frame: Value = serde_json::from_str(wire).map_err(|_| invalid("invalid_request"))?;
        let result = v2::translate(
            response,
            &frame,
            &self.baseline_for(l)?.files,
            files,
            suite.test.id.clone(),
        )
        .map_err(invalid)?;
        let turn = decode(mark["physical_turn"].clone())?;
        let r = Response {
            thread: decode(pending["thread"].clone())?,
            draft: key(&pending["draft"])?.into(),
            call_id: call_id.clone(),
            turn,
            result,
        };
        Ok((r, response.len(), key(&receipt["tag"])?.into(), fact))
    }
}
fn verify(mark: &Value, receipt: &Value) -> Result<Value> {
    ensure(
        receipt.as_object().is_some_and(|o| o.len() == 3)
            && receipt["text"].is_string()
            && receipt["tag"].is_string(),
        "invalid_receipt",
    )?;
    let text = key(&receipt["text"])?;
    ensure(
        receipt["fact"]["reply_sha256"] == hash(text.as_bytes())
            && receipt["fact"]["output_bytes"] == text.len(),
        "invalid_receipt",
    )?;
    ensure(receipt["fact"]["status"] == "completed", "invalid_receipt")?;
    validate_fact(mark, receipt)
}
fn validate_fact(mark: &Value, receipt: &Value) -> Result<Value> {
    let fact = &receipt["fact"];
    let output = decode::<usize>(fact["output_bytes"].clone())?;
    let call = key(&mark["call_id"])?;
    if mark["experiment"].is_object() {
        return experiment::validate(mark, receipt, output);
    }
    ensure(
        output <= v2::OUTPUT
            && fact["reply_sha256"].as_str().is_some_and(sha256)
            && *fact
                == json!({"call_id":call,"request":format!("req_{call}"),"response":format!("resp_{call}"),"item":format!("msg_{call}"),
       "body_sha256":mark["body_sha256"],"reply_sha256":fact["reply_sha256"],"input_bytes":mark["input_bytes"],"output_bytes":output,
       "physical_thread":mark["physical_thread"],"physical_turn":mark["physical_turn"],"process":mark["process"],
       "source":"synthetic","status":"completed","fee_micros":0,"meter":"offline-bytes/v2"}),
        "invalid_receipt",
    )?;
    let policy = key(&mark["permit"])?;
    agent::verify(
        &secret(policy, &mark["proxy_key"])?,
        policy,
        key(&mark["body_sha256"])?,
        fact,
        output,
        key(&receipt["tag"])?,
    )
    .map_err(invalid)?;
    Ok(fact.clone())
}
fn read_bound(
    stream: &mut std::net::TcpStream,
    mut buf: &mut [u8],
    end: std::time::Instant,
) -> Result<()> {
    use std::io::Read;
    while !buf.is_empty() {
        let left = end
            .checked_duration_since(std::time::Instant::now())
            .ok_or_else(|| invalid("call_pending"))?;
        stream
            .set_read_timeout(Some(left))
            .map_err(|_| invalid("call_pending"))?;
        let n = stream.read(buf).map_err(|_| invalid("call_pending"))?;
        ensure(n > 0, "call_pending")?;
        buf = &mut buf[n..];
    }
    Ok(())
}
/// Called only by the transaction winner after the irreversible mark commits.
/// Any error leaves the reservation pending. A replay has no body or send right.
pub(in crate::project::work::context) fn send(
    summary: &mut Value,
    mut guard: impl FnMut(&mut dyn FnMut() -> Result<()>) -> Result<()>,
) -> Result<()> {
    let body = summary["parts"][0]["text"].take();
    let permit = key(&summary["permit"])?;
    let port: u16 = decode(summary["port"].clone())?;
    let key_bytes = secret(permit, &summary["proxy_key"])?;
    let mut ticket = json!([
        summary["call_id"],
        summary["physical_thread"],
        summary["physical_turn"],
        summary["process"]
    ]);
    if summary["experiment"].is_object() {
        ticket
            .as_array_mut()
            .ok_or(Error::CorruptData)?
            .push(experiment::binding(summary));
    }
    let tag = agent::tag(
        &key_bytes,
        permit,
        key(&summary["body_sha256"])?,
        &ticket,
        0,
    )
    .map_err(invalid)?;
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, SocketAddr, TcpStream};
    use std::time::Duration;
    // Authenticate the peer on THIS socket before any prompt bytes leave.
    // This fixed, single-use loopback protocol has no proxy or redirect.
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let timeout = if summary["experiment"].is_object() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| Error::Configuration)?
            .as_millis() as u64;
        Duration::from_millis(
            decode::<u64>(summary["stop_ms"].clone())?
                .saturating_sub(now)
                .min(20000),
        )
    } else {
        Duration::from_secs(2)
    };
    let pending = |_| invalid("call_pending");
    let end = std::time::Instant::now() + timeout;
    let mut socket = TcpStream::connect_timeout(&addr, timeout).map_err(pending)?;
    socket.set_read_timeout(Some(timeout)).map_err(pending)?;
    socket.set_write_timeout(Some(timeout)).map_err(pending)?;
    let nonce = Uuid::new_v4().to_string();
    let header = json!({"permit":permit,"nonce":nonce,"ticket":ticket,"tag":tag,"digest":summary["body_sha256"]});
    writeln!(socket, "{header}").map_err(pending)?;
    let mut auth = [0; 64];
    read_bound(&mut socket, &mut auth, end)?;
    agent::verify(
        &key_bytes,
        permit,
        key(&summary["body_sha256"])?,
        &json!({"challenge":nonce}),
        0,
        std::str::from_utf8(&auth).map_err(|_| invalid("invalid_receipt"))?,
    )
    .map_err(invalid)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| Error::Configuration)?
        .as_millis();
    ensure(
        now < u128::from(decode::<u64>(summary["stop_ms"].clone())?),
        "model_timeout",
    )?;
    if summary["experiment"].is_object() {
        experiment::recheck(summary)?;
    }
    writeln!(socket, "{}", key(&body)?).map_err(pending)?;
    let experiment = summary["experiment"].is_object();
    if experiment {
        let mut ready = [0; 64];
        read_bound(&mut socket, &mut ready, end)?;
        let ready = std::str::from_utf8(&ready).map_err(|_| invalid("call_pending"))?;
        ensure(sha256(ready), "invalid_receipt")?;
        let digest = key(&summary["body_sha256"])?;
        guard(&mut || {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| Error::Configuration)?
                .as_millis() as u64;
            let until = (now + 300).min(decode(summary["stop_ms"].clone())?);
            let ack = agent::tag(
                &key_bytes,
                permit,
                digest,
                &json!({"ready":ready,"until":until}),
                0,
            )
            .map_err(invalid)?;
            socket
                .set_write_timeout(Some(Duration::from_millis(300)))
                .map_err(pending)?;
            writeln!(socket, "{}", json!({"ack":ack,"until":until})).map_err(pending)?;
            let mut started = [0; 64];
            read_bound(
                &mut socket,
                &mut started,
                end.min(std::time::Instant::now() + Duration::from_millis(750)),
            )?;
            agent::verify(
                &key_bytes,
                permit,
                digest,
                &json!({"started":ready}),
                0,
                std::str::from_utf8(&started).map_err(|_| invalid("call_pending"))?,
            )
            .map_err(invalid)
        })?;
    }
    let mut buf = Vec::new();
    loop {
        socket
            .set_read_timeout(Some(
                end.checked_duration_since(std::time::Instant::now())
                    .ok_or_else(|| invalid("call_pending"))?
                    .min(if experiment {
                        Duration::from_millis(350)
                    } else {
                        timeout
                    }),
            ))
            .map_err(pending)?;
        let mut chunk = [0; 4096];
        let n = match socket.read(&mut chunk) {
            Err(e)
                if experiment
                    && matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
            {
                guard(&mut || Ok(()))?;
                continue;
            }
            r => r.map_err(pending)?,
        };
        if n == 0 {
            break;
        }
        ensure(buf.len() + n <= 32768, "invalid_receipt")?;
        buf.extend_from_slice(&chunk[..n]);
    }
    ensure(buf.len() <= 32768, "invalid_receipt")?;
    let receipt: Value = serde_json::from_slice(&buf).map_err(|_| invalid("call_pending"))?;
    verify(summary, &receipt)?;
    summary["parts"] = json!([{"receipt":receipt}]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cold_budget_keeps_separate_model_and_compiler_deadlines() {
        use clade_engine::project::processor::Recipe;
        let mut scope = json!({"context_budget":{"processor":{"window":65536,"output":24576,"total_output":196608,
            "actions":64,"tests":3,"fee_micros":0,"step_ms":20000,"log_bytes":524288}},
            "editor":{"toolchain":{"processors":{"test":{"recipe":Recipe::RustCliPool}}}}});
        assert_eq!(time_floor(&scope, 8, 3).unwrap(), 530_000);
        scope["inspection_package"] = json!("a".repeat(64));
        assert_eq!(time_floor(&scope, 8, 3).unwrap(), 980_000);
        scope.as_object_mut().unwrap().remove("inspection_package");
        scope["editor"]["toolchain"]["processors"]["test"]["recipe"] = json!(Recipe::RustWorkspace);
        assert_eq!(time_floor(&scope, 8, 3).unwrap(), 250_000);
    }
    #[test]
    fn partial_disclosure_never_releases_suffix_diagnostics() {
        let base = [File {
            path: "src/lib.rs".into(),
            text: "front\nhidden".into(),
        }];
        let files = [Upload::from(&base[0])];
        let before = &files[0].sha256;
        let state = json!({"files":[]});
        let mut issued =
            json!([{"path":files[0].path,"range":[0,5],"before":before,"slice":hash(b"front")}]);
        assert_eq!(known_files(&state, &issued, &base, &files), json!([]));
        issued[0]["range"] = json!([0, 12]);
        assert_eq!(known_files(&state, &issued, &base, &files), json!([]));
        issued[0]["slice"] = json!(before);
        assert_eq!(
            known_files(&state, &issued, &base, &files),
            json!(["src/lib.rs"])
        );
        let newer = json!({"files":[{"path":"src/lib.rs","bytes":14,"sha256":"newer"}]});
        assert_eq!(known_files(&newer, &issued, &base, &files), json!([]));
        assert_eq!(
            known_files(&state, &json!([]), &[], &files),
            json!(["src/lib.rs"])
        );
    }
}
