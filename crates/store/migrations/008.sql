-- Provisioned outside the project protocol. An authority revision fixes the
-- baseline, verified people, local services and mandatory repository material.
CREATE TABLE clade.work_authorities (
    workspace text, repo_id text, rev bigint CHECK(rev BETWEEN 1 AND 9007199254740991),
    policy_rev bigint NOT NULL, record text NOT NULL CHECK(octet_length(record) BETWEEN 1 AND 1048576),
    PRIMARY KEY(workspace,repo_id,rev),
    FOREIGN KEY(workspace,repo_id,policy_rev) REFERENCES clade.project_registry
);
CREATE TABLE clade.work_orders (
    workspace text, work_order text, action text CHECK(action IN ('develop','submit_pr','merge','promote','rollback')),
    serial bigint CHECK(serial BETWEEN 1 AND 9007199254740991), repo_id text NOT NULL,
    authority_rev bigint NOT NULL, flow bigint NOT NULL, plan text NOT NULL, plan_rev bigint NOT NULL,
    bundle jsonb NOT NULL, digest text NOT NULL CHECK(digest ~ '^[a-f0-9]{64}$'),
    PRIMARY KEY(workspace,work_order,action,serial), UNIQUE(workspace,digest),
    FOREIGN KEY(workspace,repo_id,authority_rev) REFERENCES clade.work_authorities,
    FOREIGN KEY(workspace,flow) REFERENCES clade.flows,
    FOREIGN KEY(workspace,plan,plan_rev) REFERENCES clade.revisions
);
CREATE INDEX work_plan ON clade.work_orders(workspace,plan);
-- No live producer. Only the fixture domain may exercise downstream ceremonies.
CREATE TABLE clade.work_trials (
    workspace text, id text, development_digest text NOT NULL,
    record text NOT NULL CHECK(octet_length(record) BETWEEN 1 AND 131072),
    expires_ms bigint NOT NULL, PRIMARY KEY(workspace,id),
    FOREIGN KEY(workspace,development_digest) REFERENCES clade.work_orders(workspace,digest)
);
CREATE TABLE clade.work_reviews (
    workspace text, digest text, seq integer CHECK(seq>0), event jsonb NOT NULL,
    state jsonb NOT NULL, ceremony text NOT NULL UNIQUE, account text NOT NULL,
    recorded timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(workspace,digest,seq),
    FOREIGN KEY(workspace,digest) REFERENCES clade.work_orders(workspace,digest),
    FOREIGN KEY(workspace,account) REFERENCES clade.people
);
CREATE TABLE clade.work_grants (
    workspace text, digest text, effect text, seq integer NOT NULL,
    target_key text NOT NULL CHECK(target_key ~ '^[a-f0-9]{64}$'),
    recorded timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(workspace,digest,effect), UNIQUE(workspace,target_key,effect),
    FOREIGN KEY(workspace,digest,seq) REFERENCES clade.work_reviews
);
-- A deployment intent cannot be consumed in both directions. This does
-- not conflate the two independently consumed steps of submit_pr.
CREATE UNIQUE INDEX one_work_installation ON clade.work_grants(workspace,target_key)
    WHERE effect IN ('promote','rollback');
