-- An editor retains its live lease through collection. No old attempt or
-- approval receives edit rights. Only an atomic seal terminates it as sealed.
ALTER TABLE clade.work_attempts DROP CONSTRAINT work_attempts_status_check;
ALTER TABLE clade.work_attempts ADD CHECK (status IN
    ('leased','paused','queued','expired','context_ready','cancelled','withdrawn','claimed','sealed'));
CREATE TABLE clade.candidate_parts (
    workspace text, digest text, epoch bigint, path text, part integer CHECK(part BETWEEN 0 AND 21),
    sha256 text NOT NULL CHECK(sha256 ~ '^[a-f0-9]{64}$'),
    content bytea NOT NULL CHECK(octet_length(content) BETWEEN 1 AND 49152),
    PRIMARY KEY(workspace,digest,epoch,path,part),
    FOREIGN KEY(workspace,digest,epoch) REFERENCES clade.work_attempts
);
CREATE TABLE clade.change_sets (
    workspace text, digest text, epoch bigint NOT NULL, reference text NOT NULL CHECK(reference ~ '^[a-f0-9]{64}$'),
    record jsonb NOT NULL, sealed_at timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(workspace,digest), UNIQUE(workspace,reference),
    FOREIGN KEY(workspace,digest,epoch) REFERENCES clade.work_attempts
);
-- Deletion is an explicit owner maintenance action, never a device command.
-- Lock ordering matches the application. An entire attempt is collected,
-- never a path supplied by a device. Context receipts outlive the raw bytes.
CREATE FUNCTION clade.collect_parts(ws text, grant_digest text, attempt bigint)
RETURNS bigint LANGUAGE plpgsql AS $$
DECLARE removed bigint;
BEGIN
    PERFORM 1 FROM clade.workspaces WHERE workspace=ws AND owner_name=current_user FOR UPDATE;
    IF NOT FOUND THEN RAISE EXCEPTION 'not owner'; END IF;
    DELETE FROM clade.candidate_parts WHERE workspace=ws AND digest=grant_digest AND epoch=attempt;
    GET DIAGNOSTICS removed = ROW_COUNT;
    IF removed>0 THEN
        INSERT INTO clade.audit(workspace,request_id,event,result) VALUES(ws,gen_random_uuid()::text,
            jsonb_build_object('collect_parts',grant_digest,'epoch',attempt),jsonb_build_object('removed',removed));
    END IF;
    RETURN removed;
END $$;
REVOKE EXECUTE ON FUNCTION clade.collect_parts(text,text,bigint) FROM PUBLIC;
CREATE FUNCTION clade.protect_part() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM clade.work_attempts a JOIN clade.workspaces w USING(workspace)
        WHERE a.workspace=OLD.workspace AND w.owner_name=current_user AND a.digest=OLD.digest AND a.epoch=OLD.epoch
        AND a.status IN ('expired','withdrawn','cancelled','paused','queued','leased')
        AND a.expires < floor(extract(epoch FROM clock_timestamp()-interval '24 hours')*1000)::bigint)
      OR EXISTS (SELECT 1 FROM clade.change_sets s WHERE s.workspace=OLD.workspace AND s.digest=OLD.digest AND s.epoch=OLD.epoch)
      OR EXISTS (SELECT 1 FROM clade.delivery_dispatches d LEFT JOIN clade.delivery_receipts r USING(workspace,intent)
          WHERE d.workspace=OLD.workspace AND r.intent IS NULL)
    THEN RAISE EXCEPTION 'part retained'; END IF;
    RETURN OLD;
END $$;
CREATE TRIGGER retain_part BEFORE DELETE ON clade.candidate_parts
    FOR EACH ROW EXECUTE FUNCTION clade.protect_part();
CREATE TRIGGER immutable_part BEFORE UPDATE ON clade.candidate_parts
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();
CREATE TRIGGER immutable_change BEFORE UPDATE OR DELETE ON clade.change_sets
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();
ALTER TABLE clade.installation DROP CONSTRAINT installation_version_check;
ALTER TABLE clade.installation DISABLE TRIGGER immutable_installation;
UPDATE clade.installation SET version=10 WHERE version=9;
ALTER TABLE clade.installation ENABLE TRIGGER immutable_installation;
ALTER TABLE clade.installation ADD CONSTRAINT installation_version_check CHECK(version=10);
