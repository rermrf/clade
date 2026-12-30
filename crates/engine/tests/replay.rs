use clade_engine::{
    AttemptId, Command, Delivery, Event, Log, LogError, Outcome, Phase, Refusal, RoleId, Stop,
    replay,
};
use serde_json::{Value, json};
use std::num::NonZeroU64;

const PAGE: &str = include_str!("../../../fixtures/m0/csv-r7.json");
const ALL: &str = include_str!("../../../fixtures/m0/csv-r8.json");

fn nz(n: u64) -> NonZeroU64 {
    NonZeroU64::new(n).unwrap()
}

fn prefix(len: usize) -> Log {
    let mut log: Log = serde_json::from_str(ALL).unwrap();
    log.events.truncate(len);
    log
}

#[test]
fn released_network_attempt_still_fences_old_epochs() {
    let mut log = prefix(1);
    log.schema = clade_engine::NETWORK_SCHEMA.into();
    log.manifest.engine = 2;
    let mut second = log.events[0].clone();
    let Event::Claim { epoch, .. } = second.event else {
        panic!("claim expected")
    };
    let mut release = cancel(second.at, 1);
    release.event = Event::Release { epoch };
    log.events.push(release);
    second.id = "repeated".to_string().try_into().unwrap();
    second.expected_seq = 2;
    assert_refused(&log, second, Refusal::StaleAttempt);
}

fn cancel(at: u64, seq: u64) -> Delivery {
    Delivery {
        at,
        source: "controller".to_owned().try_into().unwrap(),
        id: "stop".to_owned().try_into().unwrap(),
        role: RoleId::Coordinator,
        expected_seq: seq,
        event: Event::Cancel {},
    }
}

/// A refusal records the input but changes neither authority nor intent.
fn assert_refused(log: &Log, input: Delivery, refusal: Refusal) {
    let mut extended = log.clone();
    extended.events.push(input);
    let mut actual = replay(&extended).unwrap();
    let decision = actual.decisions.pop().unwrap();
    assert_eq!(decision.outcome, Outcome::Rejected(refusal));
    assert_eq!(decision.seq, actual.seq);
    assert_eq!(actual, replay(log).unwrap());
}

#[test]
fn ready_and_frozen_versions_do_not_depend_on_the_machine() {
    let log = prefix(0);
    let start = replay(&log).unwrap();
    assert_eq!(start.seq, 0);
    assert_eq!(start.state, Phase::Ready);
    assert_eq!(start.manifest, log.manifest);
    for field in ["definition", "engine", "policy"] {
        let mut changed = serde_json::to_value(&log).unwrap();
        changed["manifest"][field] = json!(2);
        let newer: Log = serde_json::from_value(changed).unwrap();
        assert_eq!(replay(&newer), Err(LogError::UnsupportedVersion));
    }
    let mut changed = log.clone();
    changed.schema = "clade.replay.v2".into();
    assert_eq!(replay(&changed), Err(LogError::UnsupportedVersion));
    changed = log.clone();
    changed.manifest.plan.id = changed.manifest.design.id.clone();
    assert_eq!(replay(&changed), Err(LogError::InvalidManifest));
    assert_eq!(replay(&log).unwrap(), start);
}

#[test]
fn invalid_id_numbers_fields_and_kinds_are_not_coerced() {
    let template: Value = serde_json::from_str(ALL).unwrap();
    for (pointer, bad) in [
        ("/manifest/workspace", json!("")),
        ("/manifest/run", json!("r".repeat(129))),
        ("/manifest/repository", json!("two words")),
        ("/manifest/design/id", json!("DES/35")),
        ("/manifest/design/revision", json!(0)),
        ("/manifest/pr", json!(-1)),
        ("/events/0/event/attempt", json!(0)),
        ("/events/0/event/epoch", json!(0)),
        ("/events/0/role", json!("admin")),
        ("/events/0/event/kind", json!("approve")),
        ("/events/2/event/target/action", json!(null)),
        ("/events/0/event", json!({"kind":"cancel", "extra":false})),
    ] {
        let mut input = template.clone();
        *input.pointer_mut(pointer).unwrap() = bad;
        assert!(serde_json::from_value::<Log>(input).is_err(), "{pointer}");
    }
    let mut input = template;
    input["manifest"]["run"] = json!("a".repeat(128));
    assert!(serde_json::from_value::<Log>(input).is_ok());
    assert!(
        serde_json::from_str::<Log>(&ALL.replace("\"at\": 10", "\"at\": 10, \"at\": 11")).is_err()
    );
}

#[test]
fn every_duplicate_including_late_delivery_reuses_first_decision() {
    let original = prefix(5);
    let expected = replay(&original).unwrap();
    for index in 0..original.events.len() {
        let mut log = original.clone();
        log.duplicate(index as u64).unwrap();
        let mut report = replay(&log).unwrap();
        assert_eq!(
            report.decisions.remove(index + 1).outcome,
            Outcome::Duplicate(index)
        );
        assert_eq!(report, expected);
    }
    let mut log = original;
    let mut late = log.events[0].clone();
    late.at = u64::MAX;
    log.events.push(late.clone());
    let mut actual = replay(&log).unwrap();
    assert_eq!(
        actual.decisions.pop().unwrap().outcome,
        Outcome::Duplicate(0)
    );
    assert_eq!(actual, expected);
    late.expected_seq = 5;
    assert_refused(&log, late, Refusal::EventIdConflict);
}

