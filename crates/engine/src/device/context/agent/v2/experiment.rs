//! Purpose-separated permits. Existing A6 bytes and offline profiles are stable.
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
pub struct Compatible {
    pub id: String,
    pub protocol: String,
    pub base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<bool>,
}
impl Compatible {
    fn accepts(&self, model: &str, route: &str) -> bool {
        let Some(host) = self
            .base_url
            .strip_prefix("https://")
            .and_then(|s| s.strip_suffix("/v1"))
        else {
            return false;
        };
        let name = if let Some((name, port)) = host.split_once(':') {
            if !port
                .parse::<u16>()
                .is_ok_and(|n| n > 0 && n != 443 && n.to_string() == port)
            {
                return false;
            }
            name
        } else {
            host
        };
        let suffix = match self.protocol.as_str() {
            "responses" => "/responses",
            "chat" => "/chat/completions",
            _ => return false,
        };
        self.probe != Some(false)
            && self.base_url.len() <= 256
            && route == format!("{}{suffix}", self.base_url)
            && name.contains('.')
            && name != "openai.com"
            && !name.ends_with(".openai.com")
            && name
                .rsplit('.')
                .next()
                .is_some_and(|s| s.len() >= 2 && s.bytes().all(|c| c.is_ascii_lowercase()))
            && name.split('.').all(|s| {
                (1..=63).contains(&s.len())
                    && !s.starts_with('-')
                    && !s.ends_with('-')
                    && s.bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            })
            && (2..=48).contains(&self.id.len())
            && self.id.as_bytes()[0].is_ascii_lowercase()
            && self
                .id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            && !matches!(self.id.as_str(), "openai" | "synthetic" | "offline")
            && (1..=96).contains(&model.len())
            && model.as_bytes()[0].is_ascii_alphanumeric()
            && model
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.:/-".contains(&c))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Authority {
    pub b1: String,
    pub b2: String,
    pub attestor: String,
    pub verifier: String,
}
impl Authority {
    pub fn distinct(&self, reviewer: &str) -> bool {
        let keys = [
            self.b1.as_str(),
            self.b2.as_str(),
            self.attestor.as_str(),
            self.verifier.as_str(),
            reviewer,
        ];
        keys.iter()
            .enumerate()
            .all(|(i, k)| sha256(k) && !keys[..i].contains(k))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority: Option<Authority>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compatible: Option<Compatible>,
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
    let Some(x) = p.get("delivery").or_else(|| p.get("experiment")) else {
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
    if let Some(policy) = p.get("delivery") {
        client["purpose"] = json!("delivery");
        client["task"] = policy["task"].clone();
        client["proxy"] = json!("delivery/v1");
    } else {
        client["proxy"] = json!("experiment/v1");
    }
    client
}
pub fn metered(p: &Value) -> bool {
    p.get("delivery").is_some() || p.get("experiment").is_some()
}
pub fn binding(p: &Value) -> &Value {
    p.get("delivery")
        .or_else(|| p.get("experiment"))
        .unwrap_or(&p["offline"])
}
pub fn domain(p: &Value) -> &'static str {
    if p.get("delivery").is_some() {
        "codex_delivery"
    } else if p.get("experiment").is_some() {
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
    pub fn chat(&self) -> bool {
        self.compatible
            .as_ref()
            .is_some_and(|c| c.protocol == "chat")
    }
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
            serde_json::from_value(binding(p).clone()).map_err(|_| "invalid_experiment")?;
        let live = x.source == "real";
        let delivery = p.get("delivery").is_some();
        if binding(p) != &json!(x)
            || delivery == p.get("experiment").is_some()
            || if delivery {
                !live
                    || x.purpose != "delivery"
                    || x.compatible.is_some()
                    || p["processors"] != x.suite
                    || !x.task.as_deref().is_some_and(|t| {
                        !t.trim().is_empty() && t.len() <= 1024 && !t.contains('\0')
                    })
                    || !x
                        .authority
                        .as_ref()
                        .is_some_and(|k| k.distinct(x.reviewer.as_deref().unwrap_or_default()))
            } else {
                x.purpose != "experiment" || x.task.is_some() || x.authority.is_some()
            }
        {
            return Err("invalid_purpose");
        }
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
            || match &x.compatible {
                Some(c) => {
                    !live
                        || x.total > 500_000
                        || p["provider"] != c.id
                        || !c.accepts(&x.model, &x.route)
                }
                None => {
                    p["provider"] != if live { "openai" } else { "synthetic" }
                        || x.model != MODEL
                        || x.route != if live { ROUTE } else { "loopback" }
                }
            }
            || p["meter"] != METER
            || p["model"] != "responses-v1"
            || p["destination"] != x.route
            || p["region"] != x.region
            || p["retention"] != x.retention
            || p["fee_micros"] != if live { x.total } else { 0 }
            || x.tier != "default"
            || x.client != client_hash()
            || !sha256(&x.suite)
            || x.identity == x.proxy_key
            || p["receipt_key"] == x.identity
            || p["receipt_key"] == x.proxy_key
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
        if self.chat() {
            let messages = body["input"]
                .as_array()
                .ok_or("unsafe_request")?
                .iter()
                .map(|v| json!({"role":v["role"],"content":v["content"][0]["text"]}))
                .collect::<Vec<_>>();
            let f = &body["text"]["format"];
            body = json!({"model":self.model,"messages":messages,"max_completion_tokens":self.output,
                "stream":false,"store":false,"n":1,"service_tier":self.tier,
                "response_format":{"type":"json_schema","json_schema":{"name":f["name"],"strict":f["strict"],"schema":f["schema"]}}});
        }
        let bytes = body.to_string();
        // Pinned UTF-8 byte ceiling plus a separately approved protocol envelope.
        if bytes.len() > INPUT || bytes.len() as u64 + 1024 > self.input {
            return Err("context_overflow");
        }
        Ok(bytes)
    }
}
