//! Lower-level historical rows for migration only, never evidence of browser approval.
use super::*;

#[test]
#[ignore = "disposable pre-cutover databases: check.ps1 -Offline -M3 -PermitRecovery"]
fn legacy_conflicts() {
    for (name, version) in [
        ("history_eleven", 11),
        ("history_twelve", 12),
        ("history_wrong_pr", 11),
        ("history_wrong_head", 12),
        ("history_numeric_oid", 12),
    ] {
        db().batch_execute(&format!("CREATE DATABASE {name}"))
            .unwrap();
        let mut c = database(name);
        for n in 1..=version {
            c.batch_execute(
                &std::fs::read_to_string(format!("crates/store/migrations/{n:03}.sql")).unwrap(),
            )
            .unwrap();
            if n == 1 {
                c.batch_execute("INSERT INTO clade.installation VALUES(true,1,false);INSERT INTO clade.workspaces(workspace) VALUES('library')").unwrap();
            }
        }
        let original = include_str!("permit_history.sql");
        let seed = match name {
            "history_wrong_pr" => original.replace("'number',42", "'number',43"),
            "history_wrong_head" => original.replacen("repeat('e',64)", "repeat('9',64)", 1),
            "history_numeric_oid" => original.replace("repeat('e',64)", "repeat('9',64)::numeric"),
            _ => original.to_owned(),
        };
        c.batch_execute(&seed).unwrap();
        for sql in [
            "INSERT INTO clade.work_grants(workspace,digest,effect,seq,target_key) VALUES('library',repeat('b',64),'merge',1,repeat('f',64))",
            "INSERT INTO clade.merge_permits SELECT workspace,reference,repeat('b',64),'new',expires_ms+900000,q FROM clade.merge_permits",
        ] {
            assert_eq!(
                c.batch_execute(sql).unwrap_err().code(),
                Some(&postgres::error::SqlState::UNIQUE_VIOLATION)
            );
        }
        println!(
            "PASS: E12 v{version} expired, both unchanged legacy keys reject successor (23505)"
        );
        let history = |c: &mut Client| {
            c.query_one("SELECT jsonb_build_array((SELECT jsonb_agg(w ORDER BY serial) FROM clade.work_orders w),(SELECT jsonb_agg(r ORDER BY account) FROM clade.work_reviews r),(SELECT jsonb_agg(g) FROM clade.work_grants g),(SELECT jsonb_agg(m) FROM clade.merge_permits m))::text",&[]).unwrap().get::<_,String>(0)
        };
        let before = history(&mut c);
        let migrate = |success: bool| {
            let out = isolated(env!("CARGO_BIN_EXE_clade"))
                .env("CLADE_WORKSPACE", "library")
                .env("CLADE_PG_DATABASE", name)
                .arg("migrate")
                .output()
                .unwrap();
            assert_eq!(
                out.status.success(),
                success,
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        c.batch_execute("ALTER TABLE clade.installation ADD CONSTRAINT stop_v13 CHECK(version<13)")
            .unwrap();
        migrate(false);
        assert!(c.query_one("SELECT version=$1 AND to_regclass('clade.permit_events') IS NULL FROM clade.installation",&[&version]).unwrap().get::<_,bool>(0));
        c.batch_execute("ALTER TABLE clade.installation DROP CONSTRAINT stop_v13")
            .unwrap();
        if name == "history_twelve" {
            c.batch_execute("INSERT INTO clade.work_withdrawals(workspace,digest,reason) VALUES('library',repeat('a',64),'withdrawn'); INSERT INTO clade.work_grants(workspace,digest,effect,seq,target_key) VALUES('library',repeat('b',64),'merge',1,repeat('1',64))").unwrap();
        }
        let expected = history(&mut c);
        if version == 11 {
            assert_eq!(before, expected);
        }
        c.batch_execute("ALTER TABLE clade.installation ADD CONSTRAINT stop_v14 CHECK(version<14)")
            .unwrap();
        migrate(false);
        assert!(c.query_one("SELECT version=$1 AND to_regclass('clade.shipments') IS NULL FROM clade.installation",&[&version]).unwrap().get::<_,bool>(0));
        c.batch_execute("ALTER TABLE clade.installation DROP CONSTRAINT stop_v14")
            .unwrap();
        migrate(true);
        migrate(true);
        assert_eq!(expected, history(&mut c));
        if name.starts_with("history_wrong") || name == "history_numeric_oid" {
            assert!(c.query_one("SELECT EXISTS(SELECT FROM clade.merge_quarantine) AND NOT EXISTS(SELECT FROM clade.permit_issues)",&[]).unwrap().get::<_,bool>(0));
            println!("PASS: {name} quarantined");
            continue;
        }
        assert!(c.query_one("SELECT version=14 AND legacy AND state='possibly_sent' AND generation=1 AND frozen=$1 AND revoked=$1 AND expires_ms<clade.now_ms() FROM clade.installation CROSS JOIN clade.permit_status",&[&(version==12)]).unwrap().get::<_,bool>(0));
        for sql in [
            "INSERT INTO clade.merge_permits SELECT * FROM clade.merge_permits",
            "DELETE FROM clade.merge_permits",
            "UPDATE clade.permit_events SET kind='expired'",
            "DELETE FROM clade.permit_issues",
            "INSERT INTO clade.work_grants(workspace,digest,effect,seq,target_key) VALUES('library',repeat('b',64),'merge',1,repeat('2',64))",
        ] {
            assert!(c.batch_execute(sql).is_err());
        }
        println!(
            "PASS: v{version} -> 14 rollback, reentry, immutable consumed history and uncertain gate"
        );
    }
}
