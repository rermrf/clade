//! The tool-free adapter gets one bounded, self-contained frame per call.
//! A transport retry can replay the receipt, never the inference.
use crate::{
    EventId,
    project::candidate::{File, hash, hex},
};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;

pub mod v2;
pub const PROTOCOL: &str = "clade.agent.v1";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Piece {
    pub index: usize,
    pub offset: usize,
    pub limit: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub path: String,
    pub before: Option<String>,
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Read { ranges: Vec<Piece> },
    Apply { changes: Vec<Edit>, test: EventId },
    Diff { page: usize },
    Confirm { review: String },
    Stop {},
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Response {
    pub thread: EventId,
    pub call_id: EventId,
    pub turn: EventId,
    pub draft: String,
    pub result: Action,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    Open {
        thread: EventId,
        probe: Value,
        tag: String,
    },
    Request {
        call_id: EventId,
        previous: String,
        files: Vec<File>,
        reads: Vec<EventId>,
    },
    Reply {
        response: Response,
        output_bytes: usize,
        tag: String,
    },
    Dispatch {
        call_id: EventId,
        process: String,
        thread: String,
        turn: String,
        raw: String,
    },
    Complete {
        call_id: EventId,
        wire: String,
        files: Vec<File>,
        receipt: Value,
        item: String,
        terminal: String,
    },
    Lookup {
        call_id: EventId,
    },
    Abort {
        call_id: EventId,
        tag: String,
    },
}

pub fn probe(origin: &Value, admission_only: bool) -> Value {
    serde_json::json!({"protocol":PROTOCOL,"origin":origin,"admission_only":admission_only,"tools":[],"filesystem":false,
 "network":false,"retention":"none","meter":"bytes/v1","one_call":true})
}

fn mac(
    key: &[u8],
    permit: &str,
    wire: &str,
    response: &Value,
    bytes: usize,
) -> Result<Hmac<Sha256>, &'static str> {
    if key.len() < 32 {
        return Err("model_capability_denied");
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(key).map_err(|_| "model_capability_denied")?;
    mac.update(b"clade/agent-receipt/v1\n");
    mac.update(
        &serde_json::to_vec(&(permit, wire, hash(response.to_string().as_bytes()), bytes))
            .map_err(|_| "invalid_response")?,
    );
    Ok(mac)
}
pub fn tag(
    key: &[u8],
    permit: &str,
    wire: &str,
    response: &Value,
    bytes: usize,
) -> Result<String, &'static str> {
    Ok(hex(&mac(key, permit, wire, response, bytes)?
        .finalize()
        .into_bytes()))
}
pub fn verify(
    key: &[u8],
    permit: &str,
    wire: &str,
    response: &Value,
    bytes: usize,
    tag: &str,
) -> Result<(), &'static str> {
    if !crate::delivery::sha256(tag) {
        return Err("invalid_receipt");
    }
    let mut raw = [0; 32];
    for (i, b) in raw.iter_mut().enumerate() {
        *b = u8::from_str_radix(&tag[2 * i..2 * i + 2], 16).map_err(|_| "invalid_receipt")?;
    }
    mac(key, permit, wire, response, bytes)?
        .verify_slice(&raw)
        .map_err(|_| "invalid_receipt")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn receipt_binds_policy_frame_result_and_meter() {
        let key = [7; 32];
        let body = probe(&Value::from("fixture"), false);
        let tag = tag(&key, "policy", "frame", &body, 23).unwrap();
        verify(&key, "policy", "frame", &body, 23, &tag).unwrap();
        for (p, w, r, b) in [
            ("other", "frame", &body, 23),
            ("policy", "stale", &body, 23),
            ("policy", "frame", &Value::Null, 23),
            ("policy", "frame", &body, 22),
        ] {
            assert!(verify(&key, p, w, r, b, &tag).is_err());
        }
        assert!(verify(&key, "policy", "frame", &body, 23, "é").is_err());
        assert!(
            serde_json::from_str::<Action>(r#"{"action":"stop","command":"unsupported"}"#).is_err()
        );
    }
}
