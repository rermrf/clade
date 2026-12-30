use clade_engine::fixed::{Binding, Scope};
use clade_engine::sections::Kind;
use clade_engine::{CommitId, DocumentId, DocumentRef, EventId, RepositoryId, RunId, SourceId};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU64;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub request_id: EventId,
    pub command: Mutation,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Mutation {
    RequestRelease {
        run: RunId,
        action: clade_engine::delivery::Action,
        ttl_seconds: u32,
    },
    Schedule {
        run: RunId,
        capability: clade_engine::device::Capability,
        budget_seconds: u32,
        attempts: u8,
    },
    Control {
        run: RunId,
        epoch: i64,
        action: clade_engine::device::Control,
    },
    DisableDevice {
        device: SourceId,
    },
    Workflow {
        base_rev: u64,
        yaml: String,
    },
    Propose {
        plan: DocumentRef,
        previous: u64,
        target: ReviewTarget,
    },
    Reindex {},
    /// Historical imports are notes, never workflow approvals.
    #[serde(skip_deserializing)]
    Import {
        files: Vec<SourceFile>,
        digest: String,
    },
    Page {
        id: DocumentId,
        class: Kind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repository: Option<RepositoryId>,
        body: String,
    },
    Replace {
        id: DocumentId,
        base_rev: NonZeroU64,
        body: String,
        confirm_rewrite: bool,
    },
    PatchSection {
        id: DocumentId,
        base_rev: NonZeroU64,
        sid: String,
        body: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        confirm_rewrite: Option<bool>,
    },
    Restore {
        id: DocumentId,
        base_rev: NonZeroU64,
        revision: NonZeroU64,
    },
    Comment {
        document: DocumentRef,
        sid: String,
        offset: usize,
        quote: String,
        message: String,
    },
    Idea {
        id: DocumentId,
        body: String,
        origin: String,
        distinct_from: Vec<DocumentRef>,
        reason: String,
    },
    Design {
        id: DocumentId,
        idea: DocumentRef,
        repository: RepositoryId,
        draft: Draft,
    },
    Patch {
        id: DocumentId,
        base_rev: NonZeroU64,
        draft: Draft,
    },
    Amend {
        id: DocumentId,
        base_rev: NonZeroU64,
        draft: Draft,
    },
    Plan {
        id: DocumentId,
        base_rev: u64,
        design: DocumentRef,
        body: String,
    },
    Start {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approval: Option<Permit>,
        run: RunId,
        plan: DocumentRef,
        path: String,
        base: CommitId,
        pr: NonZeroU64,
        executor: SourceId,
    },
    Reconcile {
        run: RunId,
    },
    Reclaim {
        run: RunId,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub body: String,
    pub paths: Vec<String>,
    pub scope: Scope,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Query {
    Pending {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<EventId>,
    },
    Delivery {
        run: RunId,
    },
    Devices {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after: Option<SourceId>,
    },
    Execution {
        run: RunId,
    },
    Review {
        plan: DocumentId,
    },
    Outline {
        document: DocumentRef,
    },
    Read {
        document: DocumentRef,
        sid: String,
    },
    Export {
        document: DocumentRef,
    },
    Comments {
        id: DocumentId,
        after: u64,
    },
    Lineage {
        document: DocumentRef,
    },
    Search {
        term: String,
        mode: SearchMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        context: Option<PathContext>,
    },
    Ideas {
        term: String,
    },
    Show {
        document: DocumentRef,
    },
    Context {
        repository: RepositoryId,
        path: String,
    },
    Inspect {
        run: RunId,
    },
    Audit {
        after: u64,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReviewTarget {
    pub base: CommitId,
    pub head: CommitId,
    pub environment: EventId,
    pub pr: NonZeroU64,
    pub path: String,
    pub risk: String,
    pub cost: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permit {
    pub serial: NonZeroU64,
    pub head: CommitId,
    pub environment: EventId,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Content {
    Page {
        class: Kind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repository: Option<RepositoryId>,
        origin: Option<String>,
        body: String,
    },
    Idea {
        body: String,
        origin: String,
        distinct_from: Vec<DocumentRef>,
        reason: String,
    },
    Design {
        idea: DocumentRef,
        repository: RepositoryId,
        draft: Draft,
    },
    Plan {
        body: String,
        design: DocumentRef,
        generation: NonZeroU64,
    },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Task {
    Review {
        binding: Binding,
    },
    Execute {
        run: RunId,
    },
    Submit {
        run: RunId,
        head: CommitId,
        owner: SourceId,
        attempt: clade_engine::AttemptId,
        epoch: NonZeroU64,
        binding: Binding,
    },
    Verify {
        run: RunId,
        head: CommitId,
        csv: String,
    },
    Dispatch {
        run: RunId,
    },
    Lost {
        run: RunId,
    },
    Check {
        run: RunId,
    },
}

#[derive(Debug, Serialize)]
pub struct SourceFile {
    pub path: String,
    pub body: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SearchMode {
    Text,
    Vector,
    Hybrid,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathContext {
    pub repository: RepositoryId,
    pub path: String,
}

impl Content {
    pub fn body(&self) -> &str {
        match self {
            Content::Design { draft, .. } => &draft.body,
            Content::Plan { body, .. }
            | Content::Idea { body, .. }
            | Content::Page { body, .. } => body,
        }
    }
}
