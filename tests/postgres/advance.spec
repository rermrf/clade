# M0 experiment, not a production migration. One step per simulated run.
setup
{
  CREATE TABLE runs (
    workspace text, run text, seq bigint NOT NULL DEFAULT 0, owner text,
    PRIMARY KEY (workspace, run)
  );
  CREATE TABLE claims (
    workspace text, run text, seq bigint, source text NOT NULL, event_id text NOT NULL,
    attempt bigint NOT NULL, epoch bigint NOT NULL,
    FOREIGN KEY (workspace, run) REFERENCES runs,
    PRIMARY KEY (workspace, run, seq),
    UNIQUE (workspace, source, event_id),
    UNIQUE (workspace, run, attempt),
    UNIQUE (workspace, run, epoch)
  );
  CREATE TABLE merge_keys (
    workspace text, action_id text, repository text NOT NULL,
    pr bigint NOT NULL, head text NOT NULL,
    PRIMARY KEY (workspace, action_id),
    UNIQUE (workspace, repository, pr, head)
  );
  INSERT INTO runs VALUES ('demo', 'csv', 0, NULL), ('other', 'csv', 1, 'A');
  INSERT INTO claims VALUES ('other', 'csv', 1, 'A', 'claim', 1, 11);
  INSERT INTO merge_keys VALUES ('demo', 'merge-csv-2', 'tasks', 12, 'h2'),
                                ('other', 'merge-csv-2', 'tasks', 12, 'h2');

  CREATE FUNCTION claim(actor text) RETURNS bigint LANGUAGE sql AS $$
    WITH won AS (
      UPDATE runs SET seq = seq + 1, owner = actor
        WHERE workspace = 'demo' AND run = 'csv' AND seq = 0 AND owner IS NULL
        RETURNING workspace, run, seq, owner
    ), recorded AS (
      INSERT INTO claims SELECT workspace, run, seq, owner, 'claim', 1, 11 FROM won
      RETURNING seq
    )
    SELECT count(*) FROM recorded
  $$;

  -- Vary one unique key at a time. A missing constraint must fail setup.
  DO $$
  BEGIN
    BEGIN
      INSERT INTO claims VALUES ('other', 'csv', 1, 'B', 'second', 2, 12);
      RAISE EXCEPTION 'duplicate sequence';
    EXCEPTION WHEN unique_violation THEN NULL; END;
    BEGIN
      INSERT INTO claims VALUES ('other', 'csv', 2, 'A', 'claim', 2, 12);
      RAISE EXCEPTION 'duplicate event';
    EXCEPTION WHEN unique_violation THEN NULL; END;
    -- Source is part of the key; run is not. Neither probe shares a step key.
    INSERT INTO claims VALUES ('other', 'csv', 2, 'B', 'claim', 2, 12);
    DELETE FROM claims WHERE workspace = 'other' AND run = 'csv' AND seq = 2;
    INSERT INTO runs VALUES ('other', 'probe', 0, NULL);
    BEGIN
      INSERT INTO claims VALUES ('other', 'probe', 1, 'A', 'claim', 1, 11);
      RAISE EXCEPTION 'duplicate event across runs';
    EXCEPTION WHEN unique_violation THEN NULL; END;
    DELETE FROM runs WHERE workspace = 'other' AND run = 'probe';
    BEGIN
      INSERT INTO claims VALUES ('other', 'csv', 2, 'B', 'second', 1, 12);
      RAISE EXCEPTION 'duplicate attempt';
    EXCEPTION WHEN unique_violation THEN NULL; END;
    BEGIN
      INSERT INTO claims VALUES ('other', 'csv', 2, 'B', 'second', 2, 11);
      RAISE EXCEPTION 'duplicate epoch';
    EXCEPTION WHEN unique_violation THEN NULL; END;
    BEGIN
      INSERT INTO merge_keys VALUES ('demo', 'merge-csv-2', 'tasks', 12, 'new-head');
      RAISE EXCEPTION 'reused action';
    EXCEPTION WHEN unique_violation THEN NULL; END;
    BEGIN
      INSERT INTO merge_keys VALUES ('demo', 'second', 'tasks', 12, 'h2');
      RAISE EXCEPTION 'duplicate merge';
    EXCEPTION WHEN unique_violation THEN NULL; END;
  END $$;

  CREATE VIEW result AS
    SELECT r.workspace, r.seq, r.owner, c.seq AS recorded, c.source
    FROM runs r LEFT JOIN claims c USING (workspace, run)
    ORDER BY r.workspace, c.seq;
}

teardown
{
  DROP VIEW result;
  DROP FUNCTION claim(text);
  DROP TABLE merge_keys, claims, runs;
}

session a
step a_begin    { BEGIN ISOLATION LEVEL READ COMMITTED; }
step a_claim    { SELECT claim('A'); }
step a_commit   { COMMIT; }
step a_rollback { ROLLBACK; }
step verify     { SELECT * FROM result; }

session b
step b_begin    { BEGIN ISOLATION LEVEL READ COMMITTED; }
step b_claim    { SELECT claim('B'); }
step b_commit   { COMMIT; }

permutation a_begin b_begin a_claim b_claim a_commit b_commit verify
permutation b_begin a_begin b_claim a_claim b_commit a_commit verify
permutation a_begin b_begin a_claim b_claim a_rollback b_commit verify
