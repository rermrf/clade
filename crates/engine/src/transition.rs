use crate::{AttemptId, CommitId, Delivery, Event, Manifest, RoleId, SourceId, Target};
use serde::Serialize;
use std::num::NonZeroU64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    EventIdConflict,
    WrongRole,
    OutOfOrder,
    InvalidTransition,
    LeaseBusy,
    LeaseExpired,
    StaleAttempt,
    StaleBinding,
    TargetMismatch,
    Cancelled,
    AlreadySucceeded,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    Cancelled,
    Invalidated { generation: NonZeroU64 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Phase {
    Ready,
    Leased {
        owner: SourceId,
        attempt: AttemptId,
        epoch: NonZeroU64,
        until: u64,
    },
    Submitted {
        head: CommitId,
    },
    Merging {
        target: Target,
    },
    Reconciling {
        target: Target,
    },
    Succeeded {
        commit: CommitId,
    },
    Stopped {
        reason: Stop,
        pending: Option<Target>,
        observed_commit: Option<CommitId>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    Merge(Target),
    CheckMerge(Target),
}

type Transition = Result<(Phase, Option<Command>), Refusal>;

impl Phase {
    pub fn pending(&self) -> Option<&Target> {
        match self {
            Self::Reconciling { target } => Some(target),
            Self::Stopped { pending, .. } => pending.as_ref(),
            _ => None,
        }
    }

    fn stop(&self, reason: Stop) -> (Self, Option<Command>) {
        // A stop revokes authority; it cannot undo a possibly dispatched merge.
        let (pending, command) = match self {
            Self::Merging { target } => (
                Some(target.clone()),
                Some(Command::CheckMerge(target.clone())),
            ),
            _ => (self.pending().cloned(), None),
        };
        (
            Self::Stopped {
                reason,
                pending,
                observed_commit: None,
            },
            command,
        )
    }
}

impl Event {
    fn required_role(&self) -> RoleId {
        match self {
            Self::Claim { .. } | Self::Submit { .. } | Self::Renew { .. } => RoleId::Executor,
            Self::Release { .. } => RoleId::Coordinator,
            Self::MergeRequested { .. } | Self::Invalidate { .. } | Self::Cancel {} => {
                RoleId::Coordinator
            }
            Self::ResponseLost { .. } | Self::Confirmed { .. } => RoleId::Provider,
        }
    }
}

pub(crate) fn advance(m: &Manifest, phase: &Phase, seq: u64, d: &Delivery) -> Transition {
    if d.role != d.event.required_role() {
        return Err(Refusal::WrongRole);
    }
    if d.expected_seq != seq {
        return Err(Refusal::OutOfOrder);
    }
    match (phase, &d.event) {
        // A matching receipt can clear an uncertainty, never resume a stopped run.
        (
            Phase::Stopped {
                reason,
                pending: Some(expected),
                ..
            },
            Event::Confirmed { target, commit },
        ) => {
            if target != expected {
                return Err(Refusal::TargetMismatch);
            }
            Ok((
                Phase::Stopped {
                    reason: reason.clone(),
                    pending: None,
                    observed_commit: Some(commit.clone()),
                },
                None,
            ))
        }
        (Phase::Stopped { reason, .. }, _) => Err(match reason {
            Stop::Cancelled => Refusal::Cancelled,
            Stop::Invalidated { .. } => Refusal::StaleBinding,
        }),
        (Phase::Succeeded { .. }, _) => Err(Refusal::AlreadySucceeded),
        (_, Event::Cancel {}) => Ok(phase.stop(Stop::Cancelled)),
        (
            Phase::Leased {
                owner,
                attempt,
                epoch,
                until,
            },
            Event::Renew {
                attempt: sent,
                epoch: fence,
                until: end,
            },
        ) => {
            if owner != &d.source || attempt != sent || epoch != fence {
                return Err(Refusal::StaleAttempt);
            }
            if d.at >= *until || end <= until {
                return Err(Refusal::LeaseExpired);
            }
            Ok((
                Phase::Leased {
                    owner: owner.clone(),
                    attempt: *attempt,
                    epoch: *epoch,
                    until: *end,
                },
                None,
            ))
        }
        (Phase::Leased { epoch, .. }, Event::Release { epoch: fence }) => {
            if epoch != fence {
                return Err(Refusal::StaleAttempt);
            }
            Ok((Phase::Ready, None))
        }
        (_, Event::Invalidate { generation }) => {
            if *generation <= m.generation {
                return Err(Refusal::StaleBinding);
            }
            Ok(phase.stop(Stop::Invalidated {
                generation: *generation,
            }))
        }
        (
            Phase::Ready | Phase::Leased { .. },
            Event::Claim {
                attempt,
                epoch,
                until,
            },
        ) => {
            if *until <= d.at {
                return Err(Refusal::LeaseExpired);
            }
            if let Phase::Leased {
                attempt: previous,
                epoch: fence,
                until: end,
                ..
            } = phase
            {
                if d.at < *end {
                    return Err(Refusal::LeaseBusy);
                }
                if attempt <= previous || epoch <= fence {
                    return Err(Refusal::StaleAttempt);
                }
            }
            Ok((
                Phase::Leased {
                    owner: d.source.clone(),
                    attempt: *attempt,
                    epoch: *epoch,
                    until: *until,
                },
                None,
            ))
        }
        (
            Phase::Leased {
                owner,
                attempt,
                epoch,
                until,
            },
            Event::Submit {
                attempt: sent,
                epoch: fence,
                design,
                generation,
                head,
            },
        ) => {
            if &d.source != owner || attempt != sent || epoch != fence {
                return Err(Refusal::StaleAttempt);
            }
            if d.at >= *until {
                return Err(Refusal::LeaseExpired);
            }
            if *design != m.design || *generation != m.generation {
                return Err(Refusal::StaleBinding);
            }
            Ok((Phase::Submitted { head: head.clone() }, None))
        }
        (Phase::Submitted { head }, Event::MergeRequested { target }) => {
            if target.repository != m.repository || target.pr != m.pr || &target.head != head {
                return Err(Refusal::TargetMismatch);
            }
            Ok((
                Phase::Merging {
                    target: target.clone(),
                },
                Some(Command::Merge(target.clone())),
            ))
        }
        (Phase::Merging { target: expected }, Event::ResponseLost { target }) => {
            if target != expected {
                return Err(Refusal::TargetMismatch);
            }
            Ok((
                Phase::Reconciling {
                    target: target.clone(),
                },
                Some(Command::CheckMerge(target.clone())),
            ))
        }
        (
            Phase::Merging { target: expected } | Phase::Reconciling { target: expected },
            Event::Confirmed { target, commit },
        ) => {
            if target != expected {
                return Err(Refusal::TargetMismatch);
            }
            Ok((
                Phase::Succeeded {
                    commit: commit.clone(),
                },
                None,
            ))
        }
        _ => Err(Refusal::InvalidTransition),
    }
}
