-- Only an administrator may bind an isolated publication gateway. The same
-- physical repository may not be dispatched by a legacy and a v2 worker.
CREATE TABLE clade.publication_bindings (
    workspace text, repo_id text, repository_id bigint UNIQUE NOT NULL CHECK(repository_id>0),
    config text NOT NULL CHECK(octet_length(config) BETWEEN 1 AND 8192),
    PRIMARY KEY(workspace,repo_id), FOREIGN KEY(workspace) REFERENCES clade.workspaces
);
CREATE FUNCTION clade.exclusive_publication() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_advisory_xact_lock(NEW.repository_id);
    IF TG_TABLE_NAME='publication_bindings' THEN
        IF EXISTS (SELECT 1 FROM clade.delivery_policy WHERE repository_id=NEW.repository_id) THEN
            RAISE EXCEPTION 'repository already assigned';
        END IF;
    ELSIF EXISTS (SELECT 1 FROM clade.publication_bindings WHERE repository_id=NEW.repository_id) THEN
        RAISE EXCEPTION 'repository already assigned';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER exclusive_publication BEFORE INSERT ON clade.publication_bindings FOR EACH ROW EXECUTE FUNCTION clade.exclusive_publication();
CREATE TRIGGER exclusive_publication BEFORE INSERT ON clade.delivery_policy FOR EACH ROW EXECUTE FUNCTION clade.exclusive_publication();
CREATE TABLE clade.publication_intents (
    workspace text, reference text, action text, intent text NOT NULL UNIQUE,
    approval text NOT NULL, request jsonb NOT NULL, sent_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    round bigint NOT NULL CHECK(round>=0 AND ((round=0)=(action<>'ci'))),
    PRIMARY KEY(workspace,reference,action,round), UNIQUE(workspace,intent),
    FOREIGN KEY(workspace,reference) REFERENCES clade.change_sets(workspace,reference),
    FOREIGN KEY(workspace,approval) REFERENCES clade.work_orders(workspace,digest)
);
CREATE TABLE clade.publication_receipts (
    workspace text, intent text, result jsonb NOT NULL, digest text NOT NULL,
    applied_ms bigint NOT NULL, recorded timestamptz NOT NULL DEFAULT clock_timestamp(), PRIMARY KEY(workspace,intent),
    FOREIGN KEY(workspace,intent) REFERENCES clade.publication_intents(workspace,intent)
);
CREATE TABLE clade.proposal_links (
    workspace text, reference text, repository_id bigint NOT NULL REFERENCES clade.publication_bindings(repository_id),
    number bigint NOT NULL CHECK(number>0),
    PRIMARY KEY(workspace,reference), UNIQUE(repository_id,number),
    FOREIGN KEY(workspace,reference) REFERENCES clade.change_sets(workspace,reference)
);
CREATE TABLE clade.proposals (
    workspace text, reference text, serial bigint CHECK(serial BETWEEN 1 AND 32), record jsonb NOT NULL, digest text NOT NULL,
    PRIMARY KEY(workspace,reference,serial), UNIQUE(workspace,reference,digest),
    FOREIGN KEY(workspace,reference) REFERENCES clade.proposal_links
);
CREATE TABLE clade.proposal_stops (
    workspace text, reference text, q text, reason text NOT NULL,
    PRIMARY KEY(workspace,reference,q), FOREIGN KEY(workspace,reference,q) REFERENCES clade.proposals(workspace,reference,digest)
);
CREATE TABLE clade.proposal_evidence (
    workspace text, reference text, record jsonb NOT NULL, digest text NOT NULL,
    q text, PRIMARY KEY(workspace,reference,q), FOREIGN KEY(workspace,reference,q) REFERENCES clade.proposals(workspace,reference,digest)
);
CREATE TABLE clade.merge_permits (
    workspace text, reference text, approval text NOT NULL, digest text NOT NULL, expires_ms bigint NOT NULL,
    q text NOT NULL, PRIMARY KEY(workspace,reference), FOREIGN KEY(workspace,reference,q) REFERENCES clade.proposal_evidence,
    FOREIGN KEY(workspace,approval) REFERENCES clade.work_orders(workspace,digest)
);
DO $$
DECLARE item text;
BEGIN
  FOREACH item IN ARRAY ARRAY['publication_bindings','publication_intents','publication_receipts','proposal_links','proposals','proposal_stops','proposal_evidence','merge_permits'] LOOP
    EXECUTE format('CREATE TRIGGER immutable BEFORE UPDATE OR DELETE ON clade.%I FOR EACH ROW EXECUTE FUNCTION clade.append_only()',item);
  END LOOP;
END $$;
ALTER TABLE clade.installation DROP CONSTRAINT installation_version_check;
ALTER TABLE clade.installation DISABLE TRIGGER immutable_installation;
UPDATE clade.installation SET version=11 WHERE version=10;
ALTER TABLE clade.installation ENABLE TRIGGER immutable_installation;
ALTER TABLE clade.installation ADD CONSTRAINT installation_version_check CHECK(version=11);
