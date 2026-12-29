use clade_engine::fixed::{Binding, Scope};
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

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Content {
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
