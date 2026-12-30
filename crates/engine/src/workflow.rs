//! Versioned review graph. No YAML-supplied code or authority.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, &'static str>;
pub const POLICY: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Safety,
    Simplicity,
    Source,
    Approver,
    Release,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Step {
    Debate {
        clean: String,
        disputed: String,
    },
    Manual {
        resolve: String,
        retry: String,
        reject: String,
    },
    Human {
        approve: String,
        reject: String,
    },
    Approved {},
    Rejected {},
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Graph {
    api: String,
    entry: String,
    pub rounds: u8,
    steps: BTreeMap<String, Step>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub node: String,
    pub round: u8,
    pub slots: BTreeMap<Role, String>,
    pub disputed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    pub document: crate::DocumentRef,
    pub offset: usize,
    pub quote: String,
    pub issue: String,
    pub impact: String,
    pub blocking: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Escalate {},
    Report { findings: Vec<Finding> },
    Resolve { reason: String },
    Retry { reason: String },
    Reject { reason: String },
    Approve {},
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub actor: String,
    pub role: Role,
    pub decision: Action,
}

impl Graph {
    pub fn parse(source: &str) -> Result<Self> {
        // This small dialect only has identifiers, integers and mappings.
        if source.len() > 16384
            || !source
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_/-: {},\r\n".contains(&c))
        {
            return Err("invalid_yaml");
        }
        let options = serde_saphyr::options! {
            duplicate_keys:serde_saphyr::DuplicateKeyPolicy::Error,
            merge_keys:serde_saphyr::MergeKeyPolicy::Error,
            budget:serde_saphyr::budget!{max_depth:8,max_documents:1,max_events:512,max_aliases:0,max_anchors:0},
        };
        let graph: Self =
            serde_saphyr::from_str_with_options(source, options).map_err(|_| "invalid_yaml")?;
        if graph.api != "clade/review-v1"
            || !(1..=3).contains(&graph.rounds)
            || graph.steps.len() > 32
            || !matches!(graph.steps.get(&graph.entry), Some(Step::Debate { .. }))
        {
            return Err("invalid_graph");
        }
        // Whitelist every outcome edge, not just node dominance. Only retry
        // returns to debate; that transition must consume a nonrenewable round.
        let mut todo = vec![&graph.entry];
        let mut seen = BTreeSet::new();
        while let Some(id) = todo.pop() {
            if !seen.insert(id) {
                continue;
            }
            if id.is_empty()
                || id.len() > 48
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            {
                return Err("invalid_step");
            }
            let steps = &graph.steps;
            match steps.get(id).ok_or("unknown_step")? {
                Step::Debate { clean, disputed }
                    if matches!(
                        steps.get(clean),
                        Some(Step::Human { .. } | Step::Manual { .. })
                    ) && matches!(steps.get(disputed), Some(Step::Manual { .. })) =>
                {
                    todo.extend([clean, disputed])
                }
                Step::Manual {
                    resolve,
                    retry,
                    reject,
                } if matches!(steps.get(resolve), Some(Step::Human { .. }))
                    && matches!(steps.get(retry), Some(Step::Debate { .. }))
                    && matches!(steps.get(reject), Some(Step::Rejected {})) =>
                {
                    todo.extend([resolve, retry, reject])
                }
                Step::Human { approve, reject }
                    if matches!(steps.get(approve), Some(Step::Approved {}))
                        && matches!(steps.get(reject), Some(Step::Rejected {})) =>
                {
                    todo.extend([approve, reject])
                }
                Step::Approved {} | Step::Rejected {} => {}
                _ => return Err("invalid_transition"),
            }
        }
        if seen.len() != graph.steps.len() {
            return Err("unreachable_step");
        }
        Ok(graph)
    }

    pub fn step(&self, state: &State) -> Result<&Step> {
        self.steps.get(&state.node).ok_or("unknown_step")
    }

    pub fn replay(&self, events: &[Event]) -> Result<State> {
        let mut state = State {
            node: self.entry.clone(),
            round: 1,
            slots: BTreeMap::new(),
            disputed: false,
        };
        for event in events {
            state = self.advance(&state, event)?;
        }
        Ok(state)
    }

    pub fn advance(&self, old: &State, event: &Event) -> Result<State> {
        let mut next = old.clone();
        let approver = event.role == Role::Approver;
        let valid = |s: &str| !s.trim().is_empty() && s.len() <= 1024 && !s.contains('\0');
        if !valid(&event.actor) || old.slots.values().any(|a| a == &event.actor) {
            return Err("not_independent");
        }
        let dest = match (self.step(old)?, &event.decision) {
            // The application admits this event only after the database deadline.
            (Step::Debate { disputed, .. }, Action::Escalate {}) if approver => disputed,
            (Step::Debate { clean, disputed }, Action::Report { findings })
                if !approver && event.role != Role::Release =>
            {
                if next.slots.insert(event.role, event.actor.clone()).is_some() {
                    return Err("already_reviewed");
                }
                if findings.len() > 8
                    || findings
                        .iter()
                        .any(|f| !valid(&f.quote) || !valid(&f.issue) || !valid(&f.impact))
                {
                    return Err("invalid_finding");
                }
                next.disputed |= findings.iter().any(|f| f.blocking);
                if next.slots.len() < 3 {
                    return Ok(next);
                }
                if next.disputed { disputed } else { clean }
            }
            (Step::Manual { resolve, .. }, Action::Resolve { reason })
                if approver && old.slots.len() == 3 && valid(reason) =>
            {
                next.disputed = false;
                resolve
            }
            (Step::Manual { retry, .. }, Action::Retry { reason }) if approver && valid(reason) => {
                if old.round >= self.rounds {
                    return Err("round_limit");
                }
                next.round += 1;
                next.slots.clear();
                // A new round does not constitute a disposition of a blocker.
                retry
            }
            (
                Step::Human { reject, .. } | Step::Manual { reject, .. },
                Action::Reject { reason },
            ) if approver && valid(reason) => reject,
            (Step::Human { approve, .. }, Action::Approve {})
                if approver && old.slots.len() == 3 && !old.disputed =>
            {
                approve
            }
            _ => return Err("action_not_allowed"),
        };
        next.node = dest.clone();
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const YAML: &str = include_str!("../../../fixtures/m3/review.yaml");
    #[test]
    fn rejects_unbounded_or_unauthorized_graphs() {
        Graph::parse(YAML).unwrap();
        for bad in [
            YAML.replace("rounds: 2", "rounds: 0"),
            YAML.replace("entry: assess", "entry: decide"),
            YAML.replace("reject: denied", "reject: accepted"),
            YAML.replace("retry: assess", "retry: escalate"),
            YAML.replace("clean: decide", "clean: accepted"),
            YAML.replace("kind: debate", "kind: shell"),
            YAML.replace("kind: manual", "kind: manual, exec: test"),
            YAML.replace("entry: assess", "entry: missing"),
            YAML.replace("assess: {", "assess: &id {"),
            format!("{YAML}\n  bogus: {{kind: approved}}"),
            format!("{YAML}\n  denied: {{kind: approved}}"),
            format!("{YAML}\n---\n{YAML}"),
        ] {
            assert!(Graph::parse(&bad).is_err(), "{bad}");
        }
    }
    #[test]
    fn missing_roles_cannot_be_treated_as_clear() {
        let g = Graph::parse(YAML).unwrap();
        let human = |decision| Event {
            actor: "chair".into(),
            role: Role::Approver,
            decision,
        };
        let state = g.replay(&[human(Action::Escalate {})]).unwrap();
        assert_eq!(state.node, "escalate");
        assert!(
            g.advance(
                &state,
                &human(Action::Resolve {
                    reason: "skip".into()
                })
            )
            .is_err()
        );
        assert_eq!(
            g.advance(
                &state,
                &human(Action::Retry {
                    reason: "wait".into()
                })
            )
            .unwrap()
            .round,
            2
        );
        assert_eq!(
            g.advance(
                &state,
                &human(Action::Reject {
                    reason: "incomplete".into()
                })
            )
            .unwrap()
            .node,
            "denied"
        );
    }
    #[test]
    fn blocking_reports_need_a_separate_human_disposition() {
        let graph = Graph::parse(YAML).unwrap();
        let mut events = vec![];
        let human = |decision| Event {
            role: Role::Approver,
            actor: "chair".into(),
            decision,
        };
        for round in 1..=2 {
            for role in [Role::Safety, Role::Source, Role::Simplicity] {
                let findings = if round == 1 && role == Role::Safety {
                    vec![Finding {
                        document: crate::DocumentRef {
                            id: "D".to_string().try_into().unwrap(),
                            revision: crate::Revision(std::num::NonZeroU64::MIN),
                        },
                        offset: 0,
                        quote: "page".into(),
                        issue: "scope".into(),
                        impact: "missing rows".into(),
                        blocking: true,
                    }]
                } else {
                    vec![]
                };
                let evt = Event {
                    role,
                    actor: format!("{role:?}"),
                    decision: Action::Report { findings },
                };
                events.push(evt.clone());
                assert!(
                    graph
                        .advance(&graph.replay(&events).unwrap(), &evt)
                        .is_err()
                );
            }
            let state = graph.replay(&events).unwrap();
            assert_eq!(state.node, "escalate");
            assert!(graph.advance(&state, &human(Action::Approve {})).is_err());
            let retry = human(Action::Retry {
                reason: "check".into(),
            });
            if round == 1 {
                events.push(retry);
            } else {
                assert_eq!(graph.advance(&state, &retry), Err("round_limit"));
            }
        }
        events.push(human(Action::Resolve {
            reason: "choose all pages".into(),
        }));
        events.push(human(Action::Approve {}));
        assert_eq!(graph.replay(&events).unwrap().node, "accepted");
    }
}
