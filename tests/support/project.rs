//! M5.5.1 uses the same disposable Compose project and real CLI as M1.
use super::support::{Cli, connect, parse, race};
use serde_json::{Value, json};

const IDEA: &str = include_str!("../../fixtures/m5-5/idea.json");
const DESIGN: &str = include_str!("../../fixtures/m5-5/design.json");
const PLAN: &str = include_str!("../../fixtures/m5-5/plan.json");
const SHOW: &str = include_str!("../../fixtures/m5-5/show.json");
const SCHEMA: &str = "clade.project.v1";

fn call(c: Cli, verb: &str, v: Value) -> Value {
    let request = v["request_id"].clone();
    let (ok, m) = c.invoke(&[verb, "-"], Some(v), &[]);
    assert_eq!(m["schema"], SCHEMA, "{m}");
    assert_eq!(m["request_id"], request);
    if ok {
        assert!(m.get("error").is_none());
        m["result"].clone()
    } else {
        assert!(m.get("result").is_none());
        assert!(m["error"]["retry"].is_boolean());
        assert!(m["error"].get("ref").is_some());
        m["error"].clone()
    }
}
fn write(c: Cli, v: Value) -> Value {
    call(c, "apply", v)
}
fn query(c: Cli, op: &str, payload: Value) -> Value {
    call(
        c,
        "query",
        json!({"schema":SCHEMA,"workspace":c.workspace,"op":op,"payload":payload}),
    )
}
fn doc(id: &str, r: u64) -> Value {
    json!({"document":{"id":id,"revision":r}})
}
fn seed(c: Cli) {
    for data in [IDEA, DESIGN, PLAN] {
        let mut msg = parse(data);
        msg["workspace"] = json!(c.workspace);
        let written = write(c, msg.clone());
        assert_eq!(written["status"], "draft", "{written}");
        assert_eq!(written["document"]["revision"], 1);
        assert_eq!(write(c, msg), written);
    }
}

#[test]
#[ignore = "requires disposable PostgreSQL: check.ps1 -M1"]
fn non_csv_history_and_concurrent_revisions() {
    let c = Cli::new("library");
    seed(c);
    let plan = call(c, "query", parse(SHOW));
    assert_eq!(plan["content"]["body"], parse(PLAN)["payload"]["body"]);
    assert_eq!(plan["content"]["design"], doc("D", 1)["document"]);
    assert_eq!(plan["effective"], Value::Null);
    assert_eq!(
        query(c, "show", doc("I", 1))["content"]["origin"],
        "librarian"
    );
    let before = query(c, "show", doc("D", 1));
    assert_eq!(
        before["content"]["draft"],
        parse(DESIGN)["payload"]["draft"]
    );
    assert!(before["content"]["draft"].get("scope").is_none());
    let mut bad = parse(DESIGN);
    bad["payload"]["draft"]["body"] = json!("conflict");
    assert_eq!(write(c, bad)["code"], "request_id_conflict");
    // Identical caller IDs in distinct protocols cannot replay each other's result.
    let mut old = parse(super::support::IDEA);
    old["request_id"] = json!("idea-1");
    assert_eq!(c.apply(old)["document"]["id"], "IDEA-12");
    assert_eq!(write(c, parse(IDEA))["document"]["id"], "I");
    let change = |id: &str| {
        let mut input = parse(DESIGN);
        input["base_rev"] = json!(1);
        input["request_id"] = json!(id);
        input["payload"]["draft"] =
            json!({"body":format!("# 检索\n{id}"),"paths":["lib/catalog.rs"]});
        write(c, input)
    };
    let pair = race(|| change("a"), || change("b"));
    assert_eq!(
        pair.iter()
            .filter(|x| x["document"]["revision"] == 2)
            .count(),
        1,
        "{pair:?}"
    );
    let conflict = pair
        .iter()
        .find(|x| x["code"] == "revision_conflict")
        .unwrap();
    let diff = query(
        c,
        "compare",
        json!({"base_rev":1,"document":{"id":"D","revision":2}}),
    );
    assert_eq!(
        diff["changed_fields"],
        json!(["/draft/body", "/draft/paths"])
    );
    assert_eq!(conflict["changed_fields"], diff["changed_fields"]);
    assert_eq!(conflict["head"], 2);
    assert_eq!(conflict["ref"], "D");
    assert_eq!(query(c, "show", doc("D", 1))["content"], before["content"]);
    assert_eq!(query(c, "show", doc("D", 1))["status"], "historical");
    let mut next = parse(PLAN);
    next["base_rev"] = json!(1);
    next["request_id"] = json!("stale");
    assert_eq!(write(c, next.clone())["code"], "stale_binding");
    next["request_id"] = json!("p2");
    next["payload"]["design"]["revision"] = json!(2);
    next["payload"]["body"] = json!("new plan");
    assert_eq!(write(c, next)["document"]["revision"], 2);
    let delta = query(
        c,
        "compare",
        json!({"document":{"id":"P","revision":2},"base_rev":1}),
    );
    assert_eq!(delta["changed_fields"], json!(["/body", "/design"]));
    let restore = |id: &str| {
        write(
            c,
            json!({"schema":SCHEMA,"workspace":"library","op":"restore","request_id":format!("restore-{id}"),"base_rev":2,"payload":{"id":id,"revision":1}}),
        )
    };
    assert_eq!(restore("P")["code"], "stale_binding");
    assert_eq!(restore("D")["document"]["revision"], 3);
    assert_eq!(query(c, "lineage", doc("D", 3))["restored_from"], 1);
    assert_eq!(query(c, "show", doc("D", 3))["content"], before["content"]);
    assert_eq!(
        query(c, "export", doc("D", 3))["body"],
        before["content"]["draft"]["body"]
    );
    let outline = query(c, "outline", doc("D", 3));
    let mut section = doc("D", 3);
    section["sid"] = outline["outline"]["sections"][1]["sid"].clone();
    assert_eq!(query(c, "read", section)["body"], "按书名精确匹配。");
    assert_eq!(c.work("empty")["idle"], true);
}

