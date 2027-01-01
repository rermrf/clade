use super::*;

#[test]
#[ignore = "Chrome and disposable PostgreSQL: check.ps1 -M3"]
fn leased_sections_and_recorded_turns() {
    let mut lab = Lab::new("work_context");
    let write = |id: &str, command: Value| {
        lab.invoke(
            &["apply", "-"],
            Some(json!({"request_id":id,"command":command})),
            None,
        )
    };
    write(
        "decision",
        json!({"op":"page","id":"Decision","repository":"catalog","class":"note","body":"# 匹配\nOBSOLETE-蓝色书名\n# 匹配\nPRIVATE-SIBLING"}),
    );
    write(
        "revise",
        json!({"op":"replace","id":"Decision","base_rev":1,"body":"# 匹配\nPRIVATE-SIBLING\n# 匹配\nCURRENT-参考文字","confirm_rewrite":true}),
    );
    write(
        "notes",
        json!({"op":"page","id":"Notes","repository":"catalog","class":"note","body":"# 检索\nNOTES-LOCAL src catalog search go test"}),
    );
    write(
        "outside",
        json!({"op":"page","id":"Outside","class":"note","body":"# 匹配\nPRIVATE-OUTSIDE src catalog search go test"}),
    );
    write(
        "foreign",
        json!({"op":"page","id":"Foreign","repository":"other","class":"note","body":"# 匹配\nPRIVATE-FOREIGN"}),
    );
    let mut prior = parse(include_str!("../../../fixtures/m5-5/design.json"))["payload"].take();
    prior["id"] = json!("Prior");
    prior["draft"]["body"] = json!("# 检索\nOBSOLETE-旧设计");
    lab.apply("design", "older", 0, &prior, None);
    prior["draft"]["body"] = json!("# 检索\nPRIVATE-UNAPPROVED");
    lab.apply("design", "newer", 1, &prior, None);
    let mut a = parse(AUTH);
    a["reader"] = parse(include_str!("../../../fixtures/m5-5/reader.json"));
    a["reads"] = json!(16);
    for name in ["Foreign", "Outside"] {
        let mut bad = a.clone();
        bad["reader"]["optional"][0]["document"]["id"] = json!(name);
        lab.authority(&bad);
        lab.apply(
            "work.propose",
            name,
            0,
            &lab.proposal,
            Some("invalid_source"),
        );
    }
    lab.authority(&a);
    lab.propose("first", 0);
    lab.browser();
    assert_eq!(lab.count("jobs"), 0);
    assert_eq!(lab.count("delivery_intents"), 0);
    assert!(
        lab.db
            .query_one(
                "SELECT count(*)>0 FROM clade.context_requests WHERE result->>'kind'='consumed'",
                &[]
            )
            .unwrap()
            .get::<_, bool>(0)
    );
    assert!(lab.db.query_one("SELECT NOT EXISTS(SELECT 1 FROM (SELECT to_jsonb(c)::text v FROM clade.context_requests c UNION ALL SELECT to_jsonb(a)::text FROM clade.audit a WHERE event->>'protocol'='clade.device.v2') q WHERE v ~ 'PRIVATE-|OBSOLETE-|CURRENT-|NOTES-|不要记录搜索内容|按书名精确匹配|turn/start')",&[]).unwrap().get::<_,bool>(0));
    assert!(
        lab.db
            .execute("DELETE FROM clade.context_requests", &[])
            .is_err()
    );
    assert_eq!(
        lab.db
            .query_one(
                "SELECT count(*) FROM clade.work_attempts WHERE status='leased'",
                &[]
            )
            .unwrap()
            .get::<_, i64>(0),
        0
    );
}

#[test]
#[ignore = "disposable PostgreSQL: check.ps1 -M3"]
fn v8_upgrade_is_atomic_and_reentrant() {
    let name = "work_upgrade";
    db().batch_execute("CREATE DATABASE work_upgrade").unwrap();
    let mut db = database(name);
    db.batch_execute(include_str!("../../../crates/store/migrations/001.sql"))
        .unwrap();
    db.batch_execute("INSERT INTO clade.installation VALUES(true,1,false); INSERT INTO clade.workspaces(workspace) VALUES('library')").unwrap();
    for sql in [
        include_str!("../../../crates/store/migrations/002.sql"),
        include_str!("../../../crates/store/migrations/003.sql"),
        include_str!("../../../crates/store/migrations/004.sql"),
        include_str!("../../../crates/store/migrations/005.sql"),
        include_str!("../../../crates/store/migrations/006.sql"),
        include_str!("../../../crates/store/migrations/007.sql"),
        include_str!("../../../crates/store/migrations/008.sql"),
    ] {
        db.batch_execute(sql).unwrap();
    }
    db.batch_execute("ALTER TABLE clade.installation ADD CONSTRAINT test_v8 CHECK(version=8)")
        .unwrap();
    let mut lab = Lab {
        name,
        db,
        registry: Value::Null,
        proposal: Value::Null,
    };
    lab.invoke(
        &["query", "-"],
        Some(json!({"op":"devices"})),
        Some("profile_mismatch"),
    );
    lab.invoke(&["migrate"], None, Some("database_error"));
    assert!(lab.db.query_one("SELECT version=8 AND to_regclass('clade.work_attempts') IS NULL AND to_regclass('clade.context_requests') IS NULL FROM clade.installation",&[]).unwrap().get::<_,bool>(0));
    lab.db
        .batch_execute("ALTER TABLE clade.installation DROP CONSTRAINT test_v8")
        .unwrap();
    for _ in 0..2 {
        assert_eq!(lab.invoke(&["migrate"], None, None)["storage_version"], 13);
    }
}
