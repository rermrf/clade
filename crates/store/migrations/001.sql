-- M1 bootstrap. Run in a new database, within the caller's transaction.
CREATE SCHEMA clade;
CREATE TABLE clade.installation (
    singleton boolean PRIMARY KEY CHECK (singleton),
    version integer NOT NULL CHECK (version = 1),
    simulation boolean NOT NULL
);
CREATE TABLE clade.workspaces (
    workspace text PRIMARY KEY,
    owner_name name NOT NULL DEFAULT current_user
);
CREATE TABLE clade.documents (
    workspace text REFERENCES clade.workspaces,
    doc text, head bigint NOT NULL CHECK (head > 0),
    generation bigint NOT NULL CHECK (generation > 0),
    effective bigint CHECK (effective > 0 AND effective <= head),
    PRIMARY KEY (workspace, doc)
);
CREATE TABLE clade.revisions (
    workspace text, doc text, rev bigint CHECK (rev > 0),
    parent bigint, snapshot jsonb NOT NULL,
    author name NOT NULL DEFAULT current_user,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (workspace, doc, rev),
    FOREIGN KEY (workspace, doc) REFERENCES clade.documents,
    FOREIGN KEY (workspace, doc, parent) REFERENCES clade.revisions,
    CHECK ((rev = 1 AND parent IS NULL) OR (rev > 1 AND parent IS NOT NULL AND parent = rev - 1))
);
ALTER TABLE clade.documents
    ADD FOREIGN KEY (workspace,doc,head) REFERENCES clade.revisions DEFERRABLE INITIALLY DEFERRED,
    ADD FOREIGN KEY (workspace,doc,effective) REFERENCES clade.revisions DEFERRABLE INITIALLY DEFERRED;
CREATE TABLE clade.approvals (
    workspace text, plan text, rev bigint,
    design text NOT NULL, design_rev bigint NOT NULL, generation bigint NOT NULL,
    reviewer text NOT NULL, approved_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (workspace, plan, rev),
    FOREIGN KEY (workspace, plan, rev) REFERENCES clade.revisions,
    FOREIGN KEY (workspace, design, design_rev) REFERENCES clade.revisions
);
CREATE TABLE clade.runs (
    workspace text, run text, plan text NOT NULL, plan_rev bigint NOT NULL,
    design text NOT NULL, design_rev bigint NOT NULL,
    snapshot jsonb NOT NULL,
    PRIMARY KEY (workspace, run),
    FOREIGN KEY (workspace, plan, plan_rev) REFERENCES clade.approvals,
    FOREIGN KEY (workspace, design, design_rev) REFERENCES clade.revisions
);
CREATE TABLE clade.inbox (
    workspace text REFERENCES clade.workspaces, request_id text,
    payload jsonb NOT NULL, result jsonb NOT NULL,
    PRIMARY KEY (workspace, request_id)
);
CREATE TABLE clade.audit (
    workspace text REFERENCES clade.workspaces, seq bigint GENERATED ALWAYS AS IDENTITY,
    request_id text NOT NULL, actor name NOT NULL DEFAULT current_user,
    event jsonb NOT NULL, result jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (workspace, seq)
);
CREATE TABLE clade.outbox (
    workspace text REFERENCES clade.workspaces, id bigint GENERATED ALWAYS AS IDENTITY,
    cause text NOT NULL, task jsonb NOT NULL, result jsonb, completed_by text,
    PRIMARY KEY (workspace, id),
    FOREIGN KEY (workspace, cause) REFERENCES clade.inbox DEFERRABLE INITIALLY DEFERRED,
    FOREIGN KEY (workspace, completed_by) REFERENCES clade.inbox DEFERRABLE INITIALLY DEFERRED,
    CHECK ((result IS NULL) = (completed_by IS NULL))
);
CREATE INDEX ready_tasks ON clade.outbox(workspace,id) WHERE result IS NULL;
CREATE TABLE clade.actions (
    workspace text, run text, repository text NOT NULL, pr bigint NOT NULL,
    head text NOT NULL, target jsonb NOT NULL, confirmed text,
    PRIMARY KEY (workspace, run),
    UNIQUE (workspace, repository, pr, head),
    FOREIGN KEY (workspace,run) REFERENCES clade.runs
);

-- Guard against accidental in-place edits by future application code.
-- The database owner is still trusted; this is not a tamper-proof ledger.
CREATE FUNCTION clade.append_only() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'Clade history is append-only' USING ERRCODE='55000';
END $$;
CREATE TRIGGER immutable_revision BEFORE UPDATE OR DELETE ON clade.revisions
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();
CREATE TRIGGER immutable_approval BEFORE UPDATE OR DELETE ON clade.approvals
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();
CREATE TRIGGER immutable_audit BEFORE UPDATE OR DELETE ON clade.audit
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();
CREATE TRIGGER immutable_installation BEFORE UPDATE OR DELETE ON clade.installation
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();
