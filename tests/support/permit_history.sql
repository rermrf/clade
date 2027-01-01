BEGIN;
INSERT INTO clade.documents(workspace,doc,head,generation) VALUES('library','P',1,1);
INSERT INTO clade.revisions(workspace,doc,rev,snapshot) VALUES('library','P',1,'{}');
INSERT INTO clade.flows VALUES('library',1,'old','old','{}',1,1);
INSERT INTO clade.people(workspace,account,handle,duty,invite_until) VALUES('library','one','one','approver',now()),('library','two','two','approver',now());
INSERT INTO clade.project_registry VALUES('library','repo',1,'catalog','{}');
INSERT INTO clade.work_authorities VALUES('library','repo',1,1,'{}');
INSERT INTO clade.work_orders SELECT 'library','work','merge',i,'repo',1,1,'P',1,
 jsonb_build_object('publication',repeat('c',64),'target_key',repeat('f',64),'target',jsonb_build_object('pr',42,'proposal','q',
 'candidate',jsonb_build_object('change',repeat('c',64),'head',jsonb_build_object('algorithm','sha256','value',repeat('e',64)))),
 'destination',jsonb_build_object('repository_id',701),
 'proposal',jsonb_build_object('number',42,'change',repeat('c',64),'head',jsonb_build_object('algorithm','sha256','value',repeat('e',64))),
 'expires_at',floor(extract(epoch FROM now())*1000)+3600000),repeat(k,64) FROM (VALUES (1,'a'),(2,'b')) AS t(i,k);
INSERT INTO clade.work_reviews SELECT 'library',repeat(k,64),1,'{}','{}',k,account,clock_timestamp()-interval '899.5 seconds'
 FROM (VALUES ('a','one'),('b','two')) t(k,account);
INSERT INTO clade.work_grants(workspace,digest,effect,seq,target_key) VALUES('library',repeat('a',64),'merge',1,repeat('f',64));
INSERT INTO clade.work_attempts VALUES('library',repeat('a',64),0,NULL,NULL,0,0,1,'claimed');
INSERT INTO clade.change_sets(workspace,digest,epoch,reference,record) VALUES('library',repeat('a',64),0,repeat('c',64),'{}');
INSERT INTO clade.publication_bindings VALUES('library','repo',701,'{}');
INSERT INTO clade.proposal_links VALUES('library',repeat('c',64),701,42);
INSERT INTO clade.proposals VALUES('library',repeat('c',64),1,jsonb_build_object('number',42,'change',repeat('c',64),'head',jsonb_build_object('algorithm','sha256','value',repeat('e',64))),'q');
INSERT INTO clade.proposal_evidence VALUES('library',repeat('c',64),'{}','e','q');
INSERT INTO clade.merge_permits SELECT workspace,repeat('c',64),digest,repeat('d',64),floor(extract(epoch FROM recorded)*1000)+900000,'q'
 FROM clade.work_reviews WHERE account='one';
DO $$ BEGIN
 IF NOT EXISTS(SELECT FROM clade.merge_permits WHERE expires_ms>extract(epoch FROM clock_timestamp())*1000) THEN RAISE EXCEPTION 'window'; END IF;
 PERFORM pg_sleep(0.65);
 IF EXISTS(SELECT FROM clade.merge_permits WHERE expires_ms>extract(epoch FROM clock_timestamp())*1000) THEN RAISE EXCEPTION 'window'; END IF;
END $$;
COMMIT;