CREATE TABLE clade.work_withdrawals (
    workspace text, digest text, reason text NOT NULL,
    recorded timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(workspace,digest),
    FOREIGN KEY(workspace,digest) REFERENCES clade.work_orders(workspace,digest)
);
DO $$
DECLARE item text;
BEGIN
    FOREACH item IN ARRAY ARRAY['work_authorities','work_orders','work_trials','work_reviews','work_grants','work_withdrawals'] LOOP
        EXECUTE format('CREATE TRIGGER immutable BEFORE UPDATE OR DELETE ON clade.%I
            FOR EACH ROW EXECUTE FUNCTION clade.append_only()', item);
    END LOOP;
END $$;

CREATE FUNCTION clade.next_work_authority() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM 1 FROM clade.workspaces WHERE workspace=NEW.workspace FOR UPDATE;
    IF NEW.rev <> 1 + coalesce((SELECT max(rev) FROM clade.work_authorities
        WHERE workspace=NEW.workspace AND repo_id=NEW.repo_id),0) THEN
        RAISE EXCEPTION 'invalid authority succession';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER authority_order BEFORE INSERT ON clade.work_authorities
    FOR EACH ROW EXECUTE FUNCTION clade.next_work_authority();

-- A later removal of a hold, role change or overlapping rule cannot revive a
-- prior decision. The events are the queue fence; there is no device job yet.
CREATE FUNCTION clade.stop_work() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE changed jsonb := to_jsonb(NEW); ws text := NEW.workspace;
BEGIN
    PERFORM 1 FROM clade.workspaces WHERE workspace=ws FOR UPDATE;
    INSERT INTO clade.work_withdrawals(workspace,digest,reason)
    SELECT ws,w.digest,TG_TABLE_NAME FROM clade.work_orders w WHERE w.workspace=ws
      AND CASE TG_TABLE_NAME
        WHEN 'workspaces' THEN true
        WHEN 'people' THEN EXISTS (SELECT 1 FROM clade.work_reviews r
            WHERE r.workspace=ws AND r.account=changed->>'account' AND r.digest=w.digest)
        WHEN 'devices' THEN w.bundle#>>'{scope,pool}'=changed#>>'{capability,pool}'
            AND w.bundle->>'repository'=changed#>>'{capability,repository}'
        WHEN 'documents' THEN changed->>'doc' IN (w.plan,w.bundle#>>'{binding,design,id}',
            w.bundle#>>'{scope,requirement,doc,id}') OR EXISTS
            (SELECT 1 FROM jsonb_array_elements(w.bundle#>'{scope,mandatory}') item
             WHERE item#>>'{revision,doc,id}'=changed->>'doc')
        WHEN 'project_contracts' THEN w.repo_id=changed->>'repo_id' AND
            w.bundle->(changed->>'kind')->>'id'=changed->>'id'
        ELSE w.repo_id=changed->>'repo_id'
      END ON CONFLICT DO NOTHING;
    RETURN NEW;
END $$;
CREATE TRIGGER stop_work AFTER UPDATE OF access_epoch ON clade.workspaces
    FOR EACH ROW WHEN (OLD.access_epoch<>NEW.access_epoch) EXECUTE FUNCTION clade.stop_work();
CREATE TRIGGER stop_work AFTER UPDATE OF revoked,duty ON clade.people
    FOR EACH ROW WHEN (OLD.revoked<>NEW.revoked OR OLD.duty<>NEW.duty) EXECUTE FUNCTION clade.stop_work();
CREATE TRIGGER stop_work AFTER UPDATE OF revoked ON clade.devices
    FOR EACH ROW WHEN (OLD.revoked<>NEW.revoked) EXECUTE FUNCTION clade.stop_work();
CREATE TRIGGER stop_work AFTER UPDATE OF head,generation ON clade.documents
    FOR EACH ROW WHEN (OLD.head<>NEW.head OR OLD.generation<>NEW.generation) EXECUTE FUNCTION clade.stop_work();
CREATE TRIGGER stop_work AFTER INSERT ON clade.project_registry FOR EACH ROW EXECUTE FUNCTION clade.stop_work();
CREATE TRIGGER stop_work AFTER INSERT ON clade.work_authorities FOR EACH ROW EXECUTE FUNCTION clade.stop_work();
CREATE TRIGGER stop_work AFTER INSERT ON clade.project_contracts FOR EACH ROW EXECUTE FUNCTION clade.stop_work();

ALTER TABLE clade.installation DROP CONSTRAINT installation_version_check;
ALTER TABLE clade.installation DISABLE TRIGGER immutable_installation;
UPDATE clade.installation SET version=8 WHERE version=7;
ALTER TABLE clade.installation ENABLE TRIGGER immutable_installation;
ALTER TABLE clade.installation ADD CONSTRAINT installation_version_check CHECK(version=8);
