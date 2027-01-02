//! Separate permit domain for the A6 local-only, one-order experiment.
//! Bytes in the existing device budget are never billed as provider tokens.
use super::*;
use crate::delivery::sha256;
use crate::project::service::inference::{Price, Usage};
pub const DOMAIN: &str = "codex_experiment";
pub const MODEL: &str = "gpt-4.1-mini-2025-04-14";
pub const ROUTE: &str = "https://api.openai.com/v1/responses";
pub const METER: &str = "responses-usage/v1";
pub const TASK: &str = "Implement shelf normalization in new src/normalize.rs and a public batch entry in src/lib.rs. Preserve valid inputs. Read the specification section and the existing library and types for exact behavior. Protected checks must pass.";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub schema: u8,
    /// Approval pins the externally verified pricing, tokenizer envelope,
    /// service identity, data handling terms and reconciliation procedure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terms: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
    pub source: String,
    pub project: String,
    pub identity: String,
    pub model: String,
    pub route: String,
    pub tier: String,
    pub purpose: String,
    pub base: Value,
    pub suite: String,
    pub client: String,
    pub generation: u64,
    pub port: u16,
    pub proxy_key: String,
    pub region: String,
    pub retention: String,
    pub destruction: String,
    pub price: Price,
    pub input: u64,
    pub output: u64,
    pub total_input: u64,
    pub total_output: u64,
    pub single: u64,
    pub total: u64,
    pub rpm: u64,
    pub tpm: u64,
}
pub fn suite_ran(log: &[u8], cold: bool) -> bool {
    let Some((head, data)) =
        log.split_at_checked(log.iter().position(|b| *b == b'\n').unwrap_or(log.len()))
    else {
        return false;
    };
    let Ok(header) = serde_json::from_slice::<Value>(head) else {
        return false;
    };
    let Some(n) = header["stdout_bytes"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
    else {
        return false;
    };
    let Some(bytes) = data.get(1..=n) else {
        return false;
    };
    let text = String::from_utf8_lossy(bytes);
    let count = |needle: &str| text.lines().filter(|line| line.trim() == needle).count();
    count("test public_rules ... ok") == 1 && count("test a6_hidden ... ok") == usize::from(cold)
}
pub fn profile(p: &Value) -> Value {
    let Some(x) = p.get("experiment") else {
        return p["offline"]["profile"].clone();
    };
    let mut client = contract(false);
    client["reads"] = json!(1);
    client["generation"] = x["generation"].clone();
    client["task"] = json!(TASK);
    client["inference"] = x["source"].clone();
    client["meter"] = json!(METER);
    client["model"] = x["model"].clone();
    client["price"] = x["price"]["version"].clone();
    client["max_fee_micros"] = x["total"].clone();
    client["tier"] = x["tier"].clone();
    client["proxy"] = json!("experiment/v1");
    client
}
pub fn binding(p: &Value) -> &Value {
    p.get("experiment").unwrap_or(&p["offline"])
}
pub fn domain(p: &Value) -> &'static str {
    if p.get("experiment").is_some() {
        DOMAIN
    } else if p["adapter"] == PROTOCOL {
        "codex_permit"
    } else {
        "model_permit"
    }
}
pub fn client_hash() -> String {
    hash(
        json!([contract(false), TASK, METER, MODEL, ROUTE])
            .to_string()
            .as_bytes(),
    )
}
impl Policy {
    pub fn hold(&self) -> Result<u64> {
        self.price.charge(&Usage {
            input: self.input,
            cached: 0,
            output: self.output,
            reasoning: 0,
        })
    }
    pub fn parse(p: &Value) -> Result<Self> {
        let x: Self =
            serde_json::from_value(p["experiment"].clone()).map_err(|_| "invalid_experiment")?;
        let live = x.source == "real";
        let safe = |s: &str| {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.:-/".contains(&c))
        };
        if x.schema != 1
            || x.terms.as_deref().is_some_and(sha256) != live
            || x.reviewer.as_deref().is_some_and(sha256) != live
            || (!live && (x.terms.is_some() || x.reviewer.is_some()))
            || p.get("offline").is_some()
            || p["adapter"] != PROTOCOL
            || p["model_image"] != IMAGE
            || p["admission_only"] != false
            || p["max_calls"] != 8
            || p["outbound"] != live
            || p["origin"] != if live { "live" } else { "fixture" }
            || p["provider"] != if live { "openai" } else { "synthetic" }
            || p["meter"] != METER
            || p["model"] != "responses-v1"
            || p["destination"] != x.route
            || p["region"] != x.region
            || p["retention"] != x.retention
            || p["fee_micros"] != if live { x.total } else { 0 }
            || x.purpose != "experiment"
            || x.tier != "default"
            || x.model != MODEL
            || x.route != if live { ROUTE } else { "loopback" }
            || x.client != client_hash()
            || !sha256(&x.suite)
            || !sha256(&x.proxy_key)
            || x.generation == 0
            || x.port < 1024
            || ![
                &x.identity,
                &x.price.version,
                &x.region,
                &x.retention,
                &x.destruction,
                &x.project,
            ]
            .iter()
            .all(|s| safe(s))
            || if live {
                !sha256(&x.identity)
                    || !x.project.starts_with("proj_")
                    || x.project.len() <= 5
                    || !x
                        .project
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                    || x.region == "local"
                    || x.retention == "none"
            } else {
                x.source != "synthetic"
                    || x.region != "local"
                    || x.retention != "none"
                    || x.project != "offline"
            }
            || x.price.currency != "USD"
            || x.price.input == 0
            || x.price.output == 0
            || x.price.cached > x.price.input
            || x.price.until < p["expires_ms"].as_u64().ok_or("invalid_experiment")?
            || x.input != 25600
            || x.output != 4096
            || x.total_input != 8 * x.input
            || x.total_output != 8 * x.output
            || x.hold()? > x.total / 8
            || x.hold()? > x.single
            || x.single > x.total
            || x.total > crate::project::SAFE_INTEGER
            || x.rpm < 8
            || x.tpm < (x.input + x.output) * 8
        {
            return Err("invalid_experiment");
        }
        Ok(x)
    }
    pub fn request(&self, normalized: &str) -> Result<String> {
        let mut body: Value = serde_json::from_str(normalized).map_err(|_| "unsafe_request")?;
        body["model"] = json!(self.model);
        body["service_tier"] = json!(self.tier);
        body["max_output_tokens"] = json!(self.output);
        let bytes = body.to_string();
        // Pinned UTF-8 byte ceiling plus a separately approved protocol envelope.
        if bytes.len() > INPUT || bytes.len() as u64 + 1024 > self.input {
            return Err("context_overflow");
        }
        Ok(bytes)
    }
}
