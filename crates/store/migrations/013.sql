-- One immutable proposal link owns the physical PR, including every head.
-- A series binds that link to its exact native head. Version and state are
-- projections of append-only events, never mutable claims of non-dispatch.
CREATE FUNCTION clade.now_ms() RETURNS bigint VOLATILE LANGUAGE sql AS $$
  SELECT floor(extract(epoch FROM clock_timestamp())*1000)::bigint
$$;
ALTER TABLE clade.proposal_links ADD UNIQUE(workspace,reference,repository_id,number);
CREATE TABLE clade.merge_series (
  workspace text, reference text, repository_id bigint NOT NULL, number bigint NOT NULL,
  provider text NOT NULL DEFAULT 'github' CHECK(provider='github'), head jsonb NOT NULL,
  PRIMARY KEY(workspace,reference), UNIQUE(provider,repository_id,number,head),
  FOREIGN KEY(workspace,reference,repository_id,number) REFERENCES clade.proposal_links(workspace,reference,repository_id,number)
);
CREATE TABLE clade.merge_quarantine (
  workspace text PRIMARY KEY REFERENCES clade.workspaces, reason text NOT NULL
);
CREATE TABLE clade.permit_issues (
  workspace text, reference text, generation bigint CHECK(generation>0),
  digest text NOT NULL UNIQUE CHECK(digest ~ '^[a-f0-9]{64}$'),
  predecessor text UNIQUE, approval text NOT NULL UNIQUE, seq integer NOT NULL,
  q text NOT NULL, expires_ms bigint NOT NULL, legacy boolean NOT NULL DEFAULT false,
  PRIMARY KEY(workspace,reference,generation), UNIQUE(workspace,reference,digest),
  UNIQUE(workspace,reference,approval,digest),
  CHECK((generation=1)=(predecessor IS NULL) AND (NOT legacy OR generation=1)),
  FOREIGN KEY(workspace,reference) REFERENCES clade.merge_series,
  FOREIGN KEY(workspace,reference,predecessor) REFERENCES clade.permit_issues(workspace,reference,digest),
  FOREIGN KEY(workspace,reference,q) REFERENCES clade.proposal_evidence,
  FOREIGN KEY(workspace,approval,seq) REFERENCES clade.work_reviews
);
CREATE TABLE clade.permit_events (
  workspace text, reference text, version bigint CHECK(version>0), approval text NOT NULL,
  kind text NOT NULL CHECK(kind IN ('opened','closed','issued','expired','revoked','marked',
      'uncertain','observed','confirmed','not_applied','conflict')),
  permit text, intent text, at_ms bigint NOT NULL DEFAULT clade.now_ms(),
  detail jsonb NOT NULL DEFAULT '{}' CHECK(octet_length(detail::text)<=16384),
  PRIMARY KEY(workspace,reference,version),
  CHECK((permit IS NULL)=(kind IN ('opened','closed'))),
  CHECK((intent IS NOT NULL)=(kind IN ('marked','uncertain'))),
  FOREIGN KEY(workspace,reference) REFERENCES clade.merge_series,
  FOREIGN KEY(workspace,approval) REFERENCES clade.work_orders(workspace,digest),
  FOREIGN KEY(workspace,reference,approval,permit) REFERENCES clade.permit_issues(workspace,reference,approval,digest)
);
CREATE UNIQUE INDEX one_open ON clade.permit_events(approval) WHERE kind='opened';
CREATE UNIQUE INDEX one_close ON clade.permit_events(approval) WHERE kind IN ('closed','issued');
CREATE UNIQUE INDEX one_dispatch ON clade.permit_events(permit) WHERE kind IN ('expired','marked','uncertain');
CREATE UNIQUE INDEX one_intent ON clade.permit_events(intent) WHERE intent IS NOT NULL;
CREATE UNIQUE INDEX one_terminal ON clade.permit_events(permit) WHERE kind IN ('confirmed','not_applied');
CREATE UNIQUE INDEX one_success ON clade.permit_events(workspace,reference) WHERE kind='confirmed';
CREATE INDEX permit_history ON clade.permit_events(permit,kind);

