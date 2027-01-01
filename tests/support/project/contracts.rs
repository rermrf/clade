//! Contract tests use dedicated databases, not the registry of a real workspace.
use super::*;
use clade_engine::project::{Record, Registry};
use postgres::Client;

fn setup(db: &'static str) -> (Cli, Client, Value) {
    assert!(matches!(
        db,
        "contract_go"
            | "contract_ts"
            | "contract_history"
            | "contract_revoke"
            | "contract_broken"
            | "contract_impact"
    ));
    connect("postgres")
        .batch_execute(&format!("CREATE DATABASE {db}"))
        .unwrap();
    let cli = Cli {
        workspace: "library",
        profile: "simulation",
        db,
    };
    assert_eq!(cli.call(&["migrate"], None)["storage_version"], 13);
    seed(cli);
    let samples = parse(include_str!(
        "../../../fixtures/m5-5/contracts/vectors.json"
    ));
    let index = if db == "contract_ts" { 3 } else { 2 };
    (cli, connect(db), samples["vectors"][index].clone())
}
fn register(db: &mut Client, v: &Value) {
    let rev = v["rev"].as_i64().unwrap();
    db.execute("INSERT INTO clade.project_registry(workspace,repo_id,rev,repository,record) VALUES ('library','local-books',$1,'catalog',$2)",&[&rev,&v.to_string()]).unwrap();
}
fn put(record: &Value, request: &str) -> Value {
    json!({"schema":SCHEMA,"workspace":"library","request_id":request,"base_rev":record["rev"].as_u64().unwrap()-1,
        "op":format!("{}.put",record["kind"].as_str().unwrap()),"payload":{"repo_id":record["repo_id"],"id":record["id"],"body":record["body"]}})
}
fn bound(reference: &Value, req: &str, base: u64) -> Value {
    let mut v = parse(PLAN);
    v["base_rev"] = json!(base);
    v["request_id"] = json!(req);
    v["payload"]["acceptance"] = json!({"spec":reference,"tasks":["search"]});
    v
}
fn freeze(cli: Cli, db: &mut Client, v: &Value) {
    register(db, &v["registry"]);
    let reg = query(cli, "registry.current", json!({"repo_id":"local-books"}));
    assert_eq!(
        reg["reference"], v["profile"]["body"]["policy_ref"],
        "{reg}"
    );
    let profile = write(cli, put(&v["profile"], "profile"));
    assert_eq!(
        profile["reference"], v["acceptance"]["body"]["profile"],
        "{profile}"
    );
    let fetched = query(cli, "profile.get", profile.clone());
    assert_eq!(fetched["record"], v["profile"]);
    assert_eq!(fetched["status"], "frozen");
    let source = query(cli, "show", doc("D", 1));
    assert_eq!(source["revision_ref"], v["acceptance"]["body"]["design"]);
    let spec = write(cli, put(&v["acceptance"], "acceptance"));
    assert_eq!(spec["reference"], v["ref"], "{spec}");
    let lookup = query(cli, "acceptance.get", spec);
    assert_eq!(lookup["record"], v["acceptance"]);
    assert_eq!(lookup["status"], "frozen");
    let result = write(cli, bound(&v["ref"], "bind", 1));
    assert_eq!(result["document"]["revision"], 2, "{result}");
    let shown = query(cli, "show", doc("P", 2));
    assert_eq!(shown["binding_status"], "frozen");
    assert_eq!(shown["status"], "draft");
    assert_eq!(shown["content"]["acceptance"]["spec"], v["ref"]);
    assert_eq!(
        query(cli, "lineage", doc("P", 2))["source"]["acceptance"],
        shown["content"]["acceptance"]
    );
    assert_eq!(
        query(
            cli,
            "compare",
            json!({"document":doc("P",2)["document"],"base_rev":1})
        )["changed_fields"],
        json!(["/acceptance"])
    );
    assert_eq!(cli.work("no-dispatch")["idle"], true);
}

