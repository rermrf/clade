//! Closed-loop migration and browser acceptance, only on a fresh Compose project.
use postgres::{Client, NoTls};
use serde_json::Value;
use std::{env, process::Command};

#[path = "support/permit_recovery.rs"]
mod permit_recovery;
#[path = "support/work.rs"]
mod work;

fn db() -> Client {
    database("postgres")
}

fn database(name: &str) -> Client {
    let config = |key: &str| env::var(format!("CLADE_M1_TEST_{key}")).unwrap();
    let mut client = Client::configure()
        .host("127.0.0.1")
        .port(config("PORT").parse().unwrap())
        .user("clade_m0")
        .dbname(name)
        .password(config("PASSWORD"))
        .connect(NoTls)
        .unwrap();
    let path: String = client.query_one("SHOW data_directory", &[]).unwrap().get(0);
    assert_eq!(path, config("DATA"));
    assert!(path.starts_with("/var/lib/postgresql/data/clade-pg-"));
    client
}

fn isolated(program: &str) -> Command {
    let mut child = Command::new(program);
    child
        .env("CLADE_PG_DATABASE", "postgres")
        .env("CLADE_PG_USER", "clade_m0")
        .env("CLADE_PG_PORT", env::var("CLADE_M1_TEST_PORT").unwrap())
        .env(
            "CLADE_PG_PASSWORD",
            env::var("CLADE_M1_TEST_PASSWORD").unwrap(),
        )
        .env("CLADE_WORKSPACE", "browser")
        .env("CLADE_PROFILE", "production");
    child
}

#[test]
#[ignore = "requires isolated Docker and Chrome: check.ps1 -M3"]
fn m2_upgrade_and_browser_decisions() {
    let mut client = db();
    let mut tx = client.transaction().unwrap();
    tx.batch_execute(include_str!("../crates/store/migrations/001.sql"))
        .unwrap();
    tx.batch_execute("INSERT INTO clade.installation VALUES(true,1,false);INSERT INTO clade.workspaces(workspace) VALUES ('browser');").unwrap();
    tx.batch_execute(include_str!("../crates/store/migrations/002.sql"))
        .unwrap();
    tx.batch_execute("ALTER TABLE clade.revisions ADD CONSTRAINT needs_outline FOREIGN KEY(workspace,doc,rev) REFERENCES clade.outlines DEFERRABLE INITIALLY DEFERRED;
        CREATE TABLE clade.cards (sentinel int)").unwrap();
    tx.commit().unwrap();
    let failed = isolated(env!("CARGO_BIN_EXE_clade"))
        .arg("migrate")
        .output()
        .unwrap();
    assert_eq!(failed.status.code(), Some(2));
    assert_eq!(
        serde_json::from_slice::<Value>(&failed.stderr).unwrap()["error"],
        "database_error"
    );
    assert_eq!(
        client
            .query_one("SELECT version FROM clade.installation", &[])
            .unwrap()
            .get::<_, i32>(0),
        2
    );
    client
        .batch_execute("ALTER TABLE clade.cards RENAME TO test_sentinel")
        .unwrap();
    let installed = isolated(env!("CARGO_BIN_EXE_clade"))
        .arg("migrate")
        .output()
        .unwrap();
    assert!(installed.status.success());
    // Fail one ceremony and one audit insert. Sequences intentionally do not
    // roll back, so the next attempt can prove that the transaction did.
    client.batch_execute("
        CREATE SEQUENCE expire_once;
        CREATE FUNCTION expire_first() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
          IF NEW.account='chair' AND NEW.purpose='\"Login\"'::jsonb AND nextval('public.expire_once')=1
          THEN NEW.expires:=clock_timestamp()-interval '1 second'; END IF;
          RETURN NEW;
        END $$;
        CREATE TRIGGER expire BEFORE INSERT ON clade.ceremonies FOR EACH ROW EXECUTE FUNCTION expire_first();
        CREATE SEQUENCE fail_once;
        CREATE FUNCTION fail_report() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
          IF NEW.event->>'browser'='review' AND NEW.event->>'account'='safety' AND NEW.result ? 'seq'
            AND nextval('public.fail_once')=1 THEN RAISE EXCEPTION 'injected'; END IF;
          RETURN NEW;
        END $$;
        CREATE TRIGGER fail BEFORE INSERT ON clade.audit FOR EACH ROW EXECUTE FUNCTION fail_report();
        CREATE FUNCTION short_round() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
          IF NEW.plan='ZZ-101' THEN NEW.expires:=clock_timestamp()+interval '20 hours'; END IF;
          RETURN NEW;
        END $$;
        CREATE TRIGGER short_round BEFORE INSERT ON clade.cards FOR EACH ROW EXECUTE FUNCTION short_round();
    ").unwrap();
    let invite = || {
        isolated(env!("CARGO_BIN_EXE_clade"))
            .args(["invite", "renew", "source"])
            .output()
            .unwrap()
    };
    let initial = invite();
    assert!(initial.status.success());
    assert_eq!(invite().status.code(), Some(2));
    client.execute("UPDATE clade.people SET invite_until=clock_timestamp()-interval '1 second' WHERE account='renew'",&[]).unwrap();
    let renewed = invite();
    assert!(renewed.status.success());
    assert!(initial.stdout != renewed.stdout);
    let status = isolated("node")
        .arg("tests/browser/review.cjs")
        .env("CLADE_EXEC", env!("CARGO_BIN_EXE_clade"))
        .env("CLADE_WEB_PORT", "0")
        .status()
        .unwrap();
    assert!(status.success());
    let facts=client.query_one("SELECT (SELECT count(*) FROM clade.approvals),
        (SELECT count(*) FROM clade.run_cards), (SELECT count(*) FROM clade.reviews WHERE event#>>'{decision,action}'='approve'),
        (SELECT count(*) FROM clade.people WHERE passkey IS NOT NULL)",&[]).unwrap();
    assert_eq!(facts.get::<_, i64>(0), 3);
    assert_eq!(facts.get::<_, i64>(1), 2);
    assert_eq!(facts.get::<_, i64>(2), 4);
    assert_eq!(facts.get::<_, i64>(3), 5);
    for r in client
        .query("SELECT event,result FROM clade.audit", &[])
        .unwrap()
    {
        for i in 0..2 {
            let v: Value = r.get(i);
            for secret in [
                "clientDataJSON",
                "invitation",
                "authenticatorData",
                "attestationObject",
            ] {
                assert!(!v.to_string().contains(secret));
            }
        }
    }
}