-- Legacy consumption proves neither that a request was sent nor that it was
-- not. Preserve the old expiry. Even a well-linked row has check-only status.
INSERT INTO clade.merge_series(workspace,reference,repository_id,number,head)
 SELECT l.workspace,l.reference,l.repository_id,l.number,p.record->'head'
 FROM clade.merge_permits m JOIN clade.proposal_links l USING(workspace,reference)
 JOIN clade.proposals p ON (p.workspace,p.reference,p.digest)=(m.workspace,m.reference,m.q)
 WHERE p.record->'head' IS NOT NULL;
INSERT INTO clade.permit_issues(workspace,reference,generation,digest,approval,seq,q,expires_ms,legacy)
 SELECT m.workspace,m.reference,1,m.digest,m.approval,g.seq,m.q,m.expires_ms,true
 FROM clade.merge_permits m JOIN clade.merge_series s USING(workspace,reference)
 JOIN clade.work_orders w ON (w.workspace,w.digest)=(m.workspace,m.approval)
 JOIN clade.proposals p ON (p.workspace,p.reference,p.digest)=(m.workspace,m.reference,m.q)
 JOIN clade.work_grants g ON (g.workspace,g.digest)=(w.workspace,w.digest)
 JOIN clade.publication_bindings b ON (b.workspace,b.repo_id,b.repository_id)=(w.workspace,w.repo_id,s.repository_id)
 WHERE w.action='merge' AND w.bundle->>'publication'=m.reference AND g.effect='merge'
 AND p.record->'number'=to_jsonb(s.number) AND p.record->'change'=to_jsonb(m.reference)
 AND w.bundle->'proposal'=p.record AND w.bundle#>'{target,candidate,head}'=s.head
 AND w.bundle#>'{target,candidate,change}'=to_jsonb(m.reference)
 AND w.bundle#>'{destination,repository_id}'=to_jsonb(s.repository_id)
 AND w.bundle->>'target_key'=g.target_key AND w.bundle#>>'{target,proposal}'=m.q
 AND w.bundle#>'{target,pr}'=to_jsonb(s.number) AND m.digest ~ '^[a-f0-9]{64}$'
 AND s.head=jsonb_build_object('algorithm',s.head->>'algorithm','value',s.head->>'value')
 AND s.head->>'value' !~ '^0+$'
 AND ((s.head->>'algorithm'='sha1' AND s.head->>'value' ~ '^[0-9a-f]{40}$')
    OR (s.head->>'algorithm'='sha256' AND s.head->>'value' ~ '^[0-9a-f]{64}$'))
 ON CONFLICT DO NOTHING;
INSERT INTO clade.permit_events(workspace,reference,version,approval,kind,permit,intent)
 SELECT workspace,reference,1,approval,'uncertain',digest,digest FROM clade.permit_issues;
INSERT INTO clade.permit_events(workspace,reference,version,approval,kind,permit)
 SELECT i.workspace,i.reference,2,i.approval,'revoked',i.digest FROM clade.permit_issues i
 JOIN clade.work_orders w ON (w.workspace,w.digest)=(i.workspace,i.approval)
 WHERE EXISTS(SELECT FROM clade.work_withdrawals x WHERE x.workspace=i.workspace
   AND x.digest IN (i.approval,w.bundle->>'parent_digest',w.bundle->>'development_digest'));
INSERT INTO clade.merge_quarantine
 SELECT DISTINCT workspace,'incomplete_legacy' FROM (
   SELECT m.workspace FROM clade.merge_permits m LEFT JOIN clade.permit_issues i USING(workspace,reference,approval)
    WHERE i.digest IS NULL
   UNION ALL SELECT g.workspace FROM clade.work_grants g JOIN clade.work_orders w USING(workspace,digest)
    LEFT JOIN clade.permit_issues i ON (i.workspace,i.approval)=(w.workspace,w.digest)
    WHERE g.effect='merge' AND NOT (w.bundle ? 'trial') AND i.digest IS NULL
   UNION ALL SELECT workspace FROM clade.publication_intents WHERE action='merge'
 ) broken;
