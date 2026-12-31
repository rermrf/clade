-- V2 reads only. A new signature, not an old queued order, must opt in.
CREATE TABLE clade.work_attempts (
    workspace text, digest text, epoch bigint CHECK(epoch BETWEEN 0 AND 9007199254740991),
    -- Epoch zero is the unassigned queue entry, never an active device.
    instance text UNIQUE, device text, deadline bigint NOT NULL,
    CHECK ((epoch=0 AND instance IS NULL AND device IS NULL AND status IN ('queued','paused','cancelled','withdrawn','claimed'))
        OR (epoch>0 AND instance IS NOT NULL AND device IS NOT NULL)),
    progress bigint NOT NULL, expires bigint NOT NULL CHECK(deadline<=expires),
    status text NOT NULL CHECK(status IN ('leased','paused','queued','expired','context_ready','cancelled','withdrawn','claimed')),
    PRIMARY KEY(workspace,digest,epoch),
    FOREIGN KEY(workspace,digest) REFERENCES clade.work_orders(workspace,digest),
    FOREIGN KEY(workspace,device) REFERENCES clade.devices
);
CREATE UNIQUE INDEX one_reader ON clade.work_attempts(workspace,digest) WHERE status='leased';
CREATE INDEX active_reader ON clade.work_attempts(workspace,device) WHERE status='leased';

-- The retry cache is also the append-only disclosure and input journal. No
-- prompt, search term, signed document text or bearer credential is cached.
CREATE TABLE clade.context_requests (
    workspace text, device text, request text, fingerprint text NOT NULL,
    seq bigint GENERATED ALWAYS AS IDENTITY UNIQUE, digest text, epoch bigint,
    result jsonb NOT NULL, recorded timestamptz NOT NULL DEFAULT clock_timestamp(),
    reserved boolean NOT NULL DEFAULT false,
    PRIMARY KEY(workspace,device,request,reserved), CHECK ((digest IS NULL)=(epoch IS NULL)),
    FOREIGN KEY(workspace,device) REFERENCES clade.devices,
    FOREIGN KEY(workspace,digest,epoch) REFERENCES clade.work_attempts
);
CREATE INDEX context_history ON clade.context_requests(workspace,digest,epoch,seq);
CREATE TRIGGER immutable_context BEFORE UPDATE OR DELETE ON clade.context_requests
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();
CREATE FUNCTION clade.stop_reader() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE clade.work_attempts SET status='withdrawn'
    WHERE workspace=NEW.workspace AND digest=NEW.digest AND status IN ('leased','paused','queued');
    RETURN NEW;
END $$;
CREATE TRIGGER stop_reader AFTER INSERT ON clade.work_withdrawals
    FOR EACH ROW EXECUTE FUNCTION clade.stop_reader();

CREATE FUNCTION clade.stop_changed_section() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO clade.work_withdrawals(workspace,digest,reason)
    SELECT workspace,digest,'documents' FROM clade.work_orders w
    WHERE workspace=NEW.workspace AND EXISTS (
        SELECT 1 FROM jsonb_array_elements(w.bundle#>'{scope,optional}') item
        WHERE item#>>'{source,document,id}'=NEW.doc)
    ON CONFLICT DO NOTHING;
    RETURN NEW;
END $$;
CREATE TRIGGER stop_changed_section AFTER UPDATE OF head ON clade.documents
    FOR EACH ROW WHEN (OLD.head<>NEW.head) EXECUTE FUNCTION clade.stop_changed_section();

ALTER TABLE clade.installation DROP CONSTRAINT installation_version_check;
ALTER TABLE clade.installation DISABLE TRIGGER immutable_installation;
UPDATE clade.installation SET version=9 WHERE version=8;
ALTER TABLE clade.installation ENABLE TRIGGER immutable_installation;
ALTER TABLE clade.installation ADD CONSTRAINT installation_version_check CHECK(version=9);
