//! Device messages are requests, not trusted workflow events.
pub mod context;
use crate::{CommitId, EventId, RepositoryId, RunId, SourceId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    Codex,
    Prettier,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Edit,
    Review,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Capability {
    pub repository: RepositoryId,
    pub pool: SourceId,
    pub tool: Tool,
    pub mode: Mode,
    pub model: EventId,
    pub platform: EventId,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Control {
    Pause,
    Resume,
    Takeover,
    Cancel,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Fence {
    pub run: RunId,
    pub epoch: i64,
    pub instance: EventId,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Grant {
    pub fence: Fence,
    pub capability: Capability,
    pub base: CommitId,
    pub head: CommitId,
    pub path: String,
    pub instruction: String,
    pub remaining_ms: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: EventId,
    pub command: Operation,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    Poll { capability: Capability },
    Update { fence: Fence, change: Change },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    Heartbeat {},
    Recover {},
    Prepared {
        tree: EventId,
        head: CommitId,
    },
    Thread {
        thread: EventId,
    },
    Turn {
        turn: EventId,
    },
    Progress {
        item: EventId,
    },
    Failed {
        reason: Failure,
    },
    Submit {
        head: CommitId,
        digest: String,
        changed: bool,
        report: String,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    Preparation,
    Interrupted,
    Unknown,
    Timeout,
    Executor,
    Scope,
}

pub fn oid(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

impl Capability {
    pub fn valid(&self) -> bool {
        self.platform.as_str() == "linux-amd64"
            && match self.tool {
                Tool::Prettier => self.model.as_str() == "prettier-3.6.2",
                Tool::Codex => self
                    .model
                    .as_str()
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)),
            }
    }
}
