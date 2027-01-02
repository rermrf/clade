//! Authoritative, append-only turns. Persist hashes and bounded references,
//! never provider transcripts, draft bodies, compiler streams or bearer keys.
use super::*;
use clade_engine::{
    delivery::sha256,
    device::context::agent::{self, Action, Piece, Step},
    project::{
        candidate::{Baseline, Edits, Execution, File, Upload, difference},
        processor::{Observation, Reason, Suite, projected},
    },
};
use std::collections::BTreeMap;
pub(super) mod codex;
const PAGE: usize = 1024;
impl Context<'_, '_> {
    pub(super) fn verify_agent_history(
        &mut self,
        grant: &str,
        fence: &Fence,
        b: &Value,
        suite: &Suite,
        base: &Baseline,
        exec: &Execution,
    ) -> Result<Value> {
        let rows=self.tx.query("SELECT result,request FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND NOT reserved AND result->>'kind' IN ('leased','issued','agent_opened','agent_requested','codex_sent','codex_observed','consumed','test_reserved','test_running','test_observed','edited','collecting') ORDER BY seq",&[&self.workspace.as_str(),&grant,&fence.epoch])?;
        let mut issued = BTreeMap::<String, Value>::new();
        let mut mandatory = Vec::new();
        let mut admission = String::new();
        let mut previous = b["scope_digest"].clone();
        let mut thread = Value::Null;
        let mut pending = Value::Null;
        let mut sent = Value::Null;
        let mut observed = Value::Null;
        let v2 = codex::enabled(&b["scope"]);
        let mut state = Value::Null;
        let mut check = Value::Null;
        let mut result = Value::Null;
        let mut running = Value::Null;
        let mut round = 0;
        let mut draft = proof("draft", &(grant, fence, &b["scope"]["base"]))?;
        let mut sequence = 0u64;
        let limits =
            Limits::from_scope(&b["scope"], decode(b["scope"]["reader"]["turns"].clone())?)?;
        let mut next_page = 0usize;
        let mut phase = "leased";
        for row in rows {
            let e: Value = row.get(0);
            ensure(
                e["development"] == grant && e["fence"] == json!(fence),
                "material_unavailable",
            )?;
            limits.check(&decode(e["usage"].clone())?)?;
            match e["kind"].as_str() {
                Some("leased") if phase == "leased" => {
                    ensure(
                        e["model_policy_ref"] == b["scope"]["model_policy_ref"]
                            && e["scope_digest"] == previous,
                        "material_unavailable",
                    )?;
                    mandatory = decode(e["inputs"].clone())?;
                    let mut signed: Vec<Value> = decode(b["scope"]["mandatory"].clone())?;
                    for item in &mut signed {
                        item["class"] = json!("required");
                    }
                    ensure(
                        !mandatory.is_empty() && mandatory == signed,
                        "missing_source",
                    )?;
                    phase = "open"
                }
                Some("issued") if phase == "request" && state["phase"] == "read" => {
                    issued.insert(row.get(1), e["reference"].clone());
                }
                Some("agent_opened") if phase == "open" => {
                    ensure(
                        e["probe"] == codex::probe(&b["scope"], &b["origin"])
                            && e["permit"] == b["scope"]["model_policy_ref"]
                            && sha256(key(&e["receipt"])?)
                            && b["scope"]["model_permit"]["admission_only"] == false,
                        "model_capability_denied",
                    )?;
                    admission = proof("agent_admission", &e)?;
                    thread = e["thread"].clone();
                    phase = "request";
                }
                Some("agent_requested") if phase == "request" => {
                    round += 1;
                    let mut expected = mandatory.clone();
                    for id in e["reads"].as_array().ok_or(Error::CorruptData)? {
                        expected.push(
                            issued
                                .get(key(id)?)
                                .ok_or_else(|| invalid("missing_source"))?
                                .clone(),
                        );
                    }
                    ensure(
                        json!(expected) == e["inputs"] && e["admission"] == admission,
                        "missing_source",
                    )?;
                    ensure(
                        e["previous"] == previous
                            && e["thread"] == thread
                            && e["round"] == round
                            && e["draft"] == draft
                            && e["permit"] == b["scope"]["model_policy_ref"],
                        "stale_context",
                    )?;
                    if e["review"]["page"].is_number() {
                        ensure(
                            e["review"]["page"] == next_page
                                && e["review"]["identity"]["page_hashes"][next_page]
                                    == e["review"]["page_sha256"]
                                && e["review"]["review"]
                                    == proof(
                                        "review_page",
                                        &(
                                            &e["review"]["identity"],
                                            next_page,
                                            &e["call_id"],
                                            &previous,
                                        ),
                                    )?
                                && e["diagnostic"]["reason"] == "pass"
                                && e["review"]["identity"]["tests"]
                                    == proof("checks", &result["observation"])?
                                && e["review"]["identity"]["draft"] == state["draft"],
                            "stale_diff",
                        )?;
                        next_page += 1;
                    } else {
                        next_page = 0
                    }
                    pending = e;
                    phase = if v2 { "dispatch" } else { "reply" };
                }
                Some("codex_sent") if phase == "dispatch" => {
                    ensure(
                        e["call_id"] == pending["call_id"]
                            && e["wire_sha256"] == pending["wire_sha256"]
                            && e["permit"] == pending["permit"],
                        "invalid_receipt",
                    )?;
                    sent = e;
                    phase = "observation";
                }
                Some("codex_observed") if phase == "observation" => {
                    ensure(
                        e["call_id"] == sent["call_id"]
                            && e["dispatch"] == proof("codex_sent", &sent)?,
                        "invalid_receipt",
                    )?;
                    observed = e;
                    phase = "reply";
                }
                Some("consumed") if phase == "reply" => {
                    let m = &e["manifest"];
                    ensure(
                        m["request"] == proof("agent_request", &pending)?
                            && m["call_id"] == pending["call_id"]
                            && m["wire_sha256"] == pending["wire_sha256"]
                            && m["thread_ref"] == thread
                            && m["previous"] == previous
                            && m["round"] == round
                            && e["consumed"] == proof("consumed", m)?,
                        "stale_context",
                    )?;
                    if v2 {
                        let fact = &m["provider"];
                        ensure(
                            *fact == observed["fact"]
                                && m["receipt"] == observed["tag"]
                                && m["terminal"].as_str().is_some_and(sha256)
                                && m["turn"] == sent["physical_turn"]
                                && fact["physical_thread"] == sent["physical_thread"]
                                && fact["physical_turn"] == sent["physical_turn"]
                                && fact["process"] == sent["process"]
                                && fact["call_id"] == sent["call_id"]
                                && fact["body_sha256"] == sent["body_sha256"]
                                && fact["source"]
                                    == agent::v2::experiment::binding(&b["scope"]["model_permit"])
                                        .get("source")
                                        .cloned()
                                        .unwrap_or(json!("synthetic"))
                                && fact["output_bytes"] == m["output_bytes"]
                                && m["dispatch"] == proof("codex_sent", &sent)?,
                            "invalid_receipt",
                        )?;
                    }
                    previous = e["consumed"].clone();
                    state = m["state"].clone();
                    if state["phase"] == "test" {
                        sequence += 1;
                        draft = proof(
                            "draft",
                            &(
                                grant,
                                fence,
                                &b["scope"]["base"],
                                sequence,
                                &draft,
                                &state["files"],
                            ),
                        )?;
                    }
                    ensure(
                        state["draft"] == draft
                            && state["seq"] == sequence
                            && m["usage"] == e["usage"]
                            && m["permit"] == pending["permit"]
                            && m["origin"] == b["origin"],
                        "stale_context",
                    )?;
                    phase = match state["phase"].as_str() {
                        Some("test") => "reserve",
                        Some("frozen") => {
                            let response = json!({"thread":thread,"call_id":pending["call_id"],"turn":m["turn"],"draft":draft,"result":{"action":"confirm","review":pending["review"]["review"]}});
                            ensure(
                                m["response_sha256"] == hash(response.to_string().as_bytes()),
                                "unconfirmed",
                            )?;
                            ensure(
                                state["identity"] == pending["review"]["identity"]
                                    && state["identity"]["pages"] == next_page
                                    && state["edits"] == exec.response_sha256
                                    && state["files"] == json!(exec.files)
                                    && previous == exec.consumed
                                    && exec.wire_sha256 == m["wire_sha256"],
                                "stale_diff",
                            )?;
                            "edited"
                        }
                        Some("read" | "diff") => "request",
                        _ => return refuse("invalid_transition"),
                    };
                }
                Some("test_reserved") if phase == "reserve" => {
                    let files: Vec<Upload> = decode(e["files"].clone())?;
                    let manifest = projected(suite, base, &files).map_err(invalid)?;
                    ensure(
                        b["scope"]["local_services"]["assertions"]
                            .as_object()
                            .ok_or(Error::CorruptData)?
                            .iter()
                            .all(|(p, h)| files.iter().any(|f| f.path == *p && f.sha256 == *h)),
                        "assertion_mismatch",
                    )?;
                    let edited = json!({"response_sha256":state["draft"],"consumed":previous});
                    ensure(
                        e["files"] == state["files"]
                            && e["draft_ref"] == state["draft"]
                            && e["manifest"] == manifest
                            && e["invocation"]
                                == proof("test", &(grant, fence, &edited, &suite.test, &manifest))?,
                        "test_denied",
                    )?;
                    check = e;
                    phase = "running"
                }
                Some("test_running") if phase == "running" => {
                    ensure(check["invocation"] == e["invocation"], "test_denied")?;
                    running = e;
                    phase = "observed";
                }
                Some("test_observed") if phase == "observed" => {
                    let o: Observation = decode(e["observation"].clone())?;
                    ensure(
                        o.valid(suite)
                            && o.attempt == fence.epoch
                            && o.invocation == check["invocation"]
                            && o.draft_or_commit == state["draft"]
                            && o.input_manifest_digest == check["manifest"]
                            && running["started"] == o.started
                            && decode::<u64>(e["observed_ms"].clone())? >= o.ended
                            && matches!(
                                o.reason,
                                Reason::Pass | Reason::CompileFailed | Reason::TestFailed
                            ),
                        "invalid_observation",
                    )?;
                    result = e;
                    phase = "request"
                }
                Some("edited")
                    if phase == "edited"
                        && e["consumed"] == previous
                        && e["response_sha256"] == exec.response_sha256 =>
                {
                    phase = "collecting"
                }
                Some("collecting") if phase == "collecting" && e["execution"] == json!(exec) => {
                    phase = "sealed"
                }
                _ => return refuse("material_unavailable"),
            }
        }
        ensure(
            phase == "sealed"
                && result["observation"] == json!(exec.observation)
                && result["observation"]["reason"] == "pass",
            "unconfirmed",
        )?;
        Ok(state["identity"].clone())
    }
}

