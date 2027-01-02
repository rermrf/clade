-- V2 is opt-in. Do not re-interpret v5 receipts or old permit observations.
CREATE TABLE clade.post_merge_grants (
 workspace text NOT NULL, invocation text NOT NULL CHECK(invocation ~ '^[0-9a-f]{64}$'),
 approval text NOT NULL, issuer text NOT NULL, issued_ms bigint NOT NULL DEFAULT clade.now_ms(), expires_ms bigint NOT NULL,
 CHECK(expires_ms>issued_ms AND expires_ms<=issued_ms+900000),
 PRIMARY KEY(workspace,invocation), FOREIGN KEY(workspace,approval) REFERENCES clade.work_orders(workspace,digest)
);
CREATE TABLE clade.shipments (
 seq bigint GENERATED ALWAYS AS IDENTITY UNIQUE,
 workspace text NOT NULL, reference text NOT NULL, work_order text NOT NULL,
 repository_id bigint NOT NULL, intent text NOT NULL CHECK(intent ~ '^[0-9a-f]{64}$'),
 action text NOT NULL CHECK(action IN ('merge','build','stage','promote','rollback','post_merge')),
 slot text NOT NULL, prior text, approval text NOT NULL, request jsonb NOT NULL,
 sent_ms bigint NOT NULL DEFAULT clade.now_ms(),
 PRIMARY KEY(workspace,intent), UNIQUE(intent),
 FOREIGN KEY(workspace,approval) REFERENCES clade.work_orders(workspace,digest),
 FOREIGN KEY(workspace,prior) REFERENCES clade.shipments(workspace,intent)
);
CREATE UNIQUE INDEX shipment_once ON clade.shipments(repository_id,reference,action) WHERE action IN ('build','promote','rollback');
CREATE UNIQUE INDEX first_stage ON clade.shipments(repository_id,reference) WHERE action='stage' AND prior IS NULL;
CREATE UNIQUE INDEX next_stage ON clade.shipments(prior) WHERE action='stage';
CREATE TABLE clade.shipment_observations (
 workspace text NOT NULL, intent text NOT NULL, digest text NOT NULL, proof jsonb NOT NULL,
 recorded_ms bigint NOT NULL DEFAULT clade.now_ms(),
 PRIMARY KEY(workspace,intent,digest), FOREIGN KEY(workspace,intent) REFERENCES clade.shipments
);
CREATE TABLE clade.shipment_hooks (
 workspace text NOT NULL, delivery text NOT NULL, repository_id bigint NOT NULL,
 number bigint NOT NULL, head jsonb NOT NULL, payload_sha256 text NOT NULL,
 PRIMARY KEY(workspace,delivery)
);
CREATE TABLE clade.shipment_results (
 workspace text NOT NULL, intent text NOT NULL, proof jsonb NOT NULL,
 state text NOT NULL CHECK(state IN ('confirmed','failed','conflict','not_applied')),
 recorded_ms bigint NOT NULL DEFAULT clade.now_ms(),
 PRIMARY KEY(workspace,intent), FOREIGN KEY(workspace,intent) REFERENCES clade.shipments
);
CREATE TABLE clade.shipment_notes (
 workspace text NOT NULL, reference text NOT NULL, intent text NOT NULL,
 repository text NOT NULL, paths text[] NOT NULL CHECK(cardinality(paths)>0),
 digest text NOT NULL, appendix jsonb NOT NULL,
 PRIMARY KEY(workspace,reference), UNIQUE(workspace,digest),
 FOREIGN KEY(workspace,intent) REFERENCES clade.shipment_results
);
CREATE TABLE clade.shipment_events (
 workspace text NOT NULL, reference text NOT NULL, seq bigint NOT NULL,
 reason text NOT NULL CHECK(reason IN ('admitted','baseline_advanced','revoked')),
 actor text NOT NULL, at_ms bigint NOT NULL DEFAULT clade.now_ms(),
 PRIMARY KEY(workspace,reference,seq),
 FOREIGN KEY(workspace,reference) REFERENCES clade.shipment_notes
);
CREATE TABLE clade.shipment_watermarks (
 workspace text NOT NULL, reference text NOT NULL, seq bigint NOT NULL,
 PRIMARY KEY(workspace,reference), FOREIGN KEY(workspace,reference) REFERENCES clade.shipment_notes
);
CREATE FUNCTION clade.advance_shipment() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF NEW.seq=1 AND NEW.reason='admitted' THEN
  INSERT INTO clade.shipment_watermarks VALUES(NEW.workspace,NEW.reference,1);
 ELSE
  UPDATE clade.shipment_watermarks SET seq=NEW.seq WHERE workspace=NEW.workspace AND reference=NEW.reference AND seq=NEW.seq-1;
  IF NOT FOUND THEN RAISE EXCEPTION 'missing eligibility event'; END IF;
 END IF;
 RETURN NEW;
