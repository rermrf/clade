-- Older servers must not operate without device fencing.
ALTER TABLE clade.installation DROP CONSTRAINT installation_version_check;
ALTER TABLE clade.installation DISABLE TRIGGER immutable_installation;
UPDATE clade.installation SET version=4 WHERE version=3;
ALTER TABLE clade.installation ENABLE TRIGGER immutable_installation;
ALTER TABLE clade.installation ADD CONSTRAINT installation_version_check CHECK(version=4);

CREATE TABLE clade.devices (
    workspace text REFERENCES clade.workspaces, device text,
    capability jsonb NOT NULL, fingerprint text NOT NULL UNIQUE,
    revoked boolean NOT NULL DEFAULT false, heartbeat timestamptz,
    PRIMARY KEY(workspace,device)
);
CREATE TABLE clade.jobs (
    workspace text, run text, capability jsonb NOT NULL, expected_head text NOT NULL,
    queued bigint NOT NULL, deadline bigint NOT NULL, attempts integer NOT NULL CHECK(attempts BETWEEN 1 AND 8),
    epoch bigint NOT NULL DEFAULT 0,
    status text NOT NULL CHECK(status IN ('queued','active','paused','cancelled','submitted')),
    PRIMARY KEY(workspace,run), UNIQUE(workspace,queued),
    FOREIGN KEY(workspace,run) REFERENCES clade.run_cards,
    FOREIGN KEY(workspace,queued) REFERENCES clade.outbox
);
CREATE TABLE clade.executions (
    workspace text, run text, epoch bigint, device text NOT NULL, instance text NOT NULL UNIQUE,
    deadline bigint NOT NULL, progress bigint NOT NULL, details jsonb NOT NULL,
    ended text, PRIMARY KEY(workspace,run,epoch),
    FOREIGN KEY(workspace,run) REFERENCES clade.jobs,
    FOREIGN KEY(workspace,device) REFERENCES clade.devices
);
CREATE INDEX device_live ON clade.executions(workspace,device) WHERE ended IS NULL;
CREATE TABLE clade.device_requests (
    workspace text, device text, request text, payload jsonb NOT NULL, result jsonb NOT NULL,
    PRIMARY KEY(workspace,device,request),
    FOREIGN KEY(workspace,device) REFERENCES clade.devices
);
CREATE TRIGGER immutable_device_request BEFORE UPDATE OR DELETE ON clade.device_requests
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();