#[test]
fn cache_refusal_and_reject_id_reuse_with_changed_content_or_role() {
    let mut log = prefix(2);
    let mut premature = log.events.remove(1);
    premature.at = 1;
    log.events.insert(0, premature.clone());
    premature.at = 20;
    log.events.push(premature.clone());
    let report = replay(&log).unwrap();
    assert_eq!(
        report.decisions[0].outcome,
        Outcome::Rejected(Refusal::OutOfOrder)
    );
    assert_eq!(report.decisions[2].outcome, Outcome::Duplicate(0));
    assert_eq!(report.seq, 1);
    let mut changed = premature.clone();
    changed.role = RoleId::Coordinator;
    assert_refused(&log, changed, Refusal::EventIdConflict);
    premature.event = Event::Cancel {};
    assert_refused(&log, premature, Refusal::EventIdConflict);
}

#[test]
fn simulated_clock_has_a_half_open_lease_and_stable_delay_order() {
    let mut log = prefix(2);
    log.delay(1, nz(9)).unwrap();
    assert_eq!(replay(&log).unwrap().seq, 2);
    log.delay(1, nz(1)).unwrap();
    let expired = log.events.pop().unwrap();
    assert_refused(&log, expired, Refusal::LeaseExpired);
    let mut claim = log.events.pop().unwrap();
    claim.at = 30;
    assert_refused(&log, claim, Refusal::LeaseExpired);

    let mut reordered = prefix(3);
    reordered.delay(1, nz(1)).unwrap();
    let report = replay(&reordered).unwrap();
    assert_eq!(
        report.decisions[1].outcome,
        Outcome::Rejected(Refusal::OutOfOrder)
    );
    assert_eq!(report.decisions[2].outcome, Outcome::Accepted);
    assert!(report.intents.is_empty());
}

#[test]
fn invalid_injections_are_atomic_and_cannot_fix_a_regressing_clock() {
    let mut log = prefix(2);
    let before = log.clone();
    assert_eq!(log.duplicate(2), Err(LogError::InvalidInjection));
    assert_eq!(log.delay(0, nz(u64::MAX)), Err(LogError::InvalidInjection));
    assert_eq!(log, before);
    log.events[1].at = 9;
    assert_eq!(log.delay(1, nz(5)), Err(LogError::ClockRegression));
    assert_eq!(replay(&log), Err(LogError::ClockRegression));
}

#[test]
fn same_event_id_from_another_source_competes_but_cannot_steal_the_lease() {
    let mut log = prefix(1);
    let mut a = log.events[0].clone();
    a.source = "A".to_owned().try_into().unwrap();
    assert_refused(&log, a.clone(), Refusal::OutOfOrder);
    a.expected_seq = 1;
    assert_refused(&log, a.clone(), Refusal::LeaseBusy);
    a.at = 30;
    for (id, fence) in [(2, 13), (3, 12)] {
        a.event = Event::Claim {
            attempt: AttemptId(nz(id)),
            epoch: nz(fence),
            until: 50,
        };
        assert_refused(&log, a.clone(), Refusal::StaleAttempt);
    }
    a.event = Event::Claim {
        attempt: AttemptId(nz(3)),
        epoch: nz(13),
        until: 50,
    };
    log.events.push(a.clone());

    let mut submit = prefix(2).events.pop().unwrap();
    submit.at = 31;
    submit.expected_seq = 2;
    assert_refused(&log, submit.clone(), Refusal::StaleAttempt);
    let mut current = submit.clone();
    current.source = a.source;
    if let Event::Submit { attempt, epoch, .. } = &mut current.event {
        *attempt = AttemptId(nz(3));
        *epoch = nz(13);
    }
    submit.event = current.event.clone();
    assert_refused(&log, submit, Refusal::StaleAttempt);
    log.events.push(current);
    assert_eq!(replay(&log).unwrap().seq, 3);
}

#[test]
fn binding_and_authority_are_checked_before_accepting_work() {
    let mut log = prefix(2);
    let mut submit = log.events.pop().unwrap();
    let mut wrong_role = submit.clone();
    wrong_role.role = RoleId::Coordinator;
    assert_refused(&log, wrong_role, Refusal::WrongRole);
    for (id, fence) in [(1, 12), (2, 11)] {
        let mut stale = submit.clone();
        if let Event::Submit { attempt, epoch, .. } = &mut stale.event {
            *attempt = AttemptId(nz(id));
            *epoch = nz(fence);
        }
        assert_refused(&log, stale, Refusal::StaleAttempt);
    }
    let page: Log = serde_json::from_str(PAGE).unwrap();
    let mut old_design = submit.clone();
    if let Event::Submit { design, .. } = &mut old_design.event {
        *design = page.manifest.design;
    }
    assert_refused(&log, old_design, Refusal::StaleBinding);
    if let Event::Submit { generation, .. } = &mut submit.event {
        *generation = page.manifest.generation;
    }
    assert_refused(&log, submit, Refusal::StaleBinding);
    let mut stale_revoke = page.events[1].clone();
    stale_revoke.at = 20;
    assert_refused(&log, stale_revoke, Refusal::StaleBinding);
}

