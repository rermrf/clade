use crate::{
    Command, Delivery, EventId, Log, LogError, Manifest, Phase, Refusal, SCHEMA, SourceId, Target,
};
use serde::Serialize;
use std::collections::btree_map::{BTreeMap, Entry};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Intent {
    pub seq: u64,
    pub command: Command,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Accepted,
    Rejected(Refusal),
    /// Zero-based index of the original decision, including cached refusals.
    Duplicate(usize),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Decision {
    pub source: SourceId,
    pub id: EventId,
    pub seq: u64,
    pub outcome: Outcome,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Report {
    pub schema: &'static str,
    pub manifest: Manifest,
    pub seq: u64,
    pub state: Phase,
    pub decisions: Vec<Decision>,
    pub intents: Vec<Intent>,
    pub pending: Option<Target>,
}

fn same_event(first: &Delivery, delivery: &Delivery) -> bool {
    // Receipt time can change on redelivery; origin and id form the inbox key.
    first.expected_seq == delivery.expected_seq
        && first.role == delivery.role
        && first.event == delivery.event
}

pub fn replay(log: &Log) -> Result<Report, LogError> {
    log.validate()?;
    let mut report = Report {
        schema: if log.schema == SCHEMA {
            SCHEMA
        } else {
            crate::NETWORK_SCHEMA
        },
        manifest: log.manifest.clone(),
        seq: 0,
        state: Phase::Ready,
        decisions: Vec::with_capacity(log.events.len()),
        intents: Vec::new(),
        pending: None,
    };
    // Workspace and run are fixed for this whole log. No write/dispatch path.
    let mut inbox = BTreeMap::new();
    let mut prior_claim = None;
    for (index, d) in log.events.iter().enumerate() {
        let outcome = match inbox.entry((&d.source, &d.id)) {
            Entry::Occupied(first) => {
                let original = *first.get();
                if same_event(&log.events[original], d) {
                    Outcome::Duplicate(original)
                } else {
                    Outcome::Rejected(Refusal::EventIdConflict)
                }
            }
            Entry::Vacant(entry) => {
                entry.insert(index);
                let transition =
                    crate::transition::advance(&log.manifest, &report.state, report.seq, d);
                let transition = transition.and_then(|accepted| {
                    if let crate::Event::Claim { attempt, epoch, .. } = d.event {
                        if prior_claim.is_some_and(|(old, fence)| attempt <= old || epoch <= fence)
                        {
                            return Err(Refusal::StaleAttempt);
                        }
                        prior_claim = Some((attempt, epoch));
                    }
                    Ok(accepted)
                });
                match transition {
                    Ok((state, command)) => {
                        report.seq += 1;
                        report.state = state;
                        if let Some(command) = command {
                            report.intents.push(Intent {
                                seq: report.seq,
                                command,
                            });
                        }
                        Outcome::Accepted
                    }
                    Err(reason) => Outcome::Rejected(reason),
                }
            }
        };
        report.decisions.push(Decision {
            source: d.source.clone(),
            id: d.id.clone(),
            seq: report.seq,
            outcome,
        });
    }
    report.pending = report.state.pending().cloned();
    Ok(report)
}
