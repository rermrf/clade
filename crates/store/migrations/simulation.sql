-- Only created for a simulation installation. The fake provider commits
-- independently; a local run transition cannot roll its effects back.
CREATE TABLE clade.simulated_remote (
    workspace text, repository text, pr bigint,
    target jsonb NOT NULL, merge_commit text NOT NULL,
    PRIMARY KEY (workspace,repository,pr)
);