impl Lease {
    pub(super) fn agent(&self) -> bool {
        self.scope()["mode"] == "local"
    }
}
fn ensure(ok: bool, code: &str) -> Result<()> {
    if ok { Ok(()) } else { refuse(code) }
}
fn uploads(files: &[File]) -> Vec<Upload> {
    files.iter().map(Upload::from).collect()
}
fn proof(k: &str, v: &impl Serialize) -> Result<String> {
    digest_version(k, v, 2).map_err(invalid)
}
fn key(v: &Value) -> Result<&str> {
    v.as_str().ok_or(Error::CorruptData)
}
fn frame(scope: &Value, inputs: &[Part]) -> Value {
    json!({"protocol":agent::PROTOCOL,"method":"turn/start","origin":scope["model_permit"]["origin"],
        "test":scope["editor"]["toolchain"]["processors"]["test"]["id"],
        "inputs":inputs,"available":scope["optional"],"files":[],"diagnostic":{},"review":{},"patch":"",
        "instructions":"Return one structured action: read signed ranges, apply replacements against SHA-256 preimages and test, read the next diff page, confirm its final review hash or stop. No tools."})
}
/// Admission reserves a three-turn path with one KiB of edit space and
/// one diff page. Actual wires (including escaping and extra pages) are
/// always charged separately when issued.
fn admission_sizes(scope: &Value, parts: &[Part]) -> Result<[usize; 3]> {
    let mut wire = frame(scope, parts);
    for (name, n) in [
        ("thread", 36),
        ("call_id", 36),
        ("previous", 64),
        ("draft", 64),
    ] {
        wire[name] = json!("0".repeat(n));
    }
    wire["round"] = json!(1);
    let first = wire.to_string().len();
    let path = scope["editor"]["writes"]
        .as_array()
        .ok_or(Error::CorruptData)?
        .iter()
        .filter_map(|rule| rule["path"].as_str())
        .min_by_key(|path| path.len())
        .ok_or(Error::CorruptData)?;
    let digest = "0".repeat(64);
    wire["round"] = json!(2);
    wire["files"] = json!([{"path":path,"text":"x".repeat(1024)}]);
    wire["diagnostic"] = json!({"reason":"pass","truncated":false,"invocation":digest});
    let second = wire.to_string().len();
    wire["round"] = json!(3);
    wire["patch"] = json!("x".repeat(PAGE));
    wire["review"] = json!({
        "identity":{"draft":digest,"tree":scope["editor"]["base"],"diff":digest,"patch":digest,
            "git":"x".repeat(64),"tests":digest,"pages":1,"page_hashes":[digest]},
        "page":0,"page_sha256":digest,"review":digest});
    Ok([first, second, wire.to_string().len()])
}