#[test]
fn invalidation_blocks_merge_even_if_submission_already_succeeded() {
    let mut log = prefix(3);
    let mut merge = log.events.pop().unwrap();
    let mut revoke = cancel(21, 2);
    revoke.event = Event::Invalidate { generation: nz(6) };
    log.events.push(revoke);
    merge.expected_seq = 3;
    assert_refused(&log, merge, Refusal::StaleBinding);
    assert!(replay(&log).unwrap().intents.is_empty());
}

#[test]
fn cancel_before_dispatch_prevents_any_intent() {
    let mut log = prefix(2);
    let mut submit = log.events.pop().unwrap();
    log.events.push(cancel(11, 1));
    submit.expected_seq = 2;
    assert_refused(&log, submit, Refusal::Cancelled);
    let report = replay(&log).unwrap();
    assert!(report.intents.is_empty());
    assert_eq!(report.pending, None);
}

#[test]
fn stop_after_dispatch_keeps_one_check_and_only_records_matching_facts() {
    for n in [3, 4] {
        let mut log = prefix(n);
        let mut stop = cancel(23, n as u64);
        let reason = if n == 4 {
            stop.event = Event::Invalidate { generation: nz(6) };
            Stop::Invalidated { generation: nz(6) }
        } else {
            Stop::Cancelled
        };
        log.events.push(stop);
        let report = replay(&log).unwrap();
        let target = report.pending.unwrap();
        assert_eq!(report.intents.len(), 2);
        assert_eq!(report.intents[1].command, Command::CheckMerge(target));

        let mut receipt = prefix(5).events.pop().unwrap();
        receipt.expected_seq = report.seq;
        let mut wrong = receipt.clone();
        if let Event::Confirmed { target, .. } = &mut wrong.event {
            target.pr = nz(13);
        }
        assert_refused(&log, wrong, Refusal::TargetMismatch);
        log.events.push(receipt);
        let recorded = replay(&log).unwrap();
        assert_eq!(
            recorded.state,
            Phase::Stopped {
                reason,
                pending: None,
                observed_commit: Some("m2".to_owned().try_into().unwrap()),
            }
        );
        assert!(recorded.pending.is_none());
        assert_eq!(report.intents, recorded.intents);
    }
}

#[test]
fn merge_and_receipt_require_the_exact_target() {
    let base: Value = serde_json::from_str(ALL).unwrap();
    for index in 2..=4 {
        for (key, value) in [
            ("repository", json!("other")),
            ("head", json!("h1")),
            ("pr", json!(13)),
            ("action", json!("other")),
        ] {
            if index == 2 && key == "action" {
                continue; // First merge establishes this action ID.
            }
            let mut changed = base.clone();
            changed["events"][index]["event"]["target"][key] = value;
            let log: Log = serde_json::from_value(changed).unwrap();
            assert_refused(
                &prefix(index),
                log.events[index].clone(),
                Refusal::TargetMismatch,
            );
        }
    }
}

#[test]
fn direct_confirmation_is_terminal_and_unexpected_events_cannot_merge_again() {
    let mut log = prefix(3);
    let mut another = log.events[2].clone();
    another.id = "new".to_owned().try_into().unwrap();
    another.expected_seq = 3;
    assert_refused(&log, another, Refusal::InvalidTransition);
    let mut receipt = prefix(5).events.pop().unwrap();
    receipt.expected_seq = 3;
    log.events.push(receipt);
    let report = replay(&log).unwrap();
    assert!(matches!(report.state, Phase::Succeeded { .. }));
    assert!(report.pending.is_none());
    assert_eq!(report.intents.len(), 1);
    assert_refused(&log, cancel(30, 4), Refusal::AlreadySucceeded);
}

#[test]
fn v1_refusal_names_are_stable() {
    for (reason, name) in [
        (Refusal::EventIdConflict, "event_id_conflict"),
        (Refusal::WrongRole, "wrong_role"),
        (Refusal::OutOfOrder, "out_of_order"),
        (Refusal::InvalidTransition, "invalid_transition"),
        (Refusal::LeaseBusy, "lease_busy"),
        (Refusal::LeaseExpired, "lease_expired"),
        (Refusal::StaleAttempt, "stale_attempt"),
        (Refusal::StaleBinding, "stale_binding"),
        (Refusal::TargetMismatch, "target_mismatch"),
        (Refusal::Cancelled, "cancelled"),
        (Refusal::AlreadySucceeded, "already_succeeded"),
    ] {
        let outcome = serde_json::to_value(Outcome::Rejected(reason)).unwrap();
        assert_eq!(outcome, json!({"rejected":name}));
    }
}
