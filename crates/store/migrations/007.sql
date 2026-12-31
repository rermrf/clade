-- Administrator-owned policy input. No project command can populate this table.
-- Keep the original JSON text until the strict decoder has checked duplicate keys.
CREATE TABLE clade.project_registry (
    workspace text REFERENCES clade.workspaces, repo_id text, rev bigint CHECK (rev BETWEEN 1 AND 9007199254740991),
    repository text NOT NULL, record text NOT NULL CHECK (octet_length(record) BETWEEN 1 AND 1048576),
    PRIMARY KEY(workspace,repo_id,rev)
);
CREATE FUNCTION clade.next_policy() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM 1 FROM clade.workspaces WHERE workspace=NEW.workspace FOR UPDATE;
    IF NEW.rev <> 1 + coalesce((SELECT max(rev) FROM clade.project_registry
        WHERE workspace=NEW.workspace AND repo_id=NEW.repo_id),0)
        OR EXISTS(SELECT 1 FROM clade.project_registry WHERE workspace=NEW.workspace
            AND ((repo_id=NEW.repo_id) <> (repository=NEW.repository))) THEN
        RAISE EXCEPTION 'invalid policy succession';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER registry_order BEFORE INSERT ON clade.project_registry
    FOR EACH ROW EXECUTE FUNCTION clade.next_policy();
CREATE TRIGGER immutable_registry BEFORE UPDATE OR DELETE ON clade.project_registry
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();
CREATE TABLE clade.project_contracts (
    workspace text, repo_id text, kind text CHECK(kind IN ('profile','acceptance')),
    id text, rev bigint CHECK(rev BETWEEN 1 AND 9007199254740991),
    digest text NOT NULL CHECK(digest ~ '^[a-f0-9]{64}$'), record jsonb NOT NULL,
    policy_rev bigint NOT NULL, access_epoch bigint NOT NULL,
    PRIMARY KEY(workspace,repo_id,kind,id,rev),
    FOREIGN KEY(workspace,repo_id,policy_rev) REFERENCES clade.project_registry
);
CREATE TRIGGER immutable_project_contract BEFORE UPDATE OR DELETE ON clade.project_contracts
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();
CREATE INDEX plan_acceptance ON clade.revisions(workspace,(snapshot#>'{acceptance,spec}'))
    WHERE snapshot->>'kind'='project_plan_v1' AND snapshot ? 'acceptance';

ALTER TABLE clade.installation DROP CONSTRAINT installation_version_check;
ALTER TABLE clade.installation DISABLE TRIGGER immutable_installation;
UPDATE clade.installation SET version=7 WHERE version=6;
ALTER TABLE clade.installation ENABLE TRIGGER immutable_installation;
ALTER TABLE clade.installation ADD CONSTRAINT installation_version_check CHECK(version=7);
