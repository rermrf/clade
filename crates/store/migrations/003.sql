-- The old online client must not be able to skip the human approval gate.
ALTER TABLE clade.installation DROP CONSTRAINT installation_version_check;
ALTER TABLE clade.installation DISABLE TRIGGER immutable_installation;
UPDATE clade.installation SET version=3 WHERE version=2;
ALTER TABLE clade.installation ENABLE TRIGGER immutable_installation;
ALTER TABLE clade.installation ADD CONSTRAINT installation_version_check CHECK(version=3);

CREATE TABLE clade.people (
    workspace text REFERENCES clade.workspaces, account text,
    handle text NOT NULL UNIQUE, duty text NOT NULL CHECK(duty IN ('safety','simplicity','source','approver')),
    invitation text UNIQUE, invite_until timestamptz NOT NULL,
    passkey jsonb, credential_id bytea UNIQUE, counter_version bigint NOT NULL DEFAULT 0,
    revoked boolean NOT NULL DEFAULT false,
    PRIMARY KEY(workspace,account), UNIQUE(workspace,handle)
);
CREATE TABLE clade.sessions (
    workspace text, token text, account text NOT NULL, origin text NOT NULL,
    expires timestamptz NOT NULL, PRIMARY KEY(workspace,token),
    FOREIGN KEY(workspace,account) REFERENCES clade.people
);
CREATE TABLE clade.ceremonies (
    workspace text, ceremony text, account text NOT NULL, purpose jsonb NOT NULL,
    origin text NOT NULL, browser text NOT NULL, key_version bigint NOT NULL,
    state jsonb NOT NULL, expires timestamptz NOT NULL,
    PRIMARY KEY(workspace,ceremony),
    FOREIGN KEY(workspace,account) REFERENCES clade.people
);
CREATE INDEX ceremony_expiry ON clade.ceremonies(workspace,expires);
CREATE TABLE clade.flows (
    workspace text REFERENCES clade.workspaces, revision bigint CHECK(revision>0),
    source text NOT NULL, digest text NOT NULL, graph jsonb NOT NULL,
    interpreter integer NOT NULL, policy integer NOT NULL,
    PRIMARY KEY(workspace,revision)
);
CREATE TABLE clade.cards (
    workspace text, plan text, serial bigint CHECK(serial>0), rev bigint NOT NULL,
    flow bigint NOT NULL, access_epoch bigint NOT NULL,
    bundle jsonb NOT NULL, digest text NOT NULL, expires timestamptz NOT NULL,
    PRIMARY KEY(workspace,plan,serial),
    FOREIGN KEY(workspace,plan,rev) REFERENCES clade.revisions,
    FOREIGN KEY(workspace,flow) REFERENCES clade.flows
);
CREATE TABLE clade.reviews (
    workspace text, plan text, serial bigint, seq integer CHECK(seq>0),
    event jsonb NOT NULL, state jsonb NOT NULL, ceremony text NOT NULL UNIQUE,
    actor text NOT NULL, recorded timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(workspace,plan,serial,seq),
    FOREIGN KEY(workspace,plan,serial) REFERENCES clade.cards,
    FOREIGN KEY(workspace,actor) REFERENCES clade.people(workspace,handle)
);
CREATE TABLE clade.run_cards (
    workspace text, run text, plan text NOT NULL, serial bigint NOT NULL,
    PRIMARY KEY(workspace,run), UNIQUE(workspace,plan,serial),
    FOREIGN KEY(workspace,run) REFERENCES clade.runs,
    FOREIGN KEY(workspace,plan,serial) REFERENCES clade.cards
);
CREATE TABLE clade.withdrawals (
    workspace text, plan text, serial bigint, cause text NOT NULL,
    PRIMARY KEY(workspace,plan,serial),
    FOREIGN KEY(workspace,plan,serial) REFERENCES clade.cards
);
CREATE TRIGGER immutable_withdrawal BEFORE UPDATE OR DELETE ON clade.withdrawals
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();
CREATE TRIGGER immutable_flow BEFORE UPDATE OR DELETE ON clade.flows
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();
CREATE TRIGGER immutable_card BEFORE UPDATE OR DELETE ON clade.cards
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();
CREATE TRIGGER immutable_review BEFORE UPDATE OR DELETE ON clade.reviews
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();
CREATE TRIGGER immutable_run_card BEFORE UPDATE OR DELETE ON clade.run_cards
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();
