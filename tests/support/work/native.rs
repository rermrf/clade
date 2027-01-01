//! Real owner CLI + immutable PostgreSQL closure, in disposable test databases only.
use super::*;
use clade_engine::project::candidate::hash;
use std::path::Path;
const OWNER: &[&str] = &["baseline", "-"];
const B: &str = "62ca0ce74730c6448dd3e7a398d3846b964cd7e2";
pub(super) fn stage(lab: &Lab, dir: &Path, base: Value, source: &str) -> Value {
    let mut cmd = lab.command(CLI);
    cmd.env("CLADE_BASELINE_REPO", dir);
    lab.invoke_command(cmd,OWNER,Some(json!({"op":"stage","repo_id":"local-books","source_ref":source,"base":base,"policy":{"max_bytes":4194304,"max_objects":4096,"page_size":32,"storage_bytes":16777216,"grace_seconds":1}})),None)
}
fn lifecycle(lab: &Lab, r: &Value, op: &str, expected: Option<&str>) -> Value {
    let mut command = json!({"op":op,"repo_id":"local-books","snapshot":r["snapshot"]});
    if matches!(op, "hold" | "release") {
        command["reason"] = json!("backup-1");
    }
    lab.invoke(OWNER, Some(command), expected)
}
pub(super) fn pin(r: &Value) -> Value {
    let mut a = parse(AUTH);
    let mut reader = parse(include_str!("../../../fixtures/m5-5/reader.json"));
    reader["capability"] = parse(include_str!("../../../fixtures/m5-5/editor-cap.json"));
    reader["optional"] = json!([]);
    a["reader"] = reader;
    a["schema"] = json!(2);
    a["compile"] = json!(["src/catalog/search.cjs", "src/catalog/search.test.cjs"]);
    a["baseline"] = r["baseline"].clone();
    a["base"] = a["baseline"]["base"].clone();
    a["tree"] = a["baseline"]["base_tree"].clone();
    a["model_image"] = json!(std::env::var("CLADE_MODEL_IMAGE").unwrap());
    a["locks"] = json!([{"path":"go.sum","sha256":hash(b"go.sum")}]);
    json!({"op":"pin","repo_id":"local-books","snapshot":r["snapshot"],"rev":1,"policy_rev":1,"authority":a.to_string()})
}
#[test]
#[ignore = "disposable PostgreSQL and local Git history: check.ps1 -M3"]
fn full_clade_snapshot_retention_and_restore() {
    let mut lab = Lab::new("work_baseline");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let base = json!({"algorithm":"sha1","value":B});
    let r = stage(&lab, dir, base, "original");
    println!(
        "native manifest {} snapshot {}",
        r["baseline"]["manifest_sha256"], r["snapshot"]
    );
    assert_eq!(
        stage(&lab, dir, json!({"algorithm":"sha1","value":B}), "original"),
        r
    );
    let b = &r["baseline"];
    assert_eq!(
        b["base_tree"]["value"],
        "275456bdc9e6f093e337d7d1a5a84bb60b763f71"
    );
    assert_eq!(b["file_count"], 201);
    assert_eq!(b["byte_count"], 1970811);
    let mut entries = vec![];
    for page in 0..7 {
        let v = lab.invoke(
            OWNER,
            Some(json!({"op":"page","repo_id":"local-books","snapshot":r["snapshot"],"page":page})),
            None,
        );
        assert_eq!(v["pages"], 7);
        entries.extend(v["entries"].as_array().unwrap().iter().cloned());
    }
    assert_eq!(entries.len(), 201);
    assert_eq!(
        entries
            .iter()
            .filter(|v| v["path"].as_str().unwrap().starts_with('.'))
            .count(),
        12
    );
    assert_eq!(
        clade_engine::project::digest_version("manifest", &entries, 2).unwrap(),
        b["manifest_sha256"]
    );
    // The fixture registry expects go.sum; a valid Clade snapshot cannot supply that lock.
    lab.invoke(OWNER, Some(pin(&r)), Some("baseline_mismatch"));
    assert_eq!(lab.count("work_authorities"), 0);
    let lock = entries.iter().find(|e| e["path"] == "Cargo.lock").unwrap();
    lab.registry["rev"] = json!(2);
    lab.registry["body"]["allowed"]["read_rules"] = json!(["src/**"]);
    lab.registry["body"]["allowed"]["toolchain"]["lock_inputs"] =
        json!([{"path":"Cargo.lock","sha256":lock["sha256"]}]);
    lab.register();
    let mut cmd = pin(&r);
    let mut auth = parse(cmd["authority"].as_str().unwrap());
    auth["compile"] = json!(["src/main.rs"]);
    auth["locks"] = lab.registry["body"]["allowed"]["toolchain"]["lock_inputs"].clone();
    cmd["authority"] = json!(auth.to_string());
    cmd["policy_rev"] = json!(2);
    let mut drift = cmd.clone();
    let mut changed = auth.clone();
    changed["locks"][0]["sha256"] = json!(hash(b"wrong"));
    drift["authority"] = json!(changed.to_string());
    lab.invoke(OWNER, Some(drift), Some("baseline_mismatch"));
    assert_eq!(lab.count("work_authorities"), 0);
    assert_eq!(lab.count("baseline_roots"), 0);
    lab.invoke(OWNER, Some(cmd), None);
    assert_eq!(lab.count("baseline_roots"), 1);
    assert!(lab.db.query_one("SELECT octet_length(record)<1048576 AND record NOT LIKE '%UNREAD-CONTENT%' AND record NOT LIKE '%[workspace]%' FROM clade.work_authorities",&[]).unwrap().get::<_,bool>(0));
    let pinned = lab.count("baseline_objects");
    let r = stage(
        &lab,
        dir,
        json!({"algorithm":"sha1","value":B}),
        "temporary",
    );
    lifecycle(&lab, &r, "hold", None);
    lifecycle(&lab, &r, "retire", None);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    lifecycle(&lab, &r, "collect", Some("snapshot_retained"));
    assert!(
        lab.db
            .execute("DELETE FROM clade.baseline_objects", &[])
            .is_err()
    );
    assert!(
        lab.db
            .execute("UPDATE clade.baseline_objects SET content=''", &[])
            .is_err()
    );
    assert_eq!(
        lab.invoke(OWNER, Some(json!({"op":"verify_all"})), None)["verified"],
        2
    );
    lifecycle(&lab, &r, "release", None);
    lifecycle(&lab, &r, "collect", None);
    lifecycle(&lab, &r, "verify", Some("material_unavailable"));
    assert_eq!(lab.count("baseline_objects"), pinned);
    let before = lab.invoke(OWNER, Some(json!({"op":"verify_all"})), None);
    assert_eq!(before, json!({"verified":1,"roots":1,"sealed":0}));
    // Two simultaneous connections: a read pins the workspace until commit.
    let mut other = database(lab.name);
    let mut tx = other.transaction().unwrap();
    tx.query_one(
        "SELECT 1 FROM clade.workspaces WHERE workspace='library' FOR UPDATE",
        &[],
    )
    .unwrap();
    let mut concurrent = lab
        .command(CLI)
        .args(OWNER)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    concurrent
        .stdin
        .take()
        .unwrap()
        .write_all(
            json!({"op":"retire","repo_id":"local-books","snapshot":b["manifest_ref"]})
                .to_string()
                .as_bytes(),
        )
        .unwrap();
    let mut blocked = false;
    for _ in 0..100 {
        tx.batch_execute("SELECT pg_stat_clear_snapshot()").unwrap();
        if tx.query_one("SELECT EXISTS(SELECT FROM pg_stat_activity WHERE pg_backend_pid()=ANY(pg_blocking_pids(pid)))",&[]).unwrap().get::<_,bool>(0){blocked=true;break;}
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(blocked);
    tx.commit().unwrap();
    assert_eq!(concurrent.wait().unwrap().code(), Some(2));
    restore(&lab, &before);
}
#[test]
#[ignore = "disposable PostgreSQL, Chrome, Docker: check.ps1 -M3"]
fn native_proofs_and_recovery() {
    // Read the explicit selector once: the same verified engine pair runs both formats.
    let mut input = String::new();
    let peer = if std::env::var("CLADE_M4_HANDOFF").as_deref() == Ok("yes") {
        std::io::stdin().read_line(&mut input).unwrap();
        Some(input.trim())
    } else {
        None
    };
    for (name, format) in [("work_native", "sha1"), ("work_wide", "sha256")] {
        let mut lab = Lab::new(name);
        let dir = tempfile::tempdir().unwrap();
        let output=lab.command("node").args(["-e","const {repo}=require('./tests/browser/candidate-repo.cjs');process.stdout.write(repo(process.argv[1],'source').base)"]).arg(dir.path()).output().unwrap();
        assert!(output.status.success());
        let base = json!({"algorithm":format,"value":String::from_utf8(output.stdout).unwrap()});
        let r = stage(&lab, &dir.path().join("source"), base.clone(), "books");
        dir.close().unwrap();
        let cmd = pin(&r);
        let mut wrong = cmd.clone();
        let mut a = parse(wrong["authority"].as_str().unwrap());
        a["compile"] = json!(["src/catalog/search.cjs"]);
        wrong["authority"] = json!(a.to_string());
        lab.invoke(OWNER, Some(wrong), None);
        lab.proposal["base"] = base.clone();
        lab.proposal["paths"] = json!(["src/catalog/search.cjs", "src/catalog/search.test.cjs"]);
        lab.invoke(&["apply","-"],Some(json!({"schema":"clade.project.v2","workspace":"library","request_id":"narrow","base_rev":0,"op":"work.propose","payload":lab.proposal})),Some("unsupported_capability"));
        let mut impossible = cmd.clone();
        let mut auth = parse(cmd["authority"].as_str().unwrap());
        auth["compile"] = json!(["src/catalog/missing.cjs"]);
        impossible["authority"] = json!(auth.to_string());
        impossible["rev"] = json!(2);
        lab.invoke(OWNER, Some(impossible), Some("baseline_mismatch"));
        let mut cmd = cmd;
        cmd["rev"] = json!(2);
        lab.invoke(OWNER, Some(cmd), None);
        lifecycle(&lab, &r, "retire", Some("snapshot_retained"));
        let record: String = lab
            .db
            .query_one(
                "SELECT record FROM clade.work_authorities ORDER BY rev DESC LIMIT 1",
                &[],
            )
            .unwrap()
            .get(0);
        assert!(
            record.len() < 1048576
                && !record.contains("UNREAD-CONTENT")
                && !record.contains("\"content\"")
        );
        lab.proposal["base"] = base;
        lab.proposal["paths"] = json!(["src/catalog/search.cjs", "src/catalog/search.test.cjs"]);
        lab.apply(
            "work.propose",
            "old",
            0,
            &lab.proposal,
            Some("unsupported_version"),
        );
        lab.invoke(&["apply","-"],Some(json!({"schema":"clade.project.v2","workspace":"library","request_id":"native","base_rev":0,"op":"work.propose","payload":lab.proposal})),None);
        let q = json!({"workspace":"library","op":"work.get","payload":{"order":"work-1"},"schema":"clade.project.v2"});
        let work = lab.invoke(&["query", "-"], Some(q), None);
        assert_eq!(work["bundle"]["schema"], "clade.work.v2");
        assert_eq!(
            work["bundle"]["scope"]["allowed_reads"],
            lab.proposal["paths"]
        );
        let mut bad = pin(&r);
        let mut a = parse(bad["authority"].as_str().unwrap());
        a["verify"]["principal"] = json!("wrong");
        bad["authority"] = json!(a.to_string());
        bad["rev"] = json!(3);
        lab.invoke(OWNER, Some(bad), Some("baseline_mismatch"));
        assert_eq!(lab.count("work_authorities"), 2);
        assert_eq!(lab.count("work_withdrawals"), 0);
        publication::interrupt(&mut lab);
        lab.browser_with_peer(peer);
        assert_eq!(lab.count("change_sets"), 1);
        if peer.is_some() {
            let rows=lab.db.query("SELECT device,status,epoch,expires FROM clade.work_attempts WHERE epoch>0 ORDER BY epoch",&[]).unwrap();
            assert_eq!(rows.len(), 2);
            assert_ne!(rows[0].get::<_, &str>(0), rows[1].get::<_, &str>(0));
            assert_eq!(rows[0].get::<_, &str>(1), "expired");
            assert_eq!(rows[1].get::<_, &str>(1), "sealed");
            assert_eq!(rows[0].get::<_, i64>(2) + 1, rows[1].get::<_, i64>(2));
            assert_eq!(rows[0].get::<_, i64>(3), rows[1].get::<_, i64>(3));
            assert_eq!(lab.db.query_one("SELECT count(*) FROM clade.context_requests WHERE result->>'kind'='sealed' AND result->>'schema'='clade.device.v3'",&[]).unwrap().get::<_,i64>(0),1);
            assert_eq!(
                lab.db
                    .query_one(
                        "SELECT count(*) FROM clade.publication_intents WHERE action='materialize'",
                        &[]
                    )
                    .unwrap()
                    .get::<_, i64>(0),
                1
            );
        }
        // Full receipt verification runs before the disposable service keys and cache are destroyed.
        assert!(lab.db.query_one("SELECT record->>'schema'='2' AND record#>>'{body,baseline,format}'=$1 FROM clade.change_sets",&[&format]).unwrap().get::<_,bool>(0));
        lab.invoke(
            &["query", "-"],
            Some(json!({"op":"devices"})),
            Some("recovery_required"),
        );
        if let Some(selection) = peer {
            let mode = if selection == "local" {
                "local-rehearsal"
            } else {
                "docker-peer"
            };
            println!("PASS: G1 verified {mode} {format}");
        }
    }
}

// Both the source and restore destination are private to this invocation of check.ps1.
pub(super) fn restored_copy(lab: &Lab) -> Lab {
    let data = std::env::var("CLADE_M1_TEST_DATA").unwrap();
    let name = data.strip_prefix("/var/lib/postgresql/data/").unwrap();
    assert!(
        name.starts_with("clade-pg-")
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    );
    let host = std::env::var("CLADE_DOCKER_ENDPOINT").unwrap();
    assert!(host.starts_with("npipe:////./pipe/") || host.starts_with("unix:///"));
    let exec = |args: &[&str]| {
        let mut cmd = Command::new("docker");
        cmd.args(["--host", &host, "exec", &format!("{name}-postgres-1")])
            .args(args);
        assert!(cmd.status().unwrap().success());
    };
    db().batch_execute("CREATE DATABASE work_restored").unwrap();
    exec(&[
        "pg_dump",
        "-U",
        "clade_m0",
        "-Fc",
        "-f",
        "/tmp/snapshot.dump",
        lab.name,
    ]);
    exec(&[
        "pg_restore",
        "-U",
        "clade_m0",
        "--exit-on-error",
        "-d",
        "work_restored",
        "/tmp/snapshot.dump",
    ]);
    Lab {
        name: "work_restored",
        db: database("work_restored"),
        registry: Value::Null,
        proposal: Value::Null,
    }
}

pub(super) fn agent_backup(lab: &mut Lab) {
    let verify = || Some(json!({"op":"verify_all"}));
    let source = lab.invoke(OWNER, verify(), None);
    assert_eq!(source["sealed"], 1);
    let sealed = |db: &mut Lab| {
        assert_eq!(db.count("publication_bindings"), 0);
        assert_eq!(db.count("publication_intents"), 0);
        assert_eq!(db.count("publication_receipts"), 0);
        assert!(
            db.db
                .query_opt(
                    "SELECT 1 FROM clade.work_attempts WHERE status='leased' LIMIT 1",
                    &[]
                )
                .unwrap()
                .is_none()
        );
        db.db
            .query_one("SELECT reference FROM clade.change_sets", &[])
            .unwrap()
            .get::<_, String>(0)
    };
    let reference = sealed(lab);
    let mut copy = restored_copy(lab);
    assert_eq!(sealed(&mut copy), reference);
    assert_eq!(copy.invoke(OWNER, verify(), None), source);
    println!("PASS: G3 restored sealed archive before device removal {reference}");
}

fn restore(lab: &Lab, expected: &Value) {
    let mut replica = restored_copy(lab);
    let verify = || Some(json!({"op":"verify_all"}));
    lifecycle(
        &replica,
        &json!({"snapshot":"a".repeat(64)}),
        "verify",
        Some("recovery_required"),
    );
    replica.db.execute("INSERT INTO clade.people(workspace,account,handle,duty,invitation,invite_until) VALUES('library','invited','unused','approver','temporary',clock_timestamp()+interval '15 minutes')",&[]).unwrap();
    let frozen = replica.invoke(OWNER, Some(json!({"op":"freeze"})), None);
    assert!(replica.db.query_one("SELECT invitation IS NULL AND invite_until<=clock_timestamp() FROM clade.people WHERE account='invited'",&[]).unwrap().get::<_,bool>(0));
    assert_eq!(replica.invoke(OWNER, verify(), None), *expected);
    let mut resume = json!({"op":"resume","generation":frozen["generation"],"reconciliation":hash(b"isolated reconciliation")});
    replica.invoke(OWNER, Some(resume.clone()), None);
    replica.invoke(OWNER, Some(resume.clone()), Some("recovery_required"));
    let edge = replica
        .db
        .query_one("SELECT repo_id,snapshot,rev FROM clade.baseline_roots", &[])
        .unwrap();
    replica.db.batch_execute("ALTER TABLE clade.baseline_roots DISABLE TRIGGER immutable;DELETE FROM clade.baseline_roots;ALTER TABLE clade.baseline_roots ENABLE TRIGGER immutable").unwrap();
    let id = edge.get::<_, &str>(1);
    assert!(
        replica
            .db
            .query_one(
                "SELECT clade.baseline_needed('library','local-books',$1)",
                &[&id]
            )
            .unwrap()
            .get::<_, bool>(0)
    );
    replica.invoke(OWNER, verify(), Some("material_unavailable"));
    lifecycle(
        &replica,
        &json!({"snapshot":id}),
        "retire",
        Some("recovery_required"),
    );
    replica
        .db
        .execute(
            "INSERT INTO clade.baseline_roots VALUES('library',$1,$2,$3)",
            &[&edge.get::<_, &str>(0), &id, &edge.get::<_, i64>(2)],
        )
        .unwrap();
    resume["generation"] = json!(2);
    replica.invoke(OWNER, Some(resume), None);
    // Simulate a damaged backup in the disposable restored copy only.
    replica.db.batch_execute("ALTER TABLE clade.baseline_objects DISABLE TRIGGER guard_object; DELETE FROM clade.baseline_objects WHERE kind='commit'; ALTER TABLE clade.baseline_objects ENABLE TRIGGER guard_object").unwrap();
    replica.invoke(OWNER, verify(), Some("material_unavailable"));
    assert_eq!(replica.count("publication_intents"), 0);
}

#[test]
#[ignore = "disposable PostgreSQL: check.ps1 -M3"]
fn v11_upgrade_and_failed_staging_are_atomic() {
    db().batch_execute("CREATE DATABASE work_vprev").unwrap();
    let mut lab = Lab {
        name: "work_vprev",
        db: database("work_vprev"),
        registry: Value::Null,
        proposal: Value::Null,
    };
    let migrations = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/store/migrations");
    for n in 1..=11 {
        let sql = std::fs::read_to_string(migrations.join(format!("{n:03}.sql"))).unwrap();
        lab.db.batch_execute(&sql).unwrap();
        if n == 1 {
            lab.db.batch_execute("INSERT INTO clade.installation VALUES(true,1,false);INSERT INTO clade.workspaces(workspace) VALUES('library')").unwrap();
        }
    }
    lab.db
        .batch_execute("ALTER TABLE clade.installation ADD CONSTRAINT test_stop CHECK(version=11)")
        .unwrap();
    lab.invoke(
        OWNER,
        Some(json!({"op":"verify_all"})),
        Some("profile_mismatch"),
    );
    lab.invoke(&["migrate"], None, Some("database_error"));
    assert!(lab.db.query_one("SELECT version=11 AND to_regclass('clade.baseline_objects') IS NULL FROM clade.installation",&[]).unwrap().get::<_,bool>(0));
    lab.db
        .batch_execute("ALTER TABLE clade.installation DROP CONSTRAINT test_stop")
        .unwrap();
    for _ in 0..2 {
        assert_eq!(lab.invoke(&["migrate"], None, None)["storage_version"], 13);
    }
    lab.db
        .batch_execute(
            "ALTER TABLE clade.baseline_objects ADD CONSTRAINT interrupt CHECK(kind<>'tree')",
        )
        .unwrap();
    let mut cmd = lab.command(CLI);
    cmd.env("CLADE_BASELINE_REPO", env!("CARGO_MANIFEST_DIR"));
    lab.invoke_command(cmd,OWNER,Some(json!({"op":"stage","repo_id":"local-books","source_ref":"interrupt","base":{"algorithm":"sha1","value":B},"policy":{"max_bytes":4194304,"max_objects":4096,"page_size":32,"storage_bytes":16777216,"grace_seconds":1}})),Some("database_error"));
    for table in [
        "baselines",
        "baseline_objects",
        "git_identities",
        "baseline_roots",
        "work_authorities",
    ] {
        assert_eq!(lab.count(table), 0);
    }
}

#[test]
#[ignore = "disposable PostgreSQL: check.ps1 -M3"]
fn superseded_unused_roots_and_bounded_storage() {
    let mut lab = Lab::new("work_retention");
    let dir = tempfile::tempdir().unwrap();
    let output=lab.command("node").args(["-e","const {repo}=require('./tests/browser/candidate-repo.cjs');process.stdout.write(repo(process.argv[1],'source').base)"]).arg(dir.path()).output().unwrap();
    assert!(output.status.success());
    let base = json!({"algorithm":"sha256","value":String::from_utf8(output.stdout).unwrap()});
    let dir_path = dir.path().join("source");
    let existing_pin = |r: &Value| {
        let mut cmd = pin(r);
        let mut a = parse(cmd["authority"].as_str().unwrap());
        a["compile"] = json!(["src/catalog/search.cjs"]);
        cmd["authority"] = json!(a.to_string());
        cmd
    };
    // Queue both operations behind a third connection, observing the two
    // blocked PIDs before releasing the lock. The loser must see the winner.
    for pin_first in [false, true] {
        let source = if pin_first { "first" } else { "retired" };
        let r = stage(&lab, &dir_path, base.clone(), source);
        let mut cx = database(lab.name);
        let mut tx = cx.transaction().unwrap();
        tx.query_one(
            "SELECT FROM clade.workspaces WHERE workspace='library' FOR UPDATE",
            &[],
        )
        .unwrap();
        let mut jobs = vec![];
        for is_pin in [pin_first, !pin_first] {
            let msg = if is_pin {
                existing_pin(&r)
            } else {
                json!({"op":"retire","repo_id":"local-books","snapshot":r["snapshot"]})
            };
            let mut child = lab
                .command(CLI)
                .args(OWNER)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(msg.to_string().as_bytes())
                .unwrap();
            jobs.push(child);
            let mut n = 0;
            for _ in 0..100 {
                tx.batch_execute("SELECT pg_stat_clear_snapshot()").unwrap();
                n=tx.query_one("SELECT count(*) FROM pg_stat_activity WHERE datname=current_database() AND cardinality(pg_blocking_pids(pid))>0",&[]).unwrap().get::<_,i64>(0);
                if n == jobs.len() as i64 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(n, jobs.len() as i64);
        }
        tx.commit().unwrap();
        assert!(jobs.remove(0).wait_with_output().unwrap().status.success());
        let lost = jobs.remove(0).wait_with_output().unwrap();
        assert_eq!(lost.status.code(), Some(2));
        assert_eq!(
            serde_json::from_slice::<Value>(&lost.stderr).unwrap()["error"],
            if pin_first {
                "snapshot_retained"
            } else {
                "stale_binding"
            }
        );
        assert_eq!(lab.count("work_authorities"), i64::from(pin_first));
        if !pin_first {
            std::thread::sleep(std::time::Duration::from_millis(1050));
            lifecycle(&lab, &r, "collect", None);
        }
    }
    let first = stage(&lab, &dir_path, base.clone(), "first");
    lifecycle(&lab, &first, "retire", Some("snapshot_retained"));
    let second = stage(&lab, &dir_path, base.clone(), "later");
    let mut next = existing_pin(&second);
    next["rev"] = json!(2);
    lab.invoke(OWNER, Some(next), None);
    lifecycle(&lab, &first, "retire", None);
    lifecycle(&lab, &first, "collect", Some("snapshot_retained"));
    std::thread::sleep(std::time::Duration::from_millis(1100));
    lifecycle(&lab, &first, "collect", None);
    lifecycle(&lab, &second, "verify", None);
    let used: i64 = lab
        .db
        .query_one("SELECT sum(stored_bytes)::bigint FROM clade.baselines WHERE descriptor->>'source_ref'<>'retired'", &[])
        .unwrap()
        .get(0);
    let mut cmd = lab.command(CLI);
    cmd.env("CLADE_BASELINE_REPO", dir_path);
    // Two live images fit, but two plus the permanent descriptor/ledger don't.
    lab.invoke_command(cmd,OWNER,Some(json!({"op":"stage","repo_id":"local-books","source_ref":"third","base":base,"policy":{"max_bytes":4194304,"max_objects":4096,"page_size":32,"storage_bytes":used,"grace_seconds":1}})),Some("storage_quota"));
    assert_eq!(
        lab.invoke(OWNER, Some(json!({"op":"verify_all"})), None),
        json!({"verified":1,"roots":2,"sealed":0})
    );
}

#[test]
#[ignore = "isolated PostgreSQL, Chrome and Docker: check.ps1 -M3"]
fn frozen_receipt_only_recovers_the_original_materialization() {
    for name in ["work_frozen", "work_missing"] {
        let mut lab = Lab::new(name);
        let dir = tempfile::tempdir().unwrap();
        let output=lab.command("node").args(["-e","const {repo}=require('./tests/browser/candidate-repo.cjs');process.stdout.write(repo(process.argv[1],'source').base)"]).arg(dir.path()).output().unwrap();
        assert!(output.status.success());
        let base = json!({"algorithm":"sha1","value":String::from_utf8(output.stdout).unwrap()});
        let r = stage(&lab, &dir.path().join("source"), base.clone(), "frozen");
        dir.close().unwrap();
        lab.invoke(OWNER, Some(pin(&r)), None);
        lab.proposal["base"] = base;
        lab.proposal["paths"] = json!(["src/catalog/search.cjs", "src/catalog/search.test.cjs"]);
        lab.invoke(&["apply","-"],Some(json!({"schema":"clade.project.v2","workspace":"library","request_id":"native","base_rev":0,"op":"work.propose","payload":lab.proposal})),None);
        publication::interrupt(&mut lab);
        lab.browser();
        let n = if name == "work_missing" { 2 } else { 1 };
        assert_eq!(lab.count("publication_intents"), n);
        assert_eq!(lab.count("publication_receipts"), n);
        assert_eq!(lab.count("work_withdrawals"), 1);
    }
}

// Named checkpoints in the isolated, already sealed test database. Check one
// damaged link at a time, then restore it before moving the actual Git cache.
pub(super) fn archive_fault(lab: &mut Lab, fault: &str) {
    assert!(matches!(lab.name, "work_native" | "work_wide"));
    let sql=match fault {
        "activation"=>"CREATE TEMP TABLE saved_grant AS SELECT * FROM clade.work_grants WHERE effect='activate';
            ALTER TABLE clade.work_grants DISABLE TRIGGER immutable;
            DELETE FROM clade.work_grants WHERE effect='activate';
            ALTER TABLE clade.work_grants ENABLE TRIGGER immutable",
        "restore-activation"=>"INSERT INTO clade.work_grants SELECT * FROM saved_grant",
        "authority"=>"CREATE TEMP TABLE old_auth AS SELECT * FROM clade.work_authorities;
            ALTER TABLE clade.work_authorities DISABLE TRIGGER immutable;
            UPDATE clade.work_authorities SET record=jsonb_set(record::jsonb,'{ttl_seconds}','900')::text WHERE rev=2;
            ALTER TABLE clade.work_authorities ENABLE TRIGGER immutable",
        "restore-authority"=>"ALTER TABLE clade.work_authorities DISABLE TRIGGER immutable;
            UPDATE clade.work_authorities a SET record=o.record FROM old_auth o WHERE a.rev=o.rev;
            ALTER TABLE clade.work_authorities ENABLE TRIGGER immutable",
        "part"=>"CREATE TEMP TABLE saved_parts AS SELECT p.* FROM clade.candidate_parts p JOIN clade.change_sets USING(workspace,digest,epoch) WHERE part=0 ORDER BY path LIMIT 1;
            ALTER TABLE clade.candidate_parts DISABLE TRIGGER retain_part;
            DELETE FROM clade.candidate_parts p USING saved_parts s WHERE (p.workspace,p.digest,p.epoch,p.path,p.part)=(s.workspace,s.digest,s.epoch,s.path,s.part);
            ALTER TABLE clade.candidate_parts ENABLE TRIGGER retain_part",
        "restore-part"=>"INSERT INTO clade.candidate_parts SELECT * FROM saved_parts",
        "consumed"=>"CREATE TEMP TABLE old_turn AS SELECT r.* FROM clade.context_requests r JOIN clade.change_sets USING(workspace,digest,epoch) WHERE result->>'kind'='consumed';
            ALTER TABLE clade.context_requests DISABLE TRIGGER immutable_context;
            DELETE FROM clade.context_requests r USING old_turn t WHERE r.seq=t.seq;
            ALTER TABLE clade.context_requests ENABLE TRIGGER immutable_context",
        "restore-consumed"=>"INSERT INTO clade.context_requests OVERRIDING SYSTEM VALUE SELECT * FROM old_turn",
        "proposal"=>"CREATE TEMP TABLE old_proposal AS SELECT * FROM clade.proposals;
            ALTER TABLE clade.proposals DISABLE TRIGGER immutable;
            DELETE FROM clade.proposals;
            ALTER TABLE clade.proposals ENABLE TRIGGER immutable",
        "restore-proposal"=>"INSERT INTO clade.proposals SELECT * FROM old_proposal",
        _=>panic!("unknown test fault"),
    };
    lab.db.batch_execute(sql).unwrap();
}