pub(super) fn minimum(scope: &Value, parts: &[Part], reserve: &mut Usage) -> Result<()> {
    if codex::enabled(scope) {
        return codex::capacity(scope, parts, reserve);
    }
    let sizes = admission_sizes(scope, parts)?;
    let window: usize = decode(scope["context_budget"]["window"].clone())?;
    ensure(sizes.iter().all(|&len| len <= window), "context_overflow")?;
    let total = sizes.into_iter().sum::<usize>();
    reserve.turns += 3;
    reserve.tokens += total;
    reserve.bytes += total;
    reserve.actions += 6;
    reserve.reads += 1;
    reserve.tests += 1;
    reserve.output_reserved +=
        3 * decode::<usize>(scope["context_budget"]["processor"]["output"].clone())?;
    Ok(())
}
// A partial draft can already have a sequence number. Each mandatory
// output still absent from that draft must be editable on this turn.
fn needs_read(payload: &Value) -> bool {
    let contains = |set: &Value, path: &Value| {
        set.as_array()
            .is_some_and(|items| items.iter().any(|r| r["path"] == *path))
    };
    let refs = &payload["issued"];
    refs.as_array().is_none_or(Vec::is_empty)
        || payload["writes"].as_array().is_none_or(|writes| {
            writes
                .iter()
                .any(|w| !contains(&payload["files"], &w["path"]) && !contains(refs, &w["path"]))
        })
}
fn completion_floor(usage: &Usage, future: usize, tests: usize, output: usize) -> Result<Usage> {
    let mut worst = usage.clone();
    let need = future + 1;
    worst.turns = worst
        .turns
        .saturating_add(u8::try_from(need).map_err(|_| invalid("context_overflow"))?);
    worst.tokens += need * agent::v2::INPUT;
    worst.bytes += need * agent::v2::INPUT;
    worst.actions += need * 2 + tests * 2 + 1;
    worst.tests += tests;
    // The current page is already charged. Before a successful test,
    // the two future turns are the Diff request and at least one page.
    worst.reads += future.checked_sub(tests).ok_or(Error::CorruptData)?;
    worst.output_reserved += need * output;
    Ok(worst)
}