#[test]
#[ignore = "requires disposable PostgreSQL: check.ps1 -M1"]
fn project_isolation_and_legacy_gates() {
    connect("postgres")
        .batch_execute("CREATE DATABASE project_scope")
        .unwrap();
    let c = Cli {
        workspace: "library",
        profile: "production",
        db: "project_scope",
    };
    assert_eq!(c.call(&["migrate"], None)["storage_version"], 12);
    seed(c);
    let mut spoof = parse(SHOW);
    spoof["workspace"] = json!("elsewhere");
    assert_eq!(call(c, "query", spoof)["code"], "unauthorized");
    let mut bad = parse(DESIGN);
    bad["base_rev"] = json!(1);
    bad["request_id"] = json!("path");
    bad["payload"]["draft"]["paths"] = json!(["../other"]);
    assert_eq!(write(c, bad.clone())["code"], "invalid_path");
    bad["payload"]["repository"] = json!("other");
    bad["request_id"] = json!("repo");
    assert_eq!(write(c, bad)["code"], "stale_binding");
    let mut old = parse(super::support::DESIGN);
    old["command"]["draft"]
        .as_object_mut()
        .unwrap()
        .remove("scope");
    assert_eq!(c.apply(old)["error"], "invalid_input");
    let workflow = include_str!("../../fixtures/m3/review.yaml");
    assert_eq!(
        c.apply(
            json!({"request_id":"flow","command":{"op":"workflow","base_rev":0,"yaml":workflow}})
        )["flow"],
        1
    );
    let mut proposal = parse(include_str!("../../fixtures/m3/propose.json"));
    proposal["command"]["plan"] = doc("P", 1)["document"].clone();
    assert_eq!(c.apply(proposal)["error"], "wrong_document_kind");
    let mut old_plan = parse(super::support::PLAN);
    old_plan["command"]["design"] = doc("D", 1)["document"].clone();
    assert_eq!(c.apply(old_plan)["error"], "wrong_document_kind");
    let mut db = connect(c.db);
    for table in [
        "outbox",
        "approvals",
        "cards",
        "runs",
        "jobs",
        "delivery_intents",
    ] {
        assert_eq!(
            db.query_one(&format!("SELECT count(*) FROM clade.{table}"), &[])
                .unwrap()
                .get::<_, i64>(0),
            0
        );
    }
    let context = json!({"op":"context","repository":"catalog","path":"src/catalog/search.rs"});
    assert_eq!(c.query(context.clone())["rules"], json!([]));
    // Fixture only: simulate an effective head; no project activation API exists.
    db.batch_execute("UPDATE clade.documents SET effective=1 WHERE doc='D'")
        .unwrap();
    assert_eq!(c.query(context.clone())["rules"][0]["suspended"], true);
    let mut amend = parse(DESIGN);
    amend["base_rev"] = json!(1);
    amend["request_id"] = json!("frozen");
    assert_eq!(write(c, amend.clone())["code"], "frozen");
    amend["op"] = json!("amend");
    amend["request_id"] = json!("amending");
    assert_eq!(write(c, amend)["document"]["revision"], 2);
    assert_eq!(query(c, "show", doc("D", 2))["generation"], 2);
    let search = json!({"op":"search","term":"目录","mode":"text"});
    assert!(
        !c.query(search.clone())["hits"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    db.batch_execute("INSERT INTO clade.repository_holds VALUES ('library','catalog')")
        .unwrap();
    for id in ["I", "D", "P"] {
        assert_eq!(query(c, "show", doc(id, 1))["code"], "not_found");
        assert_eq!(
            c.query(json!({"op":"export","document":doc(id,1)["document"]}))["error"],
            "not_found"
        );
    }
    assert_eq!(write(c, parse(IDEA))["code"], "unauthorized");
    assert_eq!(c.query(context)["error"], "unauthorized");
    assert_eq!(c.query(search)["hits"], json!([]));
    assert_eq!(
        c.query(json!({"op":"audit","after":0}))["error"],
        "unauthorized"
    );
}

#[test]
#[ignore = "requires disposable PostgreSQL: check.ps1 -M1"]
fn v5_migration_failure_is_atomic_and_does_not_dispatch_old_jobs() {
    connect("postgres")
        .batch_execute("CREATE DATABASE project_v5")
        .unwrap();
    let c = Cli {
        workspace: "library",
        db: "project_v5",
        profile: "simulation",
    };
    let mut db = connect(c.db);
    let mut tx = db.transaction().unwrap();
    tx.batch_execute(include_str!("../../crates/store/migrations/001.sql"))
        .unwrap();
    tx.batch_execute("INSERT INTO clade.installation VALUES(true,1,true); INSERT INTO clade.workspaces(workspace) VALUES('library')").unwrap();
    tx.batch_execute(include_str!("../../crates/store/migrations/simulation.sql"))
        .unwrap();
    tx.batch_execute(include_str!("../../crates/store/migrations/002.sql"))
        .unwrap();
    tx.batch_execute("ALTER TABLE clade.revisions ADD CONSTRAINT needs_outline FOREIGN KEY(workspace,doc,rev) REFERENCES clade.outlines DEFERRABLE INITIALLY DEFERRED").unwrap();
    tx.batch_execute(include_str!("../../crates/store/migrations/003.sql"))
        .unwrap();
    tx.batch_execute(include_str!("../../crates/store/migrations/004.sql"))
        .unwrap();
    tx.batch_execute(include_str!("../../crates/store/migrations/005.sql"))
        .unwrap();
    tx.batch_execute("INSERT INTO clade.catalog(workspace,generation) VALUES('library',9);
        INSERT INTO clade.inbox(workspace,request_id,payload,result) VALUES ('library','old','null','{}');
        ALTER TABLE clade.installation ADD CONSTRAINT inject_last_step CHECK(version=5)").unwrap();
    let pending = json!({"kind":"verify","run":"csv-all","head":"h2","csv":"title,status\nalpha,open\nbeta,open\n"});
    tx.execute(
        "INSERT INTO clade.outbox(workspace,cause,task) VALUES ('library','old',$1)",
        &[&pending],
    )
    .unwrap();
    tx.commit().unwrap();
    let snapshot = |db: &mut postgres::Client| {
        db.query_one("SELECT jsonb_build_array(version,generation,pg_get_viewdef('clade.visible_documents'::regclass)) FROM clade.installation,clade.catalog",&[]).unwrap().get::<_,Value>(0)
    };
    let before = snapshot(&mut db);
    assert_eq!(before[0], 5);
    assert_eq!(write(c, parse(IDEA))["code"], "profile_mismatch");
    assert_eq!(c.call(&["migrate"], None)["error"], "database_error");
    assert_eq!(snapshot(&mut db), before);
    db.batch_execute("ALTER TABLE clade.installation DROP CONSTRAINT inject_last_step")
        .unwrap();
    for _ in 0..2 {
        assert_eq!(c.call(&["migrate"], None)["storage_version"], 12);
        assert_eq!(snapshot(&mut db)[1], 10);
    }
    assert_eq!(
        db.query_one(
            "SELECT task FROM clade.outbox WHERE result IS NULL AND completed_by IS NULL",
            &[]
        )
        .unwrap()
        .get::<_, Value>(0),
        pending
    );
    assert!(
        db.query("SELECT 1 FROM clade.actions", &[])
            .unwrap()
            .is_empty()
    );
    assert!(
        db.execute("UPDATE clade.installation SET version=5", &[])
            .is_err()
    );
    seed(c);
}

#[path = "project/contracts.rs"]
mod contracts;
