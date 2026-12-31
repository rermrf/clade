-- Immutable full Git closure, owned by this installation, not by an agent.
-- Metadata and the per-repository identity ledger survive payload collection.
CREATE TABLE clade.baselines (
    workspace text REFERENCES clade.workspaces, repo_id text, snapshot text CHECK(snapshot ~ '^[a-f0-9]{64}$'),
    descriptor jsonb NOT NULL, policy jsonb NOT NULL, manifest jsonb NOT NULL,
    stored_bytes bigint NOT NULL CHECK(stored_bytes>0),
    payload_bytes bigint NOT NULL CHECK(payload_bytes>0 AND payload_bytes<=stored_bytes),
    created timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(workspace,repo_id,snapshot)
);
CREATE TABLE clade.git_identities (
    workspace text REFERENCES clade.workspaces, repo_id text, format text CHECK(format IN ('sha1','sha256')),
    oid text, kind text NOT NULL CHECK(kind IN ('blob','tree','commit')),
    sha256 text NOT NULL CHECK(sha256 ~ '^[a-f0-9]{64}$'),
    PRIMARY KEY(workspace,repo_id,format,oid), UNIQUE(workspace,repo_id,format,oid,kind,sha256)
);
CREATE TABLE clade.baseline_objects (
    workspace text, repo_id text, snapshot text, format text NOT NULL, oid text, kind text NOT NULL,
    sha256 text NOT NULL, content bytea NOT NULL CHECK(octet_length(content)<=1048576),
    PRIMARY KEY(workspace,repo_id,snapshot,oid),
    FOREIGN KEY(workspace,repo_id,snapshot) REFERENCES clade.baselines,
    FOREIGN KEY(workspace,repo_id,format,oid,kind,sha256) REFERENCES clade.git_identities(workspace,repo_id,format,oid,kind,sha256)
);
CREATE TABLE clade.baseline_roots (
    workspace text, repo_id text, snapshot text, rev bigint,
    PRIMARY KEY(workspace,repo_id,rev),
    FOREIGN KEY(workspace,repo_id,snapshot) REFERENCES clade.baselines,
    FOREIGN KEY(workspace,repo_id,rev) REFERENCES clade.work_authorities
);
CREATE TABLE clade.baseline_events (
    workspace text, repo_id text, snapshot text, action text CHECK(action IN ('hold','release','retire','collect')),
    reason text, recorded timestamptz NOT NULL DEFAULT clock_timestamp(),
    PRIMARY KEY(workspace,repo_id,snapshot,action,reason),
    FOREIGN KEY(workspace,repo_id,snapshot) REFERENCES clade.baselines
);
-- Keep original authenticated service envelopes private to the owner. Never
-- project raw logs, MAC keys or unredacted evidence into a device response.
CREATE TABLE clade.baseline_proofs (
    workspace text, intent text, envelope jsonb NOT NULL,
    PRIMARY KEY(workspace,intent),
    FOREIGN KEY(workspace,intent) REFERENCES clade.publication_intents(workspace,intent)
);
DO $$ DECLARE item text; BEGIN
  FOREACH item IN ARRAY ARRAY['baseline_proofs','baselines','git_identities','baseline_roots','baseline_events'] LOOP
    EXECUTE format('CREATE TRIGGER immutable BEFORE UPDATE OR DELETE ON clade.%I FOR EACH ROW EXECUTE FUNCTION clade.append_only()',item);
  END LOOP;
END $$;
CREATE TRIGGER immutable_object BEFORE UPDATE ON clade.baseline_objects
    FOR EACH ROW EXECUTE FUNCTION clade.append_only();

-- A logical restore cannot silently re-enable an old lease. A cold/physical
-- copy must additionally be frozen before the backup watermark is taken.
CREATE TABLE clade.snapshot_gate (
    workspace text PRIMARY KEY REFERENCES clade.workspaces,
    database_oid oid NOT NULL, database_name text NOT NULL,
    generation bigint NOT NULL DEFAULT 0, frozen boolean NOT NULL DEFAULT false
);
INSERT INTO clade.snapshot_gate(workspace,database_oid,database_name)
    SELECT w.workspace,d.oid,current_database() FROM clade.workspaces w CROSS JOIN pg_database d WHERE d.datname=current_database();
CREATE FUNCTION clade.new_snapshot_gate() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO clade.snapshot_gate(workspace,database_oid,database_name)
        SELECT NEW.workspace,oid,current_database() FROM pg_database WHERE datname=current_database();
    RETURN NEW;