fn pages(patch: &str) -> Vec<&str> {
    let mut rest = patch;
    let mut pages = vec![];
    while !rest.is_empty() {
        let mut n = rest.len().min(PAGE);
        while !rest.is_char_boundary(n) {
            n -= 1
        }
        pages.push(&rest[..n]);
        rest = &rest[n..];
    }
    pages
}
pub(super) fn page_hashes(patch: &str) -> Value {
    json!(
        pages(patch)
            .iter()
            .map(|s| hash(s.as_bytes()))
            .collect::<Vec<_>>()
    )
}
fn confirmable(review: &Value, token: &str, draft: &str, diagnostic: &Value) -> bool {
    review["review"] == token
        && review["identity"]["draft"] == draft
        && review["page"].is_u64()
        && review["identity"]["pages"].as_u64()
            == review["page"].as_u64().and_then(|n| n.checked_add(1))
        && diagnostic["reason"] == "pass"
}
fn can_continue(reason: &Value) -> bool {
    matches!(
        reason.as_str(),
        Some("compile_failed" | "test_failed" | "pass")
    )
}
impl Context<'_, '_> {
    // An administrator outside the repository admits the exact signed policy.
    // Removing the file revokes new calls and observations without rewriting history.
    pub(super) fn agent_permit(&mut self, l: &Lease) -> Result<()> {
        self.model_authorized(&l.bundle, &l.hash)
    }
    pub(in crate::project::work) fn model_authorized(
        &mut self,
        b: &Value,
        grant: &str,
    ) -> Result<()> {
        let scope = &b["scope"];
        let permit = &scope["model_permit"];
        let id = key(&scope["model_policy_ref"])?;
        let deny = || invalid("model_capability_denied");
        let root = std::env::var_os("CLADE_MODEL_PERMITS").ok_or_else(deny)?;
        ensure(
            sha256(id) && proof(agent::v2::experiment::domain(permit), permit)? == id,
            "model_capability_denied",
        )?;
        codex::authorized(scope)?;
        let path = std::path::Path::new(&root).join(format!("{id}.json"));
        let metadata = path.symlink_metadata().map_err(|_| deny())?;
        ensure(
            metadata.is_file() && metadata.len() < 16384,
            "model_capability_denied",
        )?;
        let allowed: Value = serde_json::from_slice(&std::fs::read(path).map_err(|_| deny())?)
            .map_err(|_| deny())?;
        let secret = std::env::var("CLADE_MODEL_RECEIPT_KEY").map_err(|_| deny())?;
        ensure(
            codex::approval(&allowed, scope, grant, &b["scope_digest"])?
                && permit["origin"] == b["origin"]
                && permit["receipt_key"] == hash(secret.as_bytes())
                && secret.len() >= 32
                && self.now()? < decode(permit["expires_ms"].clone())?
                && (agent::v2::experiment::metered(permit) || permit["fee_micros"] == 0)
                && (permit["origin"] != "live"
                    || std::env::var("CLADE_LIVE_MODEL_IMAGE").ok().as_deref()
                        == permit["model_image"].as_str()),
            "model_capability_denied",
        )
    }
    pub(super) fn unresolved_agent(&mut self, grant: &str) -> Result<bool> {
        Ok(self.tx.query_opt("SELECT 1 FROM clade.context_requests r WHERE workspace=$1 AND digest=$2 AND result->>'kind'='agent_requested'
    AND NOT EXISTS(SELECT FROM clade.context_requests x WHERE (x.workspace,x.digest,x.epoch)=(r.workspace,r.digest,r.epoch)
      AND x.result->>'kind' IN ('consumed','agent_aborted') AND x.result->>'call_id'=r.result->>'call_id') LIMIT 1",
    &[&self.workspace.as_str(),&grant])?.is_some())
    }
    // After lease loss only the trusted supervisor can attest termination.
    // Bind the certificate to the exact reserved input, without granting a late
    // device any access to this or the next lease.
    pub(super) fn reconcile_agent(&mut self, permit: &str) -> Result<()> {
        let ws = self.workspace.as_str();
        let Some(row)=self.tx.query_opt("SELECT r.device,r.epoch,r.result,w.bundle#>>'{scope,model_permit,receipt_key}' FROM clade.context_requests r
    JOIN clade.work_orders w USING(workspace,digest)
    WHERE r.workspace=$1 AND r.result->>'kind'='agent_requested' AND r.result->>'permit'=$2
    AND NOT EXISTS(SELECT FROM clade.context_requests x WHERE (x.workspace,x.digest,x.epoch)=(r.workspace,r.digest,r.epoch)
      AND x.result->>'kind' IN ('consumed','agent_aborted') AND x.result->>'call_id'=r.result->>'call_id') LIMIT 1",&[&ws,&permit])? else{return Ok(())};
        let pending: Value = row.get(2);
        if pending["adapter"] == agent::v2::PROTOCOL {
            return self.reconcile_codex(&pending, row.get(0), row.get(1));
        }
        let grant = key(&pending["development"])?;
        let wire = key(&pending["wire_sha256"])?;
        ensure(sha256(wire), "invalid_receipt")?;
        let root = std::env::var_os("CLADE_MODEL_PERMITS").ok_or(Error::Configuration)?;
        let path = std::path::Path::new(&root).join(format!("closed-{wire}.json"));
        let Ok(meta) = path.symlink_metadata() else {
            return Ok(());
        };
        ensure(meta.is_file() && meta.len() <= 1024, "invalid_receipt")?;
        let cert: Value =
            serde_json::from_slice(&std::fs::read(path).map_err(|_| invalid("invalid_receipt"))?)
                .map_err(|_| invalid("invalid_receipt"))?;
        let body =
            json!({"terminated":pending["call_id"],"development":grant,"fence":pending["fence"]});
        let secret = std::env::var("CLADE_MODEL_RECEIPT_KEY").map_err(|_| Error::Configuration)?;
        ensure(
            hash(secret.as_bytes()) == row.get::<_, &str>(3),
            "invalid_receipt",
        )?;
        agent::verify(
            secret.as_bytes(),
            permit,
            wire,
            &body,
            0,
            cert["tag"].as_str().unwrap_or(""),
        )
        .map_err(invalid)?;
        let event = json!({"kind":"agent_aborted","schema":"clade.device.v3","development":grant,"usage":self.reader_usage(grant)?,
      "call_id":pending["call_id"],"thread":pending["thread"],"fence":pending["fence"],"termination":cert["tag"]});
        let id = format!("termination:{wire}");
        self.tx.execute("INSERT INTO clade.context_requests(workspace,device,request,fingerprint,digest,epoch,result) VALUES($1,$2,$3,$4,$5,$6,$7)",&[&ws,&row.get::<_,&str>(0),&id,&hash(id.as_bytes()),&grant,&row.get::<_,i64>(1),&event])?;
        Ok(())
    }
    pub(super) fn agent_available(&mut self, l: &Lease) -> Result<bool> {
        // One model authorization may span fences of a single approval only.
        let ws = self.workspace.as_str();
        let policy = key(&l.scope()["model_policy_ref"])?;
        if self.tx.query_opt("SELECT FROM clade.context_requests WHERE workspace=$1 AND digest<>$2 AND result->>'kind'='leased' AND result->>'model_policy_ref'=$3 LIMIT 1",&[&ws,&l.hash,&policy])?.is_some(){
      return refuse("model_permit_used")
   }
        if codex::enabled(l.scope()) {
            // An offline project key is dedicated to one order. Never share
            // a zero-price pool or start a new balance by changing the Fence.
            let proxy =
                key(&agent::v2::experiment::binding(&l.scope()["model_permit"])["proxy_key"])?;
            ensure(self.tx.query_opt("SELECT FROM clade.context_requests WHERE workspace=$1 AND digest<>$2 AND result->>'kind'='leased' AND COALESCE(result#>>'{model_permit,offline,proxy_key}',result#>>'{model_permit,experiment,proxy_key}',result#>>'{model_permit,delivery,proxy_key}')=$3 LIMIT 1",&[&ws,&l.hash,&proxy])?.is_none(),"model_permit_used")?;
        }
        let grants=self.tx.query("SELECT digest FROM clade.work_orders WHERE workspace=$1 AND work_order=$2 AND action='develop'",&[&ws,&l.fence.run.as_str()])?;
        for row in grants {
            if self.unresolved_agent(row.get(0))? {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn latest(&mut self, l: &Lease, kind: &str) -> Result<Value> {
        Ok(self.tx.query_opt("SELECT result FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND result->>'kind'=$4 ORDER BY seq DESC LIMIT 1",
   &[&self.workspace.as_str(),&l.hash,&l.fence.epoch,&kind])?.map_or(Value::Null,|r|r.get(0)))
    }
    pub(super) fn agent_state(&mut self, l: &Lease) -> Result<Value> {
        let last = self.latest(l, "consumed")?;
        if !last.is_null() {
            return Ok(last["manifest"]["state"].clone());
        }
        Ok(
            json!({"phase":"working","files":[],"seq":0,"draft":proof("draft",&(&l.hash,&l.fence,&l.scope()["base"]))?}),
        )
    }
    fn baseline_for(&mut self, l: &Lease) -> Result<Baseline> {
        self.work_authority(
            &decode(l.bundle["repo_id"].clone())?,
            Some(decode(l.bundle["authority_rev"].clone())?),
        )?
        .2
        .into_snapshot()
        .ok_or(Error::CorruptData)
    }
    pub(super) fn gate_agent(&mut self, l: &Lease, op: &Operation) -> Result<()> {
        if matches!(op, Operation::Failed { .. }) {
            return Ok(());
        }
        self.agent_permit(l)?;
        if matches!(
            op,
            Operation::Heartbeat { .. } | Operation::AgentPoll { .. }
        ) {
            return Ok(());
        }
        let state = self.agent_state(l)?;
        let phase = state["phase"].as_str().ok_or(Error::CorruptData)?;
        if let Operation::Agent { step, .. } = op
            && matches!(**step, Step::Lookup { .. } | Step::Abort { .. })
        {
            return Ok(());
        }
        ensure(self.latest(l, "agent_aborted")?.is_null(), "agent_stopped")?;
        if self.unresolved_agent(&l.hash)? {
            return ensure(
                matches!(op,Operation::Agent{step,..} if matches!(**step,Step::Reply{..}|Step::Dispatch{..}|Step::Complete{..})),
                "call_pending",
            );
        }
        match op {
            Operation::Agent { step, .. } => ensure(
                !matches!(phase, "frozen" | "stopped")
                    && !matches!(
                        **step,
                        Step::Reply { .. } | Step::Dispatch { .. } | Step::Complete { .. }
                    ),
                "invalid_transition",
            ),
            Operation::Read {
                source,
                offset,
                limit,
                ..
            } => {
                let ranges: Vec<Piece> = decode(state["ranges"].clone())?;
                ensure(
                    phase == "read"
                        && ranges.iter().any(|r| {
                            r.limit == *limit
                                && r.offset == *offset
                                && l.scope()["optional"][r.index]["source"] == json!(source)
                        }),
                    "source_denied",
                )
            }
            Operation::Edited {
                response_sha256, ..
            } => ensure(
                phase == "frozen" && state["edits"] == *response_sha256,
                "unconfirmed",
            ),
            Operation::Begin { execution, .. } => ensure(
                phase == "frozen"
                    && state["files"] == json!(execution.files)
                    && state["edits"] == execution.response_sha256,
                "unconfirmed",
            ),
            Operation::Part { .. } | Operation::Seal { .. } => {
                ensure(phase == "frozen", "unconfirmed")
            }
            Operation::TestRequest { .. }
            | Operation::TestRunning { .. }
            | Operation::Observed { .. } => ensure(phase == "test", "test_denied"),
            _ => refuse("invalid_transition"),
        }
    }
    pub(super) fn agent_preview(
        &mut self,
        l: &Lease,
        files: &[File],
        previous: &str,
    ) -> Result<Option<publication::git::Material>> {
        let state = self.agent_state(l)?;
        if state["phase"] != "diff"
            && !(codex::enabled(l.scope())
                && state["seq"] != 0
                && self.latest(l, "test_observed")?["diagnostic"]["reason"] == "pass")
        {
            return Ok(None);
        }
        self.agent_permit(l)?;
        ensure(
            self.latest_turn(l)?.0 == previous
                && !self.unresolved_agent(&l.hash)?
                && state["files"] == json!(uploads(files)),
            "stale_context",
        )?;
        Ok(Some(publication::git::Material {
            base: self.baseline_for(l)?,
            edits: files.to_vec(),
            record: json!({"schema":2,"body":{"baseline":l.editor()?.snapshot}}),
        }))
    }
    fn agent_inputs(&mut self, l: &Lease, state: &Value, reads: &[EventId]) -> Result<Vec<Part>> {
        let mut inputs = self.required_parts(l.scope())?;
        let ranges: Vec<Piece> = if state["phase"] == "read" {
            decode(state["ranges"].clone())?
        } else {
            vec![]
        };
        ensure(reads.len() == ranges.len(), "missing_source")?;
        for (req, expected) in reads.iter().zip(ranges) {
            let r=self.tx.query_opt("SELECT result->'reference' FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND device=$4 AND request=$5 AND result->>'kind'='issued'",
        &[&self.workspace.as_str(),&l.hash,&l.fence.epoch,&l.device.as_str(),&req.as_str()])?.ok_or_else(||invalid("source_denied"))?;
            let part = self.restore_piece(l, &r.get(0))?;
            ensure(
                part.reference["source"] == l.scope()["optional"][expected.index]["source"]
                    && part.reference["byte_range"][0] == expected.offset
                    && part.text.len() <= expected.limit,
                "source_denied",
            )?;
            inputs.push(part);
        }
        Ok(inputs)
    }
    pub(super) fn agent_step(
        &mut self,
        l: &Lease,
        step: &Step,
        usage: &mut Usage,
        parts: &mut Vec<Part>,
        preview: Option<Result<(String, String)>>,
    ) -> Result<Value> {
        ensure(l.agent(), "capability_mismatch")?;
        let scope = l.scope();
        let v2 = codex::enabled(scope);
        let permit = &scope["model_policy_ref"];
        let origin = &l.bundle["origin"];
        let plan = l.editor()?;
        let suite = plan
            .toolchain
            .processors
            .as_ref()
            .ok_or(Error::CorruptData)?;
        let opened = self.latest(l, "agent_opened")?;
        let secret = std::env::var("CLADE_MODEL_RECEIPT_KEY")
            .map_err(|_| invalid("model_capability_denied"))?;
        if let Step::Open { thread, probe, tag } = step {
            ensure(
                opened.is_null()
                    && *probe == codex::probe(scope, origin)
                    && thread != &l.fence.instance,
                "model_capability_denied",
            )?;
            agent::verify(
                secret.as_bytes(),
                key(permit)?,
                &l.hash,
                &json!({"thread":thread,"probe":probe,"fence":l.fence}),
                0,
                tag,
            )
            .map_err(invalid)?;
            ensure(self.tx.query_opt("SELECT FROM clade.context_requests WHERE workspace=$1 AND result->>'kind'='agent_opened' AND result->>'thread'=$2 LIMIT 1",&[&self.workspace.as_str(),&thread.as_str()])?.is_none(),"thread_conflict")?;
            return Ok(
                json!({"kind":"agent_opened","thread":thread,"probe":probe,"permit":permit,"receipt":tag}),
            );
        }
        ensure(opened["thread"].is_string(), "session_required")?;
        let thread = &opened["thread"];
        let mut state = self.agent_state(l)?;
        let (last, round) = self.latest_turn(l)?;
        let pending = self.latest(l, "agent_requested")?;
        if let Step::Lookup { call_id } = step {
            ensure(pending["call_id"] == call_id.as_str(), "unknown_call")?;
            let mut consumed = self.latest(l, "consumed")?;
            if consumed["call_id"] != call_id.as_str() {
                consumed = Value::Null
            }
            // Recovery is not a model action. Bound fresh status requests per call.
            let count:i64=self.tx.query_one("SELECT count(*) FROM clade.context_requests WHERE workspace=$1 AND digest=$2 AND epoch=$3 AND result->>'kind'='agent_lookup' AND result->>'call_id'=$4",&[&self.workspace.as_str(),&l.hash,&l.fence.epoch,&call_id.as_str()])?.get(0);
            ensure(count < 4, "lookup_limit")?;
            let mut lookup = json!({"kind":"agent_lookup","state":state,"thread":thread,"turn":consumed["manifest"]["turn"],"response_sha256":consumed["manifest"]["response_sha256"],"call_id":call_id,"pending":self.unresolved_agent(&l.hash)?,"consumed":consumed["consumed"]});
            if v2 {
                lookup["provider"] = consumed["manifest"]["provider"].clone();
            }
            return Ok(lookup);
        }
        if let Step::Request {
            call_id,
            previous,
            files,
            reads,
        } = step
        {
            ensure(
                scope["model_permit"]["admission_only"] != true,
                "model_capability_denied",
            )?;
            ensure(
                *previous == last && state["files"] == json!(uploads(files)),
                "stale_context",
            )?;
            ensure(self.tx.query_opt("SELECT FROM clade.context_requests WHERE workspace=$1 AND result->>'kind'='agent_requested' AND result->>'call_id'=$2 LIMIT 1",&[&self.workspace.as_str(),&call_id.as_str()])?.is_none(),"call_conflict")?;
            let inputs = self.agent_inputs(l, &state, reads)?;
            let mut diagnostic = json!({});
            if state["seq"] != 0 {
                let result = self.latest(l, "test_observed")?;
                ensure(
                    result["observation"]["draft_or_commit"] == state["draft"],
                    "test_required",
                )?;
                diagnostic = result["diagnostic"].clone();
                if let Some(obj) = diagnostic.as_object_mut() {
                    obj.remove("witness");
                }
                ensure(can_continue(&diagnostic["reason"]), "execution_stopped")?;
                diagnostic["invocation"] = result["observation"]["invocation"].clone();
            }
            let mut review = json!({});
            let mut diff_text = "";
            let evidence;
            let mut review_pages = 0;
            if state["phase"] == "diff" {
                ensure(diagnostic["reason"] == "pass", "test_required")?;
                evidence = preview.ok_or_else(|| invalid("stale_context"))??;
                let (git, patch) = &evidence;
                let index: usize = decode(state["page"].clone())?;
                let pages = pages(patch);
                let count = pages.len();
                review_pages = count;
                ensure(
                    index < count && count <= usize::from(l.reader.turns),
                    "invalid_page",
                )?;
                let page_text = pages[index];
                diff_text = page_text;
                let (tree, diff, _) = difference(
                    &plan,
                    &self.baseline_for(l)?,
                    &Edits {
                        test: suite.test.id.clone(),
                        edits: files.clone(),
                    },
                    key(&l.bundle["repo_id"])?,
                )
                .map_err(invalid)?;
                let check = proof("checks", &self.latest(l, "test_observed")?["observation"])?;
                let identity = json!({"draft":state["draft"],"tree":tree,"diff":diff,"patch":hash(patch.as_bytes()),"git":git,"tests":check,"pages":count,"page_hashes":page_hashes(patch)});
                if index > 0 {
                    ensure(state["identity"] == identity, "stale_diff")?
                }
                review = json!({"identity":identity,"page":index,"page_sha256":hash(page_text.as_bytes()),"review":proof("review_page",&(&identity,index,call_id,previous))?});
                usage.reads += 1;
            } else if v2 && diagnostic["reason"] == "pass" {
                let (_, patch) = preview.ok_or_else(|| invalid("stale_context"))??;
                review_pages = pages(&patch).len();
                ensure(review_pages > 0, "invalid_page")?;
            }
            if v2 && diagnostic["location"].is_object() {
                let loc: agent::v2::Location = decode(diagnostic["location"].clone())?;
                ensure(
                    files
                        .iter()
                        .find(|f| f.path == loc.path)
                        .and_then(|f| f.text.lines().nth(loc.line.saturating_sub(1) as usize))
                        .is_some_and(|line| loc.column as usize <= line.chars().count() + 1),
                    "invalid_observation",
                )?;
            }
            let mut payload = frame(scope, &inputs);
            payload["thread"] = thread.clone();
            payload["call_id"] = json!(call_id);
            payload["round"] = json!(round + 1);
            payload["previous"] = json!(previous);
            payload["draft"] = state["draft"].clone();
            payload["files"] = json!(files);
            payload["diagnostic"] = diagnostic.clone();
            payload["review"] = review.clone();
            payload["patch"] = json!(diff_text);
            if v2 {
                codex::fill(&mut payload, scope, &state, files, &inputs, usage)?;
                let reread = agent::v2::experiment::metered(&scope["model_permit"])
                    && diagnostic["reason"] != "pass"
                    && needs_read(&payload);
                let future = if review["page"].is_number() {
                    decode::<usize>(review["identity"]["pages"].clone())?
                        .saturating_sub(decode::<usize>(review["page"].clone())? + 1)
                } else if diagnostic["reason"] == "pass" {
                    review_pages
                } else {
                    2 + usize::from(reread)
                };
                let tests = usize::from(diagnostic["reason"] != "pass");
                ensure(
                    self.now()?
                        .saturating_add(codex::time_floor(scope, future + 1, tests)?)
                        <= (l.expires as u64)
                            .min(decode(scope["model_permit"]["expires_ms"].clone())?),
                    "model_timeout",
                )?;
                let mut worst = completion_floor(usage, future, tests, suite.limits.output)?;
                if reread {
                    worst.actions += 1;
                    worst.bytes += 4096;
                }
                Limits::from_scope(scope, l.reader.turns)?.check(&worst)?;
                ensure(
                    usize::from(usage.turns) + future < 8
                        && (usage.tests < 3 || diagnostic["reason"] == "pass"),
                    "context_overflow",
                )?;
            }
            let wire = payload.to_string();
            if v2 {
                agent::v2::check_frame(&wire).map_err(invalid)?;
            }
            ensure(
                wire.len() <= suite.limits.input_window().map_err(invalid)?,
                "context_overflow",
            )?;
            usage.turns += 1;
            usage.tokens += wire.len();
            usage.bytes += wire.len();
            usage.actions += 1;
            usage.output_reserved += suite.limits.output;
            let mut event = json!({"kind":"agent_requested","admission":proof("agent_admission",&opened)?,"permit":permit,"thread":thread,"call_id":call_id,"round":round+1,"previous":previous,
       "wire_sha256":hash(wire.as_bytes()),"wire_bytes":wire.len(),"reads":reads,"inputs":inputs.iter().map(|p|&p.reference).collect::<Vec<_>>(),
       "draft":state["draft"],"review":review,"diagnostic":diagnostic,"edits":digest("edits",&Edits{test:suite.test.id.clone(),edits:files.clone()}).map_err(invalid)?,"requested_ms":self.now()?});
            if v2 {
                event["adapter"] = json!(agent::v2::PROTOCOL);
                event["issued"] = payload["issued"].clone();
                event["reserved"] =
                    json!({"input":agent::v2::INPUT,"output":agent::v2::OUTPUT,"fee_micros":0});
                if agent::v2::experiment::metered(&scope["model_permit"]) {
                    let p = agent::v2::experiment::Policy::parse(&scope["model_permit"])
                        .map_err(invalid)?;
                    event["reserved"] = json!({"input":p.input,"output":p.output,"fee_micros":p.hold().map_err(invalid)?,"source":p.source});
                }
            }
            parts.push(Part {
                reference: json!({"call_id":call_id}),
                text: wire,
            });
            return Ok(event);
        }
        let verify = |body: &Value, bytes, tag: &str| {
            agent::verify(
                secret.as_bytes(),
                key(permit)?,
                key(&pending["wire_sha256"])?,
                body,
                bytes,
                tag,
            )
            .map_err(invalid)
        };
        if matches!(step, Step::Dispatch { .. } | Step::Complete { .. }) != v2 {
            return refuse("capability_mismatch");
        }
        if let Step::Dispatch { .. } = step {
            return self.codex_dispatch(l, &pending, step, usage, parts);
        }
        if let Step::Abort { call_id, tag } = step {
            ensure(
                self.unresolved_agent(&l.hash)? && pending["call_id"] == call_id.as_str(),
                "invalid_receipt",
            )?;
            verify(&json!({"aborted":call_id}), 0, tag)?;
            return Ok(json!({"kind":"agent_aborted","call_id":call_id,"thread":thread}));
        }
        let parsed;
        let (r, output_bytes, tag, fact) = if v2 {
            parsed = self.complete(l, &pending, step, suite)?;
            (&parsed.0, &parsed.1, &parsed.2, Some(&parsed.3))
        } else if let Step::Reply {
            response,
            output_bytes,
            tag,
        } = step
        {
            verify(&json!(response), *output_bytes, tag)?;
            (response, output_bytes, tag, None)
        } else {
            return refuse("invalid_transition");
        };
        ensure(
            pending["call_id"] == r.call_id.as_str()
                && pending["thread"] == r.thread.as_str()
                && pending["previous"] == last
                && pending["draft"] == r.draft
                && *output_bytes <= suite.limits.output
                && (v2 || *output_bytes >= json!(r).to_string().len()),
            "invalid_receipt",
        )?;
        ensure(
            self.now()?
                .saturating_sub(decode(pending["requested_ms"].clone())?)
                <= u64::from(suite.limits.step_ms),
            "model_timeout",
        )?;
        ensure(self.tx.query_opt("SELECT FROM clade.context_requests WHERE workspace=$1 AND result->>'kind'='consumed' AND result#>>'{manifest,thread_ref}'=$2 AND result#>>'{manifest,turn}'=$3",&[&self.workspace.as_str(),&r.thread.as_str(),&r.turn.as_str()])?.is_none(),"turn_conflict")?;
        let review = &pending["review"];
        match &r.result {
            Action::Read { ranges } => {
                ensure(
                    (1..=16).contains(&ranges.len())
                        && ranges.iter().all(|r| {
                            r.index
                                < scope["optional"].as_array().map_or(0, Vec::len)
                                    + if v2 {
                                        state["files"].as_array().map_or(0, Vec::len)
                                    } else {
                                        0
                                    }
                                && (1..=MAX_PIECE).contains(&r.limit)
                        }),
                    "source_denied",
                )?;
                state["phase"] = json!("read");
                if v2 {
                    let pivot = scope["optional"]
                        .as_array()
                        .ok_or(Error::CorruptData)?
                        .len();
                    let (base, draft): (Vec<_>, Vec<_>) =
                        ranges.iter().partition(|r| r.index < pivot);
                    state["ranges"] = json!(base);
                    state["draft_ranges"] = json!(draft);
                } else {
                    state["ranges"] = json!(ranges);
                }
            }
            Action::Apply { changes, test } => {
                ensure(
                    test == &suite.test.id
                        && !changes.is_empty()
                        && changes.windows(2).all(|w| w[0].path < w[1].path),
                    "invalid_edits",
                )?;
                let prior: Vec<Upload> = decode(state["files"].clone())?;
                let mut files = prior
                    .into_iter()
                    .map(|f| (f.path.clone(), f))
                    .collect::<BTreeMap<_, _>>();
                let base = self.baseline_for(l)?;
                for e in changes {
                    let original = base.files.iter().find(|f| f.path == e.path);
                    let pre = files
                        .get(&e.path)
                        .map(|u| u.sha256.clone())
                        .or_else(|| original.map(|f| hash(f.text.as_bytes())));
                    let next = hash(e.text.as_bytes());
                    ensure(
                        pre == e.before
                            && pre.as_ref() != Some(&next)
                            && !e.text.contains('\0')
                            && suite.compile.contains(&e.path)
                            && plan.writes.iter().any(|w| {
                                w.path == e.path
                                    && w.ops.contains(&if original.is_some() {
                                        clade_engine::project::FileOp::Modify
                                    } else {
                                        clade_engine::project::FileOp::Add
                                    })
                            })
                            && clade_engine::fixed::covers(&plan.allowed_reads, &e.path)
                            && !plan.toolchain.lock_inputs.iter().any(|x| x.path == e.path),
                        "stale_preimage",
                    )?;
                    if original.is_some_and(|o| o.text == e.text) {
                        files.remove(&e.path);
                    } else {
                        files.insert(
                            e.path.clone(),
                            Upload {
                                path: e.path.clone(),
                                bytes: e.text.len(),
                                sha256: next,
                            },
                        );
                    }
                }
                let files = files.into_values().collect::<Vec<_>>();
                plan.validate(&files).map_err(invalid)?;
                let seq = decode::<u64>(state["seq"].clone())? + 1;
                let draft = proof(
                    "draft",
                    &(&l.hash, &l.fence, &plan.base, seq, &state["draft"], &files),
                )?;
                let known =
                    v2.then(|| codex::known_files(&state, &pending["issued"], &base.files, &files));
                state = json!({"phase":"test","draft":draft,"seq":seq,"files":files});
                if let Some(known) = known {
                    state["known_files"] = known;
                }
                ensure(usage.tests < suite.limits.tests, "context_overflow")?;
                usage.actions += 1;
            }
            Action::Diff { page } => {
                ensure(pending["diagnostic"]["reason"] == "pass", "test_required")?;
                if review["page"].is_number() {
                    ensure(
                        *page == decode::<usize>(review["page"].clone())? + 1
                            && *page < decode(review["identity"]["pages"].clone())?,
                        "invalid_page",
                    )?;
                    state["identity"] = review["identity"].clone();
                } else {
                    ensure(*page == 0, "invalid_page")?;
                }
                state["phase"] = json!("diff");
                state["page"] = json!(page);
            }
            Action::Confirm {
                review: confirmation,
            } => {
                ensure(
                    confirmable(review, confirmation, &r.draft, &pending["diagnostic"]),
                    "unconfirmed",
                )?;
                state["phase"] = json!("frozen");
                state["identity"] = review["identity"].clone();
                state["edits"] = pending["edits"].clone();
            }
            Action::Stop {} => state["phase"] = json!("stopped"),
        }
        let mut manifest = json!({"previous":last,"round":round+1,"thread_ref":thread,"turn":r.turn,"call_id":r.call_id,
     "development":l.hash,"fence":l.fence,"origin":origin,"permit":permit,"state":state,"wire_sha256":pending["wire_sha256"],"request":proof("agent_request",&pending)?,
     "response_sha256":hash(json!(r).to_string().as_bytes()),"output_bytes":output_bytes,"receipt":tag,"usage":usage});
        if let Some(fact) = fact {
            if let Step::Complete { terminal, .. } = step {
                manifest["terminal"] = json!(terminal);
            }
            manifest["provider"] = fact.clone();
            manifest["dispatch"] = json!(proof("codex_sent", &self.latest(l, "codex_sent")?)?);
        }
        Ok(
            json!({"kind":"consumed","call_id":r.call_id,"consumed":proof("consumed",&manifest)?,"manifest":manifest}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn review_cannot_skip_utf8_pages_or_reuse_drafts() {
        let patch = format!("{}界", "x".repeat(PAGE - 1));
        let parts = pages(&patch);
        assert_eq!(parts.len(), 2);
        assert_eq!(parts.concat(), patch);
        assert_eq!(page_hashes(&patch)[1], hash("界".as_bytes()));
        let mut v = json!({"review":"final","identity":{"draft":"current","pages":2},"page":0});
        let pass = json!({"reason":"pass"});
        assert!(!confirmable(&v, "final", "current", &pass));
        v["page"] = json!(1);
        assert!(confirmable(&v, "final", "current", &pass));
        assert!(!confirmable(&v, "final", "stale", &pass));
        assert!(!confirmable(&v, "stale", "current", &pass));
        assert!(!confirmable(
            &v,
            "final",
            "current",
            &json!({"reason":"test_failed"})
        ));
    }
    #[test]
    fn only_code_failures_are_repairable() {
        for reason in ["test_failed", "compile_failed"] {
            assert!(can_continue(&json!(reason)))
        }
        for reason in [
            "infra_error",
            "timeout",
            "unknown",
            "resource_exhausted",
            "cancelled",
        ] {
            assert!(!can_continue(&json!(reason)))
        }
    }
    #[test]
    fn takeover_needs_at_least_three_full_inputs_and_one_check() {
        let mut scope = json!({"editor":{"writes":[{"path":"a.rs"}],"base":{"algorithm":"sha1","value":"a".repeat(40)}},
            "context_budget":{"window":32768,"processor":{"output":4096}}});
        let [first, second, last] = admission_sizes(&scope, &[]).unwrap();
        assert!(last > second + PAGE && second > first + 1024);
        scope["context_budget"]["window"] = json!(last - 1);
        assert!(minimum(&scope, &[], &mut Usage::default()).is_err());
        scope["context_budget"]["window"] = json!(last);
        let mut used = Usage {
            turns: 6,
            ..Default::default()
        };
        minimum(&scope, &[], &mut used).unwrap();
        assert_eq!(used.turns, 9);
        assert_eq!(used.actions, 6);
        assert_eq!(used.tests, 1);
        assert_eq!(used.output_reserved, 3 * 4096);
        assert_eq!(used.tokens, used.bytes);
        assert_eq!(used.bytes, first + second + last);
        assert!(used.bytes > first * 3);
        assert!(Limits(used.clone()).check(&used).is_ok());
        let mut cap = used.clone();
        cap.tokens -= 1;
        assert!(Limits(cap).check(&used).is_err());
        cap = used.clone();
        cap.turns = 8;
        assert!(Limits(cap).check(&used).is_err());
        cap = used.clone();
        cap.bytes -= 1;
        assert!(Limits(cap).check(&used).is_err());
    }
    #[test]
    fn partial_experiment_needs_the_missing_paths_preimage() {
        let lib = json!({"path":"src/lib.rs"});
        let new = json!({"path":"src/normalize.rs"});
        let mut payload = json!({"writes":[lib,new],"files":[new],"issued":[new]});
        assert!(needs_read(&payload));
        let used = Usage {
            turns: 5,
            ..Default::default()
        };
        let floor =
            completion_floor(&used, 2 + usize::from(needs_read(&payload)), 1, 4096).unwrap();
        assert_eq!((floor.turns, floor.reads), (9, 2));
        payload["issued"] = json!([lib]);
        assert!(!needs_read(&payload));
        payload["files"] = json!([lib, new]);
        payload["issued"] = json!([]);
        assert!(needs_read(&payload));
        payload["issued"] = json!([new]);
        assert!(!needs_read(&payload));
    }
    #[test]
    fn admission_reserves_unread_diff_pages_before_dispatch() {
        let usage = Usage {
            reads: 5,
            turns: 6,
            ..Default::default()
        };
        let floor = completion_floor(&usage, 1, 0, 4096).unwrap();
        assert_eq!((floor.reads, floor.turns), (6, 8));
        assert!(Limits(floor.clone()).check(&floor).is_ok());
        let mut cap = floor.clone();
        cap.reads = usage.reads;
        assert!(Limits(cap).check(&floor).is_err());
        // Already in the final page, or still before the first passing test.
        assert_eq!(completion_floor(&usage, 0, 0, 4096).unwrap().reads, 5);
        assert_eq!(completion_floor(&usage, 2, 1, 4096).unwrap().reads, 6);
        assert_eq!(completion_floor(&usage, 2, 0, 4096).unwrap().reads, 7);
    }

    #[test]
    fn usage_limits_are_independent_and_inclusive() {
        let mut used = Usage {
            actions: 6,
            tests: 1,
            output_reserved: 10,
            bytes: 20,
            reads: 1,
            turns: 3,
            tokens: 35,
            ..Default::default()
        };
        let limits = Limits(used.clone());
        assert!(limits.check(&used).is_ok());
        used.bytes += 1;
        assert!(limits.check(&used).is_err());
        used.bytes -= 1;
        used.actions += 1;
        assert!(limits.check(&used).is_err());
        used.actions -= 1;
        used.turns += 1;
        assert!(limits.check(&used).is_err());
        used.turns -= 1;
        used.tests += 1;
        assert!(limits.check(&used).is_err());
    }
}
