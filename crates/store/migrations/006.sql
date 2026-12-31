-- Project plans inherit the repository of their exact design. Look at
-- revision 1 to keep historical visibility independent of later edits.
CREATE OR REPLACE VIEW clade.visible_documents AS
    SELECT d.* FROM clade.documents d
    JOIN clade.revisions first_rev ON (first_rev.workspace,first_rev.doc,first_rev.rev)=(d.workspace,d.doc,1)
    LEFT JOIN clade.revisions design ON first_rev.snapshot->>'kind' IN ('plan','project_plan_v1')
        AND design.workspace=d.workspace AND design.doc=first_rev.snapshot#>>'{design,id}'
        AND design.rev=(first_rev.snapshot#>>'{design,revision}')::bigint
    WHERE CASE first_rev.snapshot->>'kind'
        WHEN 'project_plan_v1' THEN design.snapshot->>'kind'='project_design_v1'
            AND design.snapshot->>'repository' IS NOT NULL
        WHEN 'project_design_v1' THEN first_rev.snapshot->>'repository' IS NOT NULL
        WHEN 'project_idea_v1' THEN first_rev.snapshot->>'repository' IS NOT NULL
        ELSE true END
    AND NOT EXISTS (
        SELECT 1 FROM clade.repository_holds h WHERE h.workspace=d.workspace
        AND h.repository=coalesce(first_rev.snapshot->>'repository',design.snapshot->>'repository')
    );

-- Existing rows, signatures and action markers are never rewritten.
UPDATE clade.catalog SET generation=generation+1;
ALTER TABLE clade.installation DROP CONSTRAINT installation_version_check;
ALTER TABLE clade.installation DISABLE TRIGGER immutable_installation;
UPDATE clade.installation SET version=6 WHERE version=5;
ALTER TABLE clade.installation ENABLE TRIGGER immutable_installation;
ALTER TABLE clade.installation ADD CONSTRAINT installation_version_check CHECK(version=6);