CREATE TRIGGER no_legacy_permit BEFORE INSERT ON clade.merge_permits FOR EACH ROW EXECUTE FUNCTION clade.append_only();
CREATE FUNCTION clade.old_merge_disabled() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 IF NEW.effect='merge' AND EXISTS(SELECT FROM clade.work_orders WHERE workspace=NEW.workspace AND digest=NEW.digest AND bundle ? 'publication') THEN
   RAISE EXCEPTION 'publication merge requires permit issue';
 END IF;
 RETURN NEW;
END $$;
CREATE TRIGGER no_legacy_grant BEFORE INSERT ON clade.work_grants FOR EACH ROW EXECUTE FUNCTION clade.old_merge_disabled();
DO $$ DECLARE item text; BEGIN
 FOREACH item IN ARRAY ARRAY['merge_series','permit_issues','permit_events','merge_quarantine'] LOOP
  EXECUTE format('CREATE TRIGGER immutable BEFORE UPDATE OR DELETE ON clade.%I FOR EACH ROW EXECUTE FUNCTION clade.append_only()',item);
 END LOOP;
END $$;

CREATE VIEW clade.permit_status AS
 SELECT i.*,m.intent,CASE WHEN m.kind='marked' THEN m.at_ms END AS sent_ms,t.detail AS receipt,
   coalesce(t.kind,CASE WHEN m.intent IS NULL THEN 'unsent' ELSE 'possibly_sent' END) AS state,
   EXISTS(SELECT FROM clade.permit_events e WHERE e.permit=i.digest AND e.kind='expired') AS expired,
   EXISTS(SELECT FROM clade.permit_events e WHERE e.permit=i.digest AND e.kind='revoked') AS revoked,
   EXISTS(SELECT FROM clade.permit_events e WHERE e.workspace=i.workspace AND e.reference=i.reference AND e.kind='conflict')
    OR EXISTS(SELECT FROM clade.merge_quarantine q WHERE q.workspace=i.workspace) AS frozen
 FROM clade.permit_issues i LEFT JOIN clade.permit_events m ON m.permit=i.digest AND m.intent IS NOT NULL
 LEFT JOIN clade.permit_events t ON t.permit=i.digest AND t.kind IN ('confirmed','not_applied');

CREATE FUNCTION clade.record_revocation() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
 INSERT INTO clade.permit_events(workspace,reference,version,approval,kind,permit)
 SELECT i.workspace,i.reference,1+(SELECT max(e.version) FROM clade.permit_events e WHERE e.workspace=i.workspace AND e.reference=i.reference),
   i.approval,'revoked',i.digest FROM clade.permit_status i
 JOIN clade.work_orders w ON w.workspace=i.workspace AND w.digest=i.approval
 WHERE i.workspace=NEW.workspace AND NEW.digest IN (i.approval,w.bundle->>'parent_digest',w.bundle->>'development_digest')
 AND NOT i.revoked AND NOT i.expired AND i.state<>'not_applied';
 RETURN NEW;
END $$;
CREATE TRIGGER revoke_merge AFTER INSERT ON clade.work_withdrawals FOR EACH ROW EXECUTE FUNCTION clade.record_revocation();

ALTER TABLE clade.installation DROP CONSTRAINT installation_version_check;
ALTER TABLE clade.installation DISABLE TRIGGER immutable_installation;
UPDATE clade.installation SET version=13 WHERE version=12;
ALTER TABLE clade.installation ENABLE TRIGGER immutable_installation;
ALTER TABLE clade.installation ADD CONSTRAINT installation_version_check CHECK(version=13);
