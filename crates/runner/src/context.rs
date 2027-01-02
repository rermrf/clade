//! Local recording transport only: no repository, container, model credentials
//! or external endpoint. No input bytes survive an error or a new lease.
use super::{Client, Result};
use clade_engine::{
    EventId,
    device::{
        Capability, Fence,
        context::{Operation, Part, Request, Schema, assemble},
    },
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

// 6.35 s total: one probe after the server's 6 s reservation timeout,
// unless the lease or the caller's earlier deadline ends first.
const BACKOFF_MS: [u64; 11] = [50, 100, 200, 400, 800, 800, 800, 800, 800, 800, 800];

fn exchange(
    native: bool,
    command: Operation,
    end: Instant,
    mut send: impl FnMut(&Request) -> Result<Value>,
) -> Result<(EventId, Value)> {
    let id: EventId = uuid::Uuid::new_v4().to_string().try_into()?;
    let msg = Request {
        schema: if native { Schema::V3 } else { Schema::V2 },
        id: id.clone(),
        command,
    };
    // A transport retry is always the identical request, never a new turn.
    let mut retries = 0;
    let mut disconnected = false;
    let value = loop {
        if Instant::now() >= end {
            return Err("lease_lost");
        }
        match send(&msg) {
            Err("transport_error") if !disconnected => disconnected = true,
            Err("busy") if retries < BACKOFF_MS.len() => {
                let delay = Duration::from_millis(BACKOFF_MS[retries]);
                if Instant::now() + delay >= end {
                    return Err("lease_lost");
                }
                std::thread::sleep(delay);
                retries += 1;
            }
            result => break result?,
        }
    };
    if value["idle"] != true
        && (value["schema"] != json!(msg.schema)
            || msg
                .command
                .fence()
                .is_some_and(|f| value["fence"] != json!(f)))
    {
        return Err("invalid_grant");
    }
    Ok((id, value))
}

fn optional_part(
    fence: &Fence,
    grant: &Value,
    mut send: impl FnMut(Operation) -> Result<(EventId, Value)>,
) -> Result<Option<(EventId, Part)>> {
    // The grant is a snapshot. Another authorized read may have consumed
    // the remaining budget before this request acquired the workspace lock.
    let mut call = |op| match send(op) {
        Ok(reply) => Ok(Some(reply)),
        Err("context_overflow") => Ok(None),
        Err(error) => Err(error),
    };
    let Some((_, search)) = call(Operation::Search {
        fence: fence.clone(),
    })?
    else {
        return Ok(None);
    };
    if let Some(first) = search["hits"].as_array().and_then(|a| a.first()) {
        let item = grant["optional"]
            .as_array()
            .and_then(|a| a.iter().find(|r| r["source"] == *first))
            .ok_or("invalid_grant")?;
        let offset =
            serde_json::from_value(item["byte_range"][0].clone()).map_err(|_| "invalid_grant")?;
        let source = serde_json::from_value(first.clone()).map_err(|_| "invalid_grant")?;
        let Some((id, reply)) = call(Operation::Read {
            fence: fence.clone(),
            source,
            offset,
            limit: 1024,
        })?
        else {
            return Ok(None);
        };
        let part: Part =
            serde_json::from_value(reply["parts"][0].clone()).map_err(|_| "invalid_grant")?;
        if part.reference["source"] != *first || part.reference != reply["reference"] {
            return Err("invalid_grant");
        }

        return Ok(Some((id, part)));
    }
    Ok(None)
}

impl Client {
    pub(super) fn context_call(
        &self,
        command: Operation,
        deadline: Instant,
    ) -> Result<(EventId, Value)> {
        exchange(self.native, command, deadline, |msg| {
            let dispatch = matches!(&msg.command, Operation::Agent{step,..} if matches!(step.as_ref(), clade_engine::device::context::agent::Step::Dispatch{..}));
            self.send_message(msg, Some(deadline), dispatch)
        })
    }

    /// One read-only turn. Select at most the first authorized nomination.
    pub fn context_once(&self, cap: &Capability) -> Result<Value> {
        let start = Instant::now();
        let (_, grant) = self.context_call(
            Operation::Poll {
                capability: cap.clone(),
            },
            start + Duration::from_secs(12),
        )?;
        if grant["idle"] == true {
            return Ok(json!({"idle":true}));
        }
        if grant["kind"] != "leased"
            || grant["capability"] != json!(cap)
            || !cap.valid()
            || cap.model.as_str() != "context-recorder-v1"
            || !matches!(grant["origin"].as_str(), Some("fixture" | "lab"))
        {
            return Err("invalid_grant");
        }
        let fence: Fence =
            serde_json::from_value(grant["fence"].clone()).map_err(|_| "invalid_grant")?;
        let mut parts: Vec<Part> =
            serde_json::from_value(grant["parts"].clone()).map_err(|_| "invalid_grant")?;
        let mut reads = vec![];
        let mut heartbeat = start;
        let mut end = start
            + Duration::from_millis(
                grant["remaining_ms"]
                    .as_u64()
                    .ok_or("invalid_grant")?
                    .min(30000),
            );
        let mut call = |command: Operation| {
            let now = Instant::now();
            if now >= end {
                return Err("lease_lost");
            }
            if now.duration_since(heartbeat) >= Duration::from_secs(6) {
                let (_, reply) = self.context_call(
                    Operation::Heartbeat {
                        fence: fence.clone(),
                    },
                    end,
                )?;
                end = now
                    + Duration::from_millis(
                        reply["remaining_ms"]
                            .as_u64()
                            .ok_or("invalid_grant")?
                            .min(30000),
                    );
                heartbeat = now;
            }
            self.context_call(command, end)
        };
        let remaining = |key: &str| -> Result<u64> {
            let limit = grant["budget"][key].as_u64().ok_or("invalid_grant")?;
            let used = grant["usage"][key].as_u64().ok_or("invalid_grant")?;
            limit.checked_sub(used).ok_or("invalid_grant")
        };
        let mut wire = assemble(&fence, 1, &parts)?;
        let tokens = remaining("tokens")?;
        if wire.len() as u64 > tokens {
            return Err("context_overflow");
        }
        // Required input must fit even if every optional reference is dropped.
        // The recorder never treats an authorization error as budget pressure.
        if remaining("reads")? > 0
            && remaining("bytes")? >= 4
            && remaining("searches")? > 0
            && grant["optional"].as_array().is_some_and(|a| !a.is_empty())
            && let Some((id, part)) = optional_part(&fence, &grant, &mut call)?
        {
            parts.push(part);
            match assemble(&fence, 1, &parts) {
                Ok(full) if full.len() as u64 <= tokens => {
                    wire = full;
                    reads.push(id);
                }
                Ok(_) | Err("context_overflow") => {}
                Err(e) => return Err(e),
            }
        }
        let previous = grant["scope_digest"]
            .as_str()
            .ok_or("invalid_grant")?
            .to_owned();
        let (_, turn) = call(Operation::Turn {
            fence: fence.clone(),
            previous,
            reads,
            wire,
        })?;
        let consumed = turn["consumed"].as_str().ok_or("invalid_grant")?.to_owned();
        let (_, done) = call(Operation::Finish {
            fence: fence.clone(),
            consumed: consumed.clone(),
        })?;
        if done["kind"] != "context_ready" || done["consumed"] != consumed {
            return Err("invalid_grant");
        }
        Ok(
            json!({"status":"context_ready","fence":fence,"consumed":consumed,"wire_sha256":turn["manifest"]["wire_sha256"]}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fence() -> Fence {
        serde_json::from_value(json!({"run":"task","instance":"first","epoch":1})).unwrap()
    }
    #[test]
    fn interrupted_search_retries_the_same_reservation_until_ready() {
        assert!(BACKOFF_MS.iter().sum::<u64>() > 6000);
        let mut messages = vec![];
        let (_, reply) = exchange(
            false,
            Operation::Search { fence: fence() },
            Instant::now() + Duration::from_secs(2),
            |r| {
                messages.push(json!(r));
                match messages.len() {
                    1 => Err("transport_error"),
                    2 => Err("busy"),
                    _ => Ok(json!({"schema":"clade.device.v2","fence":fence(),"kind":"nominated"})),
                }
            },
        )
        .unwrap();
        assert_eq!(reply["kind"], "nominated");
        assert_eq!(messages.len(), 3);
        assert!(messages.windows(2).all(|w| w[0] == w[1]));
        assert_eq!(
            exchange(
                false,
                Operation::Search { fence: fence() },
                Instant::now(),
                |_| panic!()
            )
            .unwrap_err(),
            "lease_lost"
        );
    }
    #[test]
    fn only_optional_budget_pressure_can_drop_a_nomination() {
        let source = json!({"kind":"section","document":{"id":"Guide","revision":2},"sid":"s1"});
        let grant = json!({"optional":[{"source":source,"byte_range":[0,21]}]});
        let read = |failure| {
            optional_part(&fence(), &grant, |op| match op {
                Operation::Search { .. } => Ok((
                    "id".to_owned().try_into().unwrap(),
                    json!({"hits":[source]}),
                )),
                Operation::Read { .. } => Err(failure),
                _ => panic!(),
            })
        };
        assert!(read("context_overflow").unwrap().is_none());
        for error in ["lease_lost", "unauthorized", "request_refused"] {
            assert_eq!(read(error).unwrap_err(), error);
        }
    }
}