#[test]
#[ignore = "isolated PostgreSQL: check.ps1 -M1"]
fn only_registered_subsets_can_freeze_and_bind() {
    let (cli, mut db, v) = setup("contract_go");
    assert_eq!(
        write(cli, put(&v["profile"], "unregistered"))["code"],
        "registry_unavailable"
    );
    freeze(cli, &mut db, &v);
    let mut proposal = put(&v["profile"], "malformed");
    proposal["base_rev"] = json!(1);
    for (i, (pointer, value, reason)) in [
        ("/handlers/0/params", json!(["shell"]), "capability_denied"),
        (
            "/toolchain/tools/0/id",
            json!("another"),
            "capability_denied",
        ),
        ("/budgets/seconds", json!(121), "budget_exceeded"),
        ("/read_rules", json!(["src/**"]), "path_denied"),
        (
            "/write_rules/0/path",
            json!("src/catalog/other.go"),
            "path_denied",
        ),
        (
            "/toolchain/lock_inputs/0/sha256",
            json!("b".repeat(64)),
            "capability_denied",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut invalid = proposal.clone();
        invalid["request_id"] = json!(format!("deny-{i}"));
        *invalid["payload"]["body"].pointer_mut(pointer).unwrap() = value;
        let out = write(cli, invalid);
        assert_eq!(out["code"], reason, "{pointer} {out}");
    }
    for key in ["issuer", "command", "credential", "origin"] {
        let mut invalid = proposal.clone();
        invalid["payload"]["body"][key] = json!("unregistered");
        assert_eq!(write(cli, invalid)["code"], "invalid_input");
    }
    let mut broken = bound(&v["ref"], "bad-bind", 2);
    broken["payload"]["acceptance"]["tasks"] = json!(["other"]);
    assert_eq!(write(cli, broken)["code"], "task_binding_mismatch");
    assert_eq!(query(cli, "show", doc("P", 2))["head"], 2);
    let mut other = v["ref"].clone();
    other["workspace"] = json!("elsewhere");
    assert_eq!(
        query(cli, "acceptance.get", json!({"reference":other}))["code"],
        "invalid_reference"
    );
    db.batch_execute("INSERT INTO clade.repository_holds VALUES('library','catalog')")
        .unwrap();
    assert_eq!(
        query(cli, "contract.impact", json!({"reference":v["ref"]}))["code"],
        "registry_unavailable"
    );
    assert_eq!(
        write(cli, put(&v["profile"], "profile"))["code"],
        "unauthorized"
    );
    db.batch_execute("DELETE FROM clade.repository_holds WHERE workspace='library'")
        .unwrap();
    assert_eq!(
        query(cli, "show", doc("P", 2))["binding_status"],
        "withdrawn"
    );
}

#[test]
#[ignore = "isolated PostgreSQL: check.ps1 -M1"]
fn exact_profile_revision_fences_same_text_and_rebinding() {
    let (cli, mut db, v) = setup("contract_ts");
    freeze(cli, &mut db, &v);
    let original = v["acceptance"]["body"]["profile"].clone();
    let mut next = put(&v["profile"], "next");
    next["base_rev"] = json!(1);
    next["payload"]["body"]["budgets"]["seconds"] = json!(50);
    let mut race_next = next.clone();
    race_next["request_id"] = json!("other");
    let pair = race(|| write(cli, next.clone()), || write(cli, race_next));
    assert_eq!(
        pair.iter()
            .filter(|v| v["code"] == "revision_conflict")
            .count(),
        1,
        "{pair:?}"
    );
    let new_ref = &pair.iter().find(|v| v["reference"].is_object()).unwrap()["reference"];
    assert_ne!(*new_ref, original);
    assert_eq!(
        write(cli, put(&v["profile"], "profile"))["reference"],
        original
    );
    let impact = query(cli, "contract.impact", json!({"reference":original}));
    assert_eq!(impact["status"], "superseded", "{impact}");
    assert_eq!(impact["items"][0]["document"], doc("P", 2)["document"]);
    assert_eq!(impact["items"][0]["binding_status"], "stale");
    assert_eq!(
        write(cli, bound(&v["ref"], "old", 2))["code"],
        "stale_acceptance"
    );
    let mut fresh = put(&v["acceptance"], "new-spec");
    fresh["base_rev"] = json!(1);
    fresh["payload"]["body"]["profile"] = new_ref.clone();
    let sr = write(cli, fresh);
    assert_eq!(sr["reference"]["rev"], 2, "{sr}");
    let updated = write(cli, bound(&sr["reference"], "p3", 2));
    assert_eq!(updated["document"]["revision"], 3);
    let historical = query(cli, "acceptance.get", json!({"reference":v["ref"]}));
    assert_eq!(historical["status"], "superseded");
    assert_eq!(historical["record"], v["acceptance"]);
    let mut edit = parse(DESIGN);
    edit["base_rev"] = json!(1);
    edit["request_id"] = json!("d2");
    write(cli, edit);
    assert_eq!(query(cli, "show", doc("P", 3))["binding_status"], "stale");
    let mut bad = put(&v["acceptance"], "old-design");
    bad["base_rev"] = json!(2);
    bad["payload"]["body"]["profile"] = new_ref.clone();
    assert_eq!(write(cli, bad)["code"], "stale_binding");
    assert!(
        db.execute("UPDATE clade.project_contracts SET record='{}'", &[])
            .is_err()
    );
}

#[test]
#[ignore = "isolated PostgreSQL: check.ps1 -M1"]
fn registry_lock_and_revocation_never_restore_history() {
    let (cli, mut db, v) = setup("contract_history");
    freeze(cli, &mut db, &v);
    let mut policy = v["registry"].clone();
    policy["rev"] = json!(2);
    policy["body"]["allowed"]["toolchain"]["lock_inputs"][0]["sha256"] = json!("d".repeat(64));
    register(&mut db, &policy);
    let stale = query(
        cli,
        "profile.get",
        json!({"reference":v["acceptance"]["body"]["profile"]}),
    );
    assert_eq!(stale["status"], "withdrawn");
    assert_eq!(stale["record"], v["profile"]);
    let mut new = put(&v["profile"], "new-lock");
    new["base_rev"] = json!(1);
    let r: Record<Registry> = serde_json::from_value(policy.clone()).unwrap();
    new["payload"]["body"]["policy_ref"] = json!(r.reference().unwrap());
    assert_eq!(write(cli, new)["code"], "capability_denied");
    policy["rev"] = json!(3);
    policy["body"]["enabled"] = json!(false);
    register(&mut db, &policy);
    assert_eq!(
        query(cli, "contract.impact", json!({"reference":v["ref"]}))["items"][0]["binding_status"],
        "withdrawn"
    );
    assert_eq!(
        write(cli, put(&v["profile"], "disabled"))["code"],
        "policy_withdrawn"
    );
    assert!(
        db.execute("DELETE FROM clade.project_registry", &[])
            .is_err()
    );
    assert_eq!(
        db.query_one("SELECT count(*) FROM clade.project_contracts", &[])
            .unwrap()
            .get::<_, i64>(0),
        2
    );
}

#[test]
#[ignore = "isolated PostgreSQL: check.ps1 -M1"]
fn removing_a_handler_or_changing_a_rule_requires_new_evidence() {
    let (cli, mut db, v) = setup("contract_revoke");
    freeze(cli, &mut db, &v);
    let mut bad = put(&v["acceptance"], "bad");
    bad["base_rev"] = json!(1);
    for (n, (pointer, value)) in [
        ("/criteria/0/verifier_policy_ref", json!("device")),
        ("/criteria/0/expected/value", json!(["title"])),
        ("/criteria/0/required", json!(false)),
        ("/criteria/0/id", json!("status")),
        ("/tasks/0/depends_on", json!(["search"])),
        ("/design/content_digest", json!("0".repeat(64))),
        ("/target_id", json!("unknown")),
        ("/profile/digest", json!("0".repeat(64))),
    ]
    .into_iter()
    .enumerate()
    {
        let mut input = bad.clone();
        input["request_id"] = json!(format!("reject-{n}"));
        *input["payload"]["body"].pointer_mut(pointer).unwrap() = value;
        assert!(write(cli, input)["code"].is_string(), "{pointer}");
    }
    let mut detached = parse(PLAN);
    detached["request_id"] = json!("missing");
    detached["base_rev"] = json!(2);
    assert_eq!(write(cli, detached)["code"], "binding_required");
    let mut changed = v["registry"].clone();
    changed["rev"] = json!(2);
    // A new tool version with the same display name is not the same capability.
    for pointer in [
        "/body/allowed/handlers/0/version",
        "/body/allowed/environments/0/handler_ref/version",
    ] {
        *changed.pointer_mut(pointer).unwrap() = json!(2);
    }
    register(&mut db, &changed);
    let mut proposal = put(&v["profile"], "stale-handler");
    proposal["base_rev"] = json!(1);
    let policy = query(cli, "registry.current", json!({"repo_id":"local-books"}));
    proposal["payload"]["body"]["policy_ref"] = policy["reference"].clone();
    assert_eq!(write(cli, proposal)["code"], "capability_denied");
    assert_eq!(query(cli, "show", doc("P", 2))["binding_status"], "stale");
    assert_eq!(query(cli, "show", doc("P", 2))["head"], 2);
    assert_eq!(
        db.query_one("SELECT count(*) FROM clade.project_contracts", &[])
            .unwrap()
            .get::<_, i64>(0),
        2
    );
}

#[test]
#[ignore = "isolated PostgreSQL: check.ps1 -M1"]
fn v6_upgrade_preserves_unbound_plan_and_pending_task() {
    connect("postgres")
        .batch_execute("CREATE DATABASE contract_v6")
        .unwrap();
    let mut db = connect("contract_v6");
    let mut tx = db.transaction().unwrap();
    tx.batch_execute(include_str!("../../../crates/store/migrations/001.sql"))
        .unwrap();
    tx.batch_execute("INSERT INTO clade.installation VALUES(true,1,false); INSERT INTO clade.workspaces(workspace) VALUES ('library')").unwrap();
    for ddl in [
        include_str!("../../../crates/store/migrations/002.sql"),
        "ALTER TABLE clade.revisions ADD CONSTRAINT needs_outline FOREIGN KEY(workspace,doc,rev) REFERENCES clade.outlines DEFERRABLE INITIALLY DEFERRED",
        include_str!("../../../crates/store/migrations/003.sql"),
        include_str!("../../../crates/store/migrations/004.sql"),
        include_str!("../../../crates/store/migrations/005.sql"),
        include_str!("../../../crates/store/migrations/006.sql"),
    ] {
        tx.batch_execute(ddl).unwrap();
    }
    tx.batch_execute("INSERT INTO clade.documents(workspace,doc,head,generation) VALUES('library','I',1,1);
      INSERT INTO clade.inbox(workspace,request_id,payload,result) VALUES ('library','legacy','null','{}');
      INSERT INTO clade.outbox(workspace,cause,task) VALUES ('library','legacy','{\"kind\":\"check\",\"run\":\"pending\"}');
      ALTER TABLE clade.installation ADD CONSTRAINT block_v7 CHECK(version=6)").unwrap();
    let mut old = parse(IDEA)["payload"].clone();
    old.as_object_mut().unwrap().remove("id");
    old["kind"] = json!("project_idea_v1");
    tx.execute(
        "INSERT INTO clade.revisions(workspace,doc,rev,snapshot) VALUES ('library','I',1,$1)",
        &[&old],
    )
    .unwrap();
    tx.batch_execute("INSERT INTO clade.outlines(workspace,doc,rev,outline,digest) VALUES ('library','I',1,'{}','fixture')").unwrap();
    let mut design = parse(DESIGN)["payload"].clone();
    design.as_object_mut().unwrap().remove("id");
    design["kind"] = json!("project_design_v1");
    let mut old_plan = parse(PLAN)["payload"].clone();
    old_plan.as_object_mut().unwrap().remove("id");
    old_plan["kind"] = json!("project_plan_v1");
    old_plan["generation"] = json!(1);
    for (id, data) in [("D", &design), ("P", &old_plan)] {
        tx.execute(
            "INSERT INTO clade.documents(workspace,doc,head,generation) VALUES('library',$1,1,1)",
            &[&id],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO clade.revisions(workspace,doc,rev,snapshot) VALUES('library',$1,1,$2)",
            &[&id, data],
        )
        .unwrap();
        tx.execute("INSERT INTO clade.outlines(workspace,doc,rev,outline,digest) VALUES ('library',$1,1,'{}','fixture')",&[&id]).unwrap();
    }
    tx.commit().unwrap();
    let c = Cli {
        workspace: "library",
        db: "contract_v6",
        profile: "production",
    };
    assert_eq!(query(c, "show", doc("P", 1))["code"], "profile_mismatch");
    assert_eq!(c.call(&["migrate"], None)["error"], "database_error");
    assert!(db.query_one("SELECT version=6 AND to_regclass('clade.project_registry') IS NULL AND to_regclass('clade.project_contracts') IS NULL FROM clade.installation",&[]).unwrap().get::<_,bool>(0));
    db.batch_execute("ALTER TABLE clade.installation DROP CONSTRAINT block_v7")
        .unwrap();
    for _ in 0..2 {
        assert_eq!(c.call(&["migrate"], None)["storage_version"], 13);
    }
    assert_eq!(query(c, "show", doc("I", 1))["content"], old);
    assert_eq!(query(c, "show", doc("P", 1))["content"], old_plan);
    assert_eq!(
        db.query_one(
            "SELECT task FROM clade.outbox WHERE completed_by IS NULL AND result IS NULL",
            &[]
        )
        .unwrap()
        .get::<_, Value>(0),
        json!({"kind":"check","run":"pending"})
    );
}

#[test]
#[ignore = "isolated PostgreSQL: check.ps1 -M1"]
fn bad_policy_blocks_new_work_but_not_history_or_visibility_checks() {
    let (c, mut db, v) = setup("contract_broken");
    freeze(c, &mut db, &v);
    db.batch_execute(
        "INSERT INTO clade.project_registry VALUES ('library','local-books',2,'catalog','{}')",
    )
    .unwrap();
    assert_eq!(
        query(c, "registry.current", json!({"repo_id":"local-books"}))["code"],
        "invalid_registry"
    );
    assert_eq!(
        write(c, put(&v["profile"], "blocked"))["code"],
        "invalid_registry"
    );
    assert_eq!(
        write(c, bound(&v["ref"], "bind-denied", 2))["code"],
        "stale_acceptance"
    );
    let profile = query(
        c,
        "profile.get",
        json!({"reference":v["acceptance"]["body"]["profile"]}),
    );
    assert_eq!(profile["status"], "policy_unavailable");
    assert_eq!(profile["record"], v["profile"]);
    let spec = query(c, "acceptance.get", json!({"reference":v["ref"]}));
    assert_eq!(spec["record"], v["acceptance"]);
    assert_eq!(
        query(c, "show", doc("P", 2))["binding_status"],
        "policy_unavailable"
    );
    let impact = json!({"reference":v["profile"]["body"]["policy_ref"]});
    assert_eq!(
        query(c, "contract.impact", impact.clone())["items"][0]["binding_status"],
        "policy_unavailable"
    );
    db.batch_execute("INSERT INTO clade.repository_holds VALUES('library','catalog')")
        .unwrap();
    assert_eq!(
        query(c, "contract.impact", impact)["code"],
        "registry_unavailable"
    );
    assert_eq!(query(c, "show", doc("P", 2))["code"], "not_found");
}

#[test]
#[ignore = "isolated PostgreSQL: check.ps1 -M1"]
fn impact_includes_unbound_contracts_and_uses_exact_policy_refs() {
    let (c, mut db, v) = setup("contract_impact");
    freeze(c, &mut db, &v);
    let mut unbound = put(&v["acceptance"], "standalone");
    unbound["payload"]["id"] = json!("standalone");
    let extra = write(c, unbound);
    let mut policy = v["registry"].clone();
    policy["rev"] = json!(2);
    policy["body"]["enabled"] = json!(false);
    register(&mut db, &policy);
    let mut q = json!({"reference":v["profile"]["body"]["policy_ref"]});
    let impact = query(c, "contract.impact", q.clone());
    assert_eq!(impact["status"], "superseded", "{impact}");
    let contracts = impact["contracts"].as_array().unwrap();
    assert_eq!(contracts.len(), 3);
    assert!(
        contracts
            .iter()
            .any(|x| x["reference"] == extra["reference"])
    );
    assert!(contracts.iter().all(|x| x["status"] == "withdrawn"));
    assert_eq!(impact["items"][0]["document"], doc("P", 2)["document"]);
    q["after_contract"] = contracts[1]["reference"].clone();
    q["after"] = doc("P", 2)["document"].clone();
    let page = query(c, "contract.impact", q.clone());
    assert_eq!(page["contracts"], json!([contracts[2]]));
    assert_eq!(page["items"], json!([]));
    q["reference"]["digest"] = json!("0".repeat(64));
    assert_eq!(query(c, "contract.impact", q)["code"], "invalid_reference");
}
