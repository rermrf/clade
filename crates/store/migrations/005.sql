-- A lab installation is never eligible for live dispatch, or vice versa.
ALTER TABLE clade.installation DROP CONSTRAINT installation_version_check;
ALTER TABLE clade.installation DISABLE TRIGGER immutable_installation;
UPDATE clade.installation SET version=5 WHERE version=4;
ALTER TABLE clade.installation ENABLE TRIGGER immutable_installation;
ALTER TABLE clade.installation ADD CONSTRAINT installation_version_check CHECK(version=5);
ALTER TABLE clade.people DROP CONSTRAINT people_duty_check;
ALTER TABLE clade.people ADD CHECK(duty IN ('safety','simplicity','source','approver','release'));

-- The mapping is fixed on first authenticated delivery, never by a PR author.
CREATE TABLE clade.delivery_policy (
    workspace text PRIMARY KEY REFERENCES clade.workspaces,
    policy jsonb NOT NULL, repository_id bigint NOT NULL UNIQUE
);
CREATE TABLE clade.github_deliveries (
    workspace text REFERENCES clade.delivery_policy, delivery text,
    pr bigint NOT NULL, head text NOT NULL, payload_sha256 text NOT NULL,
    received_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(workspace,delivery)
);
-- Each intent is an immutable, addressable outbox item. Only the transaction
-- inserting its dispatch marker can send. A missing receipt means query only.
CREATE TABLE clade.delivery_intents (
    workspace text REFERENCES clade.delivery_policy, intent text,
    run text NOT NULL, action text NOT NULL CHECK(action IN ('merge','stage','promote','rollback')),
    bundle jsonb NOT NULL, digest text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(workspace,intent), FOREIGN KEY(workspace,run) REFERENCES clade.jobs
);
CREATE UNIQUE INDEX one_delivery_step ON clade.delivery_intents(workspace,run,action)
    WHERE action='merge';
CREATE UNIQUE INDEX stage_attempt ON clade.delivery_intents(workspace,run,coalesce(bundle->>'retry_of',''))
    WHERE action='stage';
CREATE UNIQUE INDEX one_merge_target ON clade.delivery_intents(workspace,
    (bundle#>>'{contract,number}'),(bundle#>>'{contract,head}')) WHERE action='merge';
CREATE TABLE clade.production_approvals (
    workspace text, intent text, digest text NOT NULL, actor text NOT NULL,
    ceremony text NOT NULL UNIQUE, approved boolean NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(workspace,intent), FOREIGN KEY(workspace,intent) REFERENCES clade.delivery_intents,
    FOREIGN KEY(workspace,actor) REFERENCES clade.people(workspace,handle)
);
CREATE TABLE clade.delivery_dispatches (
    workspace text, intent text, sent_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(workspace,intent), FOREIGN KEY(workspace,intent) REFERENCES clade.delivery_intents
);
CREATE TABLE clade.delivery_receipts (
    workspace text, intent text, result jsonb NOT NULL, accepted boolean NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(workspace,intent), FOREIGN KEY(workspace,intent) REFERENCES clade.delivery_dispatches
);
CREATE TABLE clade.as_built (
    workspace text, run text, intent text NOT NULL, appendix jsonb NOT NULL,
    PRIMARY KEY(workspace,run), FOREIGN KEY(workspace,run) REFERENCES clade.jobs,
    FOREIGN KEY(workspace,intent) REFERENCES clade.delivery_receipts
);
CREATE TABLE clade.deployment_state (
    workspace text, environment text, intent text NOT NULL,
    PRIMARY KEY(workspace,environment), FOREIGN KEY(workspace,intent) REFERENCES clade.delivery_receipts
);
DO $$
DECLARE item text;
BEGIN
    FOREACH item IN ARRAY ARRAY['delivery_policy','github_deliveries','delivery_intents',
        'production_approvals','delivery_dispatches','delivery_receipts','as_built'] LOOP
        EXECUTE format('CREATE TRIGGER immutable BEFORE UPDATE OR DELETE ON clade.%I
            FOR EACH ROW EXECUTE FUNCTION clade.append_only()', item);
    END LOOP;
END $$;
