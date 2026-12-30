-- Additive migration from the M1 schema. Called under the migration lock.
-- Fence legacy online readers, not just writers. All DDL and the version
-- change roll back together if historical backfill fails.
ALTER TABLE clade.installation DROP CONSTRAINT installation_version_check;
ALTER TABLE clade.installation DISABLE TRIGGER immutable_installation;
UPDATE clade.installation SET version=2 WHERE version=1;
ALTER TABLE clade.installation ENABLE TRIGGER immutable_installation;
ALTER TABLE clade.installation ADD CONSTRAINT installation_version_check CHECK(version=2);
ALTER TABLE clade.workspaces ADD COLUMN access_epoch bigint NOT NULL DEFAULT 0;
ALTER TABLE clade.inbox ADD COLUMN access_epoch bigint NOT NULL DEFAULT 0;
LOCK TABLE clade.revisions IN SHARE ROW EXCLUSIVE MODE;
CREATE TABLE clade.outlines (
    workspace text, doc text, rev bigint, outline jsonb NOT NULL,
    digest text NOT NULL, restored_from bigint, rules integer NOT NULL DEFAULT 1,
    PRIMARY KEY (workspace,doc,rev),
    FOREIGN KEY (workspace,doc,rev) REFERENCES clade.revisions,
    FOREIGN KEY (workspace,doc,restored_from) REFERENCES clade.revisions,
    CHECK (restored_from < rev)
);
CREATE TRIGGER immutable_outline BEFORE UPDATE OR DELETE ON clade.outlines
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();
CREATE TABLE clade.comments (
    workspace text, doc text NOT NULL, rev bigint NOT NULL,
    seq bigint GENERATED ALWAYS AS IDENTITY, anchor jsonb NOT NULL,
    author name NOT NULL DEFAULT current_user, created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY (workspace,seq),
    FOREIGN KEY (workspace,doc,rev) REFERENCES clade.outlines
);
CREATE INDEX comments_by_doc ON clade.comments(workspace,doc,seq);
CREATE TRIGGER immutable_comment BEFORE UPDATE OR DELETE ON clade.comments
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();
-- A coalescing, transactional reindex queue. Rebuilding never edits a live table.
CREATE TABLE clade.catalog (
    workspace text PRIMARY KEY REFERENCES clade.workspaces,
    generation bigint NOT NULL DEFAULT 0,
    indexed bigint, active text, model text, blocks jsonb, postings jsonb
);
CREATE FUNCTION clade.mark_dirty() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO clade.catalog(workspace,generation) VALUES(NEW.workspace,1)
    ON CONFLICT (workspace) DO UPDATE SET generation=clade.catalog.generation+1;
    RETURN NEW;
END $$;
CREATE TRIGGER revision_dirty AFTER INSERT ON clade.outlines
    FOR EACH ROW EXECUTE FUNCTION clade.mark_dirty();
CREATE TABLE clade.comment_locations (
    workspace text, seq bigint, doc text NOT NULL, rev bigint,
    location jsonb NOT NULL,
    PRIMARY KEY (workspace,seq,rev),
    FOREIGN KEY (workspace,seq) REFERENCES clade.comments,
    FOREIGN KEY (workspace,doc,rev) REFERENCES clade.outlines
);
CREATE TRIGGER immutable_location BEFORE UPDATE OR DELETE ON clade.comment_locations
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();

-- The single-role M2 installation can quarantine a repository independently
-- of the workspace. People, grants and approval policies remain M3.
CREATE TABLE clade.repository_holds (
    workspace text REFERENCES clade.workspaces, repository text,
    PRIMARY KEY(workspace,repository)
);
CREATE FUNCTION clade.change_access() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    ws text;
BEGIN
    IF TG_OP='UPDATE' THEN RAISE EXCEPTION 'Replace a hold with delete and insert'; END IF;
    ws := CASE WHEN TG_OP='DELETE' THEN OLD.workspace ELSE NEW.workspace END;
    UPDATE clade.workspaces SET access_epoch=access_epoch+1 WHERE workspace=ws;
    UPDATE clade.catalog SET generation=generation+1 WHERE workspace=ws;
    IF TG_OP='DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER access_change BEFORE INSERT OR UPDATE OR DELETE ON clade.repository_holds
    FOR EACH ROW EXECUTE FUNCTION clade.change_access();

-- Repository affiliation is immutable. Workflow plans inherit the repository
-- of their precise design reference. Imported notes and ideas are workspace-wide.
CREATE VIEW clade.visible_documents AS
    SELECT d.* FROM clade.documents d
    JOIN clade.revisions first_rev ON (first_rev.workspace,first_rev.doc,first_rev.rev)=(d.workspace,d.doc,1)
    LEFT JOIN clade.revisions design ON first_rev.snapshot->>'kind'='plan'
        AND design.workspace=d.workspace AND design.doc=first_rev.snapshot#>>'{design,id}'
        AND design.rev=(first_rev.snapshot#>>'{design,revision}')::bigint
    WHERE NOT EXISTS (
        SELECT 1 FROM clade.repository_holds h WHERE h.workspace=d.workspace
        AND h.repository=coalesce(first_rev.snapshot->>'repository',design.snapshot->>'repository')
    );

-- Track generations before the first external write. Abandoned builds can be
-- fenced off by the next sweep and cannot subsequently become active.
CREATE TABLE clade.index_builds (
    workspace text REFERENCES clade.workspaces,
    name text NOT NULL CHECK (name ~ '^m2_[0-9a-f]{32}$'),
    started timestamptz NOT NULL DEFAULT clock_timestamp(),
    swept_at timestamptz,
    published boolean NOT NULL DEFAULT false,
    disposable boolean NOT NULL DEFAULT false,
    PRIMARY KEY(workspace,name)
);