END $$;
CREATE TRIGGER snapshot_gate AFTER INSERT ON clade.workspaces FOR EACH ROW EXECUTE FUNCTION clade.new_snapshot_gate();

-- Re-evaluate the authority itself: a lost reverse edge is not an unpin.
-- A superseded, never-used revision may retire. Any actual order pins forever.
CREATE FUNCTION clade.baseline_needed(ws text, repo text, ref text) RETURNS boolean LANGUAGE sql AS $$
    SELECT EXISTS (
        SELECT 1 FROM clade.work_authorities a LEFT JOIN clade.baseline_roots r USING(workspace,repo_id,rev)
        WHERE a.workspace=ws AND a.repo_id=repo AND (r.snapshot=ref OR a.record::jsonb#>>'{baseline,manifest_ref}'=ref)
          AND (r.snapshot IS DISTINCT FROM a.record::jsonb#>>'{baseline,manifest_ref}'
            OR NOT EXISTS (SELECT FROM clade.work_authorities n WHERE n.workspace=ws AND n.repo_id=repo AND n.rev>a.rev)
            OR EXISTS (SELECT FROM clade.work_orders w WHERE w.workspace=ws AND w.repo_id=repo AND w.authority_rev=a.rev))
    )
$$;

-- Owner commands hold the workspace lock through the complete read or write.
-- Immutable root edges remain available for the historical audit.
CREATE FUNCTION clade.baseline_guard() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE item record; dead boolean; rooted boolean;
BEGIN
    IF TG_OP='DELETE' THEN item:=OLD; ELSE item:=NEW; END IF;
    PERFORM 1 FROM clade.workspaces WHERE workspace=item.workspace AND owner_name=current_user FOR UPDATE;
    IF NOT FOUND THEN RAISE EXCEPTION 'not owner'; END IF;
    SELECT EXISTS(SELECT FROM clade.baseline_events e WHERE (e.workspace,e.repo_id,e.snapshot)=(item.workspace,item.repo_id,item.snapshot) AND action='collect'),
           clade.baseline_needed(item.workspace,item.repo_id,item.snapshot) INTO dead,rooted;
    IF TG_OP='DELETE' THEN
        IF NOT dead OR rooted THEN RAISE EXCEPTION 'object retained'; END IF;
        RETURN OLD;
    END IF;
    IF dead THEN RAISE EXCEPTION 'collection fence'; END IF;
    IF TG_TABLE_NAME='baseline_events' THEN
        IF NEW.action='retire' AND rooted THEN RAISE EXCEPTION 'snapshot retained'; END IF;
        IF NEW.action='collect' AND (rooted OR NOT EXISTS (
          SELECT FROM clade.baselines b JOIN clade.baseline_events e USING(workspace,repo_id,snapshot)
          WHERE (b.workspace,b.repo_id,b.snapshot)=(item.workspace,item.repo_id,item.snapshot) AND action='retire'
          AND e.recorded+make_interval(secs=>(b.policy->>'grace_seconds')::int)<=clock_timestamp()) OR EXISTS (
          SELECT FROM clade.baseline_events h WHERE (h.workspace,h.repo_id,h.snapshot)=(item.workspace,item.repo_id,item.snapshot) AND h.action='hold'
          AND NOT EXISTS (SELECT FROM clade.baseline_events x WHERE (x.workspace,x.repo_id,x.snapshot,x.reason)=(h.workspace,h.repo_id,h.snapshot,h.reason) AND x.action='release')))
        THEN RAISE EXCEPTION 'snapshot retained'; END IF;
    ELSIF EXISTS (SELECT FROM clade.baseline_events e WHERE (e.workspace,e.repo_id,e.snapshot)=(item.workspace,item.repo_id,item.snapshot) AND action='retire') THEN
        RAISE EXCEPTION 'retired';
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER guard_object BEFORE INSERT OR DELETE ON clade.baseline_objects FOR EACH ROW EXECUTE FUNCTION clade.baseline_guard();
CREATE TRIGGER guard_root BEFORE INSERT ON clade.baseline_roots FOR EACH ROW EXECUTE FUNCTION clade.baseline_guard();
CREATE TRIGGER guard_event BEFORE INSERT ON clade.baseline_events FOR EACH ROW EXECUTE FUNCTION clade.baseline_guard();
ALTER TABLE clade.installation DROP CONSTRAINT installation_version_check;
ALTER TABLE clade.installation DISABLE TRIGGER immutable_installation;
UPDATE clade.installation SET version=12 WHERE version=11;
ALTER TABLE clade.installation ENABLE TRIGGER immutable_installation;
ALTER TABLE clade.installation ADD CONSTRAINT installation_version_check CHECK(version=12);
