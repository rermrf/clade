//! Isolated upgrade and end-to-end delivery. Never use a caller's database.
#![cfg(feature = "delivery-lab")]
use postgres::{Client, NoTls};
use serde_json::{Value, json};
use std::{env, process::Command};

#[test]
#[ignore = "requires disposable Docker lab and Chrome: check.ps1 -M5"]
fn trusted_delivery() {
    let config = |key: &str| env::var(format!("CLADE_M1_TEST_{key}")).unwrap();
    let mut db = Client::configure()
        .host("127.0.0.1")
        .port(config("PORT").parse().unwrap())
        .user("clade_m0")
        .dbname("postgres")
        .password(config("PASSWORD"))
        .connect(NoTls)
        .unwrap();
    let path: String = db.query_one("SHOW data_directory", &[]).unwrap().get(0);
    assert_eq!(path, config("DATA"));
    assert!(path.starts_with("/var/lib/postgresql/data/clade-pg-"));
    let isolated = |bin: &str| {
        let mut cmd = Command::new(bin);
        cmd.env("CLADE_PG_DATABASE", "postgres")
            .env("CLADE_PG_USER", "clade_m0")
            .env("CLADE_PG_PORT", config("PORT"))
            .env("CLADE_PG_PASSWORD", config("PASSWORD"))
            .env("CLADE_WORKSPACE", "shipping")
            .env("CLADE_PROFILE", "production");
        cmd
    };
    let mut tx = db.transaction().unwrap();
    tx.batch_execute(include_str!("../crates/store/migrations/001.sql"))
        .unwrap();
    tx.batch_execute("INSERT INTO clade.installation VALUES(true,1,false);INSERT INTO clade.workspaces(workspace) VALUES ('shipping');").unwrap();
    tx.batch_execute(include_str!("../crates/store/migrations/002.sql"))
        .unwrap();
    tx.batch_execute("ALTER TABLE clade.revisions ADD CONSTRAINT needs_outline FOREIGN KEY(workspace,doc,rev) REFERENCES clade.outlines DEFERRABLE INITIALLY DEFERRED").unwrap();
    tx.batch_execute(include_str!("../crates/store/migrations/003.sql"))
        .unwrap();
    tx.batch_execute(include_str!("../crates/store/migrations/004.sql"))
        .unwrap();
    tx.batch_execute("INSERT INTO clade.devices(workspace,device,capability,fingerprint,revoked) VALUES('shipping','old','{}','unused',true); CREATE TABLE clade.as_built (sentinel int)").unwrap();
    tx.commit().unwrap();
    let cli = env!("CARGO_BIN_EXE_clade");
    let migrate = || isolated(cli).arg("migrate").output().unwrap();
    let failed = migrate();
    assert_eq!(failed.status.code(), Some(2));
    assert_eq!(
        serde_json::from_slice::<Value>(&failed.stderr).unwrap()["error"],
        "database_error"
    );
    let count = |db: &mut Client, sql: &str| db.query_one(sql, &[]).unwrap().get::<_, i64>(0);
    assert_eq!(
        count(
            &mut db,
            "SELECT version::bigint FROM clade.installation WHERE to_regclass('clade.delivery_intents') IS NULL"
        ),
        4
    );
    db.batch_execute("ALTER TABLE clade.as_built RENAME TO sentinel")
        .unwrap();
    for _ in 0..2 {
        let out = migrate();
        assert!(out.status.success());
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stdout).unwrap()["result"]["storage_version"],
            14
        );
    }
    assert_eq!(
        count(
            &mut db,
            "SELECT count(*) FROM clade.devices WHERE device='old' AND revoked"
        ),
        1
    );
    println!("PASS: atomic v4 rollback, upgrade, re-entry and old device preservation");
    let port: u16 = env::var("CLADE_LAB_PORT").unwrap().parse().unwrap();
    let policy = json!({"workspace":"shipping","owner":"lab","repository":"tasks","repository_id":17,"installation":19,"reviewer":51,"check_app":52,"merge_bot":53,"gateway":"lab","lab_port":port});
    assert!(
        isolated("node")
            .env("CLADE_EXEC", cli)
            .env("CLADE_WEB_PORT", "0")
            .env("CLADE_DELIVERY_POLICY", policy.to_string())
            .arg("tests/browser/delivery.cjs")
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(
        count(
            &mut db,
            "SELECT count(*) FROM clade.delivery_dispatches LEFT JOIN clade.delivery_receipts r USING(workspace,intent) WHERE r.intent IS NULL"
        ),
        0
    );
    assert_eq!(
        count(&mut db, "SELECT count(*) FROM clade.github_deliveries"),
        7
    );
    assert_eq!(count(&mut db, "SELECT count(*) FROM clade.as_built"), 4);
    assert!(
        db.execute("UPDATE clade.as_built SET appendix='{}'", &[])
            .is_err()
    );
    assert!(
        db.execute("DELETE FROM clade.production_approvals", &[])
            .is_err()
    );
    for code in [
        "delivery_conflict",
        "unsafe_preview",
        "smoke_failed",
        "target_mismatch",
        "approval_expired",
        "stale_binding",
        "environment_pending",
        "stage_budget_exhausted",
    ] {
        assert!(
            db.query_opt(
                "SELECT 1 FROM clade.audit WHERE result->>'error'=$1 LIMIT 1",
                &[&code]
            )
            .unwrap()
            .is_some(),
            "missing audit {code}"
        );
    }
    assert_eq!(
        count(
            &mut db,
            "SELECT count(*) FROM clade.audit WHERE event::text || result::text ~ 'clientDataJSON|authenticatorData|attestationObject|Bearer '"
        ),
        0
    );
    println!("PASS: receipts, immutable appendix and approvals, rejection audit");
}
