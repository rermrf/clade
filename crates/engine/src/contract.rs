use serde::{Deserialize, Serialize};
use std::num::NonZeroU64;

pub const SCHEMA: &str = "clade.replay.v1";
pub const NETWORK_SCHEMA: &str = "clade.replay.v2";

// Identity is exact: reject whitespace and ambiguous delimiters instead of
// normalising different external identifiers to the same key.
macro_rules! text_id {
    ($($name:ident),+ $(,)?) => {$(
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
        #[serde(try_from = "String")]
        pub struct $name(String);

        impl $name {
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = &'static str;

            fn try_from(value: String) -> Result<Self, Self::Error> {
                if (1..=128).contains(&value.len())
                    && value.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                {
                    Ok(Self(value))
                } else {
                    Err(concat!("invalid ", stringify!($name)))
                }
            }
        }
    )+};
}

text_id!(
    WorkspaceId,
    DocumentId,
    RepositoryId,
    RunId,
    ActionId,
    SourceId,
    EventId,
    CommitId,
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Revision(pub NonZeroU64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
pub struct AttemptId(pub NonZeroU64);

/// Fixture roles describe simulated provenance, not authenticated callers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RoleId {
    Executor,
    Coordinator,
    Provider,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentRef {
    pub id: DocumentId,
    pub revision: Revision,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub workspace: WorkspaceId,
    pub run: RunId,
    pub definition: u32,
    pub engine: u32,
    pub policy: u32,
    pub design: DocumentRef,
    pub generation: NonZeroU64,
    pub plan: DocumentRef,
    pub repository: RepositoryId,
    pub pr: NonZeroU64,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub action: ActionId,
    pub repository: RepositoryId,
    pub pr: NonZeroU64,
    pub head: CommitId,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Event {
    Renew {
        attempt: AttemptId,
        epoch: NonZeroU64,
        until: u64,
    },
    Release {
        epoch: NonZeroU64,
    },
    Claim {
        attempt: AttemptId,
        epoch: NonZeroU64,
        until: u64,
    },
    Submit {
        attempt: AttemptId,
        epoch: NonZeroU64,
        design: DocumentRef,
        generation: NonZeroU64,
        head: CommitId,
    },
    /// Input fact supplied by the fixture, not a real approval or CI check.
    MergeRequested {
        target: Target,
    },
    ResponseLost {
        target: Target,
    },
    Confirmed {
        target: Target,
        commit: CommitId,
    },
    Invalidate {
        generation: NonZeroU64,
    },
    Cancel {},
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Delivery {
    /// Receipt tick supplied by the simulated clock, not the sender's timestamp.
    pub at: u64,
    pub source: SourceId,
    pub id: EventId,
    pub role: RoleId,
    pub expected_seq: u64,
    pub event: Event,
}

/// Typed replay input. `Deserialize` is not a strict JSON file parser:
/// the CLI checks the v1 wire shape and size before calling the engine.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Log {
    pub schema: String,
    pub manifest: Manifest,
    pub events: Vec<Delivery>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LogError {
    UnsupportedVersion,
    InvalidManifest,
    ClockRegression,
    InvalidInjection,
}

impl Log {
    pub fn validate(&self) -> Result<(), LogError> {
        let m = &self.manifest;
        let legacy = self.schema == SCHEMA
            && m.engine == 1
            && !self
                .events
                .iter()
                .any(|e| matches!(e.event, Event::Renew { .. } | Event::Release { .. }));
        if !(legacy || self.schema == NETWORK_SCHEMA && m.engine == 2)
            || (m.definition, m.policy) != (1, 1)
        {
            return Err(LogError::UnsupportedVersion);
        }
        if m.design.id == m.plan.id {
            return Err(LogError::InvalidManifest);
        }
        if self.events.windows(2).any(|pair| pair[0].at > pair[1].at) {
            return Err(LogError::ClockRegression);
        }
        Ok(())
    }

    fn injection_index(&self, index: u64) -> Result<usize, LogError> {
        self.validate()?;
        usize::try_from(index)
            .ok()
            .filter(|&i| i < self.events.len())
            .ok_or(LogError::InvalidInjection)
    }

    pub fn duplicate(&mut self, index: u64) -> Result<(), LogError> {
        let index = self.injection_index(index)?;
        self.events.insert(index, self.events[index].clone());
        Ok(())
    }

    /// Move a delivery behind already scheduled events at the destination tick.
    pub fn delay(&mut self, index: u64, ticks: NonZeroU64) -> Result<(), LogError> {
        let index = self.injection_index(index)?;
        let at = self.events[index]
            .at
            .checked_add(ticks.get())
            .ok_or(LogError::InvalidInjection)?;
        let mut delayed = self.events.remove(index);
        delayed.at = at;
        let pos = self.events.partition_point(|other| other.at <= at);
        self.events.insert(pos, delayed);
        Ok(())
    }
}
