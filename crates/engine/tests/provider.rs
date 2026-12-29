use clade_engine::{
    Command, CommitId, Delivery, Event, Log, Outcome, Phase, Refusal, RoleId, Target, replay,
};

#[derive(Default)]
struct FakeProvider {
    merge_calls: usize,
    effects: Vec<(Target, CommitId)>,
    lookups: usize,
}

impl FakeProvider {
    fn merge_and_lose_response(&mut self, target: &Target) -> Event {
        self.merge_calls += 1;
        let commit = "m2".to_owned().try_into().unwrap();
        self.effects.push((target.clone(), commit));
        Event::ResponseLost {
            target: target.clone(),
        }
    }

    fn check(&mut self, target: &Target) -> Option<Event> {
        self.lookups += 1;
        let (_, commit) = self.effects.iter().find(|(stored, _)| stored == target)?;
        Some(Event::Confirmed {
            target: target.clone(),
            commit: commit.clone(),
        })
    }
}

struct SimulatedClock(u64);

impl SimulatedClock {
    fn receipt(&mut self, id: &str, expected_seq: u64, event: Event) -> Delivery {
        self.0 += 1;
        Delivery {
            at: self.0,
            source: "remote".to_owned().try_into().unwrap(),
            id: id.to_owned().try_into().unwrap(),
            role: RoleId::Provider,
            expected_seq,
            event,
        }
    }
}

#[test]
fn lost_success_waits_for_evidence_and_never_issues_a_second_merge() {
    let mut provider = FakeProvider::default();
    let mut clock = SimulatedClock(21);
    let mut log: Log =
        serde_json::from_str(include_str!("../../../fixtures/m0/csv-r8.json")).unwrap();
    log.events.truncate(3);
    log.duplicate(2).unwrap();
    let requested = replay(&log).unwrap();
    assert_eq!(requested.intents.len(), 1);
    let Command::Merge(target) = &requested.intents[0].command else {
        panic!("expected merge")
    };
    let lost = provider.merge_and_lose_response(target);
    log.events
        .push(clock.receipt("timeout", requested.seq, lost));
    log.duplicate(4).unwrap();
    let mut retry = log.events[2].clone();
    retry.at = clock.0;
    retry.id = "resend".to_owned().try_into().unwrap();
    retry.expected_seq = 4;
    log.events.push(retry);

    let uncertain = replay(&log).unwrap();
    assert_eq!(uncertain.seq, 4);
    assert_eq!(
        uncertain.decisions[6].outcome,
        Outcome::Rejected(Refusal::InvalidTransition)
    );
    assert_eq!(uncertain.pending.as_ref(), Some(target));
    assert!(matches!(uncertain.state, Phase::Reconciling { .. }));
    assert_eq!(uncertain.intents.len(), 2);
    let Command::CheckMerge(query) = &uncertain.intents[1].command else {
        panic!("expected check")
    };
    assert_eq!(query, target);
    // An empty view is not evidence that re-sending would be safe.
    assert_eq!(FakeProvider::default().check(query), None);
    assert_eq!(replay(&log).unwrap(), uncertain);

    let found = provider.check(query).unwrap();
    log.events
        .push(clock.receipt("found", uncertain.seq, found));
    log.duplicate(7).unwrap();
    let complete = replay(&log).unwrap();
    assert_eq!(complete.seq, 5);
    assert_eq!(
        complete.state,
        Phase::Succeeded {
            commit: provider.effects[0].1.clone()
        }
    );
    assert!(complete.pending.is_none());
    assert_eq!(complete.intents, uncertain.intents);
    assert_eq!(replay(&log).unwrap(), complete);
    assert_eq!(
        (
            provider.merge_calls,
            provider.effects.len(),
            provider.lookups
        ),
        (1, 1, 1)
    );
}