END $$;
CREATE TRIGGER advance_shipment AFTER INSERT ON clade.shipment_events FOR EACH ROW EXECUTE FUNCTION clade.advance_shipment();
CREATE VIEW clade.open_shipments AS
 SELECT i.* FROM clade.shipments i LEFT JOIN clade.shipment_results r USING(workspace,intent)
 WHERE r.state IS NULL OR r.state='conflict';
CREATE FUNCTION clade.revoke_shipment() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 -- Authority changes always stop development. Only the independent rollback
 -- projection may survive an otherwise identical, direct advance to M.
 IF NEW.reason='work_authorities' THEN RETURN NEW; END IF;
 INSERT INTO clade.shipment_events(workspace,reference,seq,reason,actor)
 SELECT n.workspace,n.reference,w.seq+1,'revoked',NEW.digest
 FROM clade.shipment_notes n JOIN clade.shipment_watermarks w USING(workspace,reference) WHERE n.workspace=NEW.workspace
 AND NEW.digest IN (n.appendix->>'merge_approval',n.appendix->>'qualification',n.appendix->>'development',n.appendix->>'submission')
 AND NOT EXISTS (SELECT FROM clade.shipment_events e WHERE e.workspace=n.workspace AND e.reference=n.reference AND reason='revoked');
 RETURN NEW;
END $$;
CREATE TRIGGER revoke_shipment AFTER INSERT ON clade.work_withdrawals FOR EACH ROW EXECUTE FUNCTION clade.revoke_shipment();
CREATE FUNCTION clade.baseline_shipment() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 INSERT INTO clade.shipment_events(workspace,reference,seq,reason,actor)
 SELECT n.workspace,n.reference,w.seq+1,CASE WHEN
    NEW.rev=a.rev+1 AND NEW.policy_rev=a.policy_rev AND NEW.record::jsonb->'base'=n.appendix->'commit'
    AND NEW.record::jsonb->'tree'=n.appendix->'tree'
    AND (a.record::jsonb - ARRAY['base','tree','editor','baseline'])=(NEW.record::jsonb - ARRAY['base','tree','editor','baseline'])
    AND (a.record::jsonb#>'{editor,model_image}') IS NOT DISTINCT FROM (NEW.record::jsonb#>'{editor,model_image}')
    AND (a.record::jsonb#>'{baseline,source_ref}') IS NOT DISTINCT FROM (NEW.record::jsonb#>'{baseline,source_ref}')
    THEN 'baseline_advanced' ELSE 'revoked' END,'authority-'||NEW.rev
 FROM clade.shipment_notes n JOIN clade.shipment_watermarks w USING(workspace,reference)
 JOIN clade.work_authorities a ON a.workspace=n.workspace AND a.repo_id=NEW.repo_id AND a.rev=(n.appendix->>'authority_rev')::bigint
 WHERE n.workspace=NEW.workspace AND n.appendix->>'repo_id'=NEW.repo_id AND w.seq=1;
 RETURN NEW;
END $$;
CREATE TRIGGER advance_baseline AFTER INSERT ON clade.work_authorities FOR EACH ROW EXECUTE FUNCTION clade.baseline_shipment();
DO $$
DECLARE item text;
BEGIN
 FOREACH item IN ARRAY ARRAY['shipment_observations','shipment_hooks','post_merge_grants','shipments','shipment_results','shipment_notes','shipment_events'] LOOP
  EXECUTE format('CREATE TRIGGER immutable BEFORE UPDATE OR DELETE ON clade.%I FOR EACH ROW EXECUTE FUNCTION clade.append_only()',item);
 END LOOP;
END $$;
ALTER TABLE clade.installation DROP CONSTRAINT installation_version_check;
ALTER TABLE clade.installation DISABLE TRIGGER immutable_installation;
UPDATE clade.installation SET version=14 WHERE version=13;
ALTER TABLE clade.installation ENABLE TRIGGER immutable_installation;
ALTER TABLE clade.installation ADD CONSTRAINT installation_version_check CHECK(version=14);
