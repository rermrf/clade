//! Run with tests/postgres/check.ps1 -M1. Each call starts a new CLI process.
#![cfg(feature = "simulation")]
use postgres::{Client, NoTls};
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Barrier;

const IDEA: &str = include_str!("../fixtures/m1/idea.json");
const DESIGN: &str = include_str!("../fixtures/m1/design.json");
const PLAN: &str = include_str!("../fixtures/m1/plan.json");
const START: &str = include_str!("../fixtures/m1/start.json");
const AMEND: &str = include_str!("../fixtures/m1/amend.json");
const INSPECT: &str = include_str!("../fixtures/m1/inspect.json");

fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn env(key: &str) -> String {
    std::env::var(format!("CLADE_M1_TEST_{key}")).expect("use tests/postgres/check.ps1 -M1")
}

fn connect(db: &str) -> Client {
    let mut client = Client::configure()
        .host("127.0.0.1")
        .port(env("PORT").parse().unwrap())
        .user("clade_m0")
        .password(env("PASSWORD"))
        .dbname(db)
        .connect(NoTls)
        .unwrap();
    let data: String = client.query_one("SHOW data_directory", &[]).unwrap().get(0);
    assert_eq!(data.replace('\\', "/"), env("DATA").replace('\\', "/"));
    assert!(data.replace('\\', "/").contains("/clade-pg-"));
    client
}

#[derive(Clone, Copy)]
struct Cli {
    workspace: &'static str,
    db: &'static str,
    profile: &'static str,
}

impl Cli {
    fn new(workspace: &'static str) -> Self {
        let cli = Self {
            workspace,
            db: "postgres",
            profile: "simulation",
        };
        connect("postgres");
        let installation = cli.call(&["migrate"], None);
        assert_eq!(installation["simulation"], true, "{installation}");
        cli
    }

    fn call(&self, args: &[&str], input: Option<Value>) -> Value {
        let mut child = Command::new(env!("CARGO_BIN_EXE_clade"))
            .env("CLADE_PROFILE", self.profile)
            .env("CLADE_WORKSPACE", self.workspace)
            .env("CLADE_PG_PORT", env("PORT"))
            .env("CLADE_PG_PASSWORD", env("PASSWORD"))
            .env("CLADE_PG_USER", "clade_m0")
            .env("CLADE_PG_DATABASE", self.db)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if let Some(value) = input {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(value.to_string().as_bytes())
                .unwrap();
        }
        let output = child.wait_with_output().unwrap();
        let success = output.status.success();
        let bytes = if success {
            &output.stdout
        } else {
            &output.stderr
        };
        let message: Value = serde_json::from_slice(bytes).unwrap_or_else(|_| panic!("{output:?}"));
        assert_eq!(message["schema"], "clade.m1.v1");
        if success {
            assert!(output.stderr.is_empty());
            message["result"].clone()
        } else {
            assert_eq!(output.status.code(), Some(2));
            assert!(output.stdout.is_empty());
            message
        }
    }

    fn apply(&self, v: Value) -> Value {
        self.call(&["apply", "-"], Some(v))
    }
    fn query(&self, v: Value) -> Value {
        self.call(&["query", "-"], Some(v))
    }
    fn work(&self, id: &str) -> Value {
        self.call(&["work", id], None)
    }
    fn ok(&self, id: &str) -> Value {
        let v = self.work(id);
        assert!(
            v.get("error").is_none() && v.get("idle").is_none(),
            "{id}: {v}"
        );
        v
    }
    fn setup(&self) {
        for text in [IDEA, DESIGN, PLAN] {
            let result = self.apply(parse(text));
            assert_eq!(result["document"]["revision"], 1, "{result}");
        }
        assert_eq!(self.ok("review")["simulated_approval"]["generation"], 1);
        let result = self.apply(parse(START));
        assert_eq!(result["status"], "ready", "{result}");
    }
}

fn patch(base: u64, id: &str) -> Value {
    let mut input = parse(AMEND);
    input["request_id"] = json!(id);
    input["command"]["op"] = json!("patch");
    input["command"]["base_rev"] = json!(base);
    input["command"]["draft"] = parse(DESIGN)["command"]["draft"].clone();
    input["command"]["draft"]["body"] = json!(format!("current page draft {id}"));
    input
}

#[test]
#[ignore = "requires isolated PostgreSQL; run check.ps1 -M1"]
fn csv_revision_replay_and_lost_success() {
    let cli = Cli::new("csv");
    let original = cli.apply(parse(IDEA));
    assert_eq!(original["document"]["id"], "IDEA-12", "{original}");
    assert_eq!(cli.apply(parse(IDEA)), original);
    let mut conflict = parse(IDEA);
    conflict["command"]["body"] = json!("different");
    assert_eq!(cli.apply(conflict)["error"], "request_id_conflict");
    assert_eq!(
        cli.query(json!({"op":"ideas","term":"CSV"}))["candidates"][0]["id"],
        "IDEA-12"
    );
    assert_eq!(cli.apply(parse(DESIGN))["document"]["revision"], 1);
    for rev in 1..7 {
        assert_eq!(
            cli.apply(patch(rev, &format!("edit-{rev}")))["document"]["revision"],
            rev + 1
        );
    }
    let mut plan = parse(PLAN);
    plan["command"]["design"]["revision"] = json!(7);
    assert_eq!(cli.apply(plan.clone())["document"]["revision"], 1);
    let mut early = parse(START);
    early["request_id"] = json!("early");
    assert_eq!(cli.apply(early.clone())["error"], "not_approved");
    assert_eq!(
        cli.ok("r7-review")["simulated_approval"]["design"]["revision"],
        7
    );
    assert_eq!(cli.apply(early)["error"], "not_approved");
    assert_eq!(cli.apply(patch(7, "frozen"))["error"], "frozen");
    assert_eq!(cli.apply(parse(START))["status"], "ready");
    assert_eq!(cli.ok("claim-a")["lease"]["owner"], "A");
    let context = json!({"op":"context","repository":"tasks","path":"src/tasks/export.rs"});
    assert_eq!(
        cli.query(context.clone())["rules"][0]["document"]["revision"],
        7
    );
    let mut amend = parse(AMEND);
    amend["command"]["base_rev"] = json!(7);
    assert_eq!(cli.apply(amend)["document"]["revision"], 8);
    assert_eq!(cli.query(context.clone())["rules"][0]["suspended"], true);
    let old = cli.query(json!({"op":"show","document":{"id":"DES-35","revision":7}}));
    assert_eq!(old["content"]["draft"]["body"], "current page draft edit-6");
    assert_eq!(old["effective"], 7);
    assert_eq!(old["generation"], 2);
    assert_eq!(cli.work("late-a")["error"], "stale_binding");
    let blocked = cli.query(parse(INSPECT));
    assert_eq!(blocked["report"]["state"]["status"], "stopped");
    assert_eq!(blocked["report"]["intents"], json!([]));
    assert_eq!(blocked["can_dispatch"], false);

    plan["request_id"] = json!("plan-r8");
    plan["command"]["base_rev"] = json!(1);
    plan["command"]["design"]["revision"] = json!(8);
    plan["command"]["body"] = json!("检查 A1 全部分页、A2 排除私人字段");
    assert_eq!(cli.apply(plan)["document"]["revision"], 2);
    cli.ok("r8-review");
    assert_eq!(cli.query(context)["rules"][0]["document"]["revision"], 8);
    let mut start = parse(START);
    start["request_id"] = json!("run-all");
    start["command"]["run"] = json!("csv-all");
    start["command"]["executor"] = json!("B");
    start["command"]["base"] = json!("b2");
    start["command"]["plan"]["revision"] = json!(2);
    assert_eq!(cli.apply(start)["manifest"]["generation"], 2);
    let inspect = json!({"op":"inspect","run":"csv-all"});
    assert_eq!(cli.ok("claim-b")["lease"]["owner"], "B");
    let head = cli.ok("submit-b")["submission"]["head"].clone();
    assert_eq!(cli.query(inspect.clone())["can_dispatch"], false);
    let evidence = cli.ok("verify-b");
    assert_eq!(evidence["simulated_evidence"]["head"], head);
    assert_eq!(evidence["simulated_evidence"]["base"], "b2");
    assert_eq!(cli.query(inspect.clone())["can_dispatch"], true);
    let mut db = connect("postgres");
    // Count actual invocations before ON CONFLICT can swallow a duplicate.
    db.batch_execute(
        "CREATE TABLE clade.calls (workspace text NOT NULL);
        CREATE FUNCTION clade.count_attempt() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN INSERT INTO clade.calls VALUES (NEW.workspace); RETURN NEW; END $$;
        CREATE TRIGGER count_attempt BEFORE INSERT ON clade.simulated_remote
        FOR EACH ROW EXECUTE FUNCTION clade.count_attempt()",
    )
    .unwrap();
    let sent = cli.ok("send-b");
    assert_eq!(sent["possibly_sent"]["head"], head);
    assert_eq!(cli.work("send-b"), sent);
    cli.ok("lost-b");
    assert_eq!(
        cli.query(inspect.clone())["report"]["pending"],
        sent["possibly_sent"]
    );
    assert_eq!(cli.ok("check-b")["receipt"]["status"], "succeeded");
    let final_run = cli.query(inspect);
    assert_eq!(final_run["report"]["seq"], 5);
    assert_eq!(final_run["report"]["intents"].as_array().unwrap().len(), 2);
    assert_eq!(final_run["report"]["pending"], Value::Null);
    assert_eq!(cli.work("done")["idle"], true);
    let audit = cli.query(json!({"op":"audit","after":0}));
    let events = audit["events"].as_array().unwrap();
    assert!(
        events
            .iter()
            .any(|e| e["request_id"] == "late-a" && e["result"]["error"] == "stale_binding")
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| e["request_id"] == "send-b")
            .count(),
        1
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM clade.calls WHERE workspace='csv'",
            &[]
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| e["event"]["task"]["kind"] == "check")
            .count(),
        1
    );
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM clade.simulated_remote WHERE workspace='csv'",
            &[]
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );
}

#[test]
#[ignore = "requires isolated PostgreSQL; run check.ps1 -M1"]
fn formal_profile_cannot_run_an_approver_or_relabel_the_database() {
    let mut db = connect("postgres");
    db.batch_execute("CREATE DATABASE clade_m1_formal").unwrap();
    let prod = Cli {
        workspace: "formal",
        db: "clade_m1_formal",
        profile: "production",
    };
    let migration = prod.call(&["migrate"], None);
    assert_eq!(migration["simulation"], false);
    assert_eq!(prod.call(&["migrate"], None), migration);
    for text in [IDEA, DESIGN, PLAN] {
        assert_eq!(prod.apply(parse(text))["document"]["revision"], 1);
    }
    assert_eq!(prod.work("attempt")["error"], "simulation_disabled");
    assert_eq!(prod.apply(parse(START))["error"], "not_approved");
    let wrong = Cli {
        profile: "simulation",
        ..prod
    };
    assert_eq!(wrong.call(&["migrate"], None)["error"], "profile_mismatch");
    assert_eq!(wrong.work("test")["error"], "profile_mismatch");
    let mut formal = connect(prod.db);
    assert_eq!(
        formal
            .query_one("SELECT count(*) FROM clade.approvals", &[])
            .unwrap()
            .get::<_, i64>(0),
        0
    );
    assert!(
        formal
            .query_one("SELECT to_regclass('clade.simulated_remote') IS NULL", &[])
            .unwrap()
            .get::<_, bool>(0)
    );
    let request = json!({"request_id":"forged","command":{"op":"approve","id":"DES-35"}});
    assert_eq!(prod.apply(request)["error"], "invalid_input");
}

fn race<T: Send>(left: impl FnOnce() -> T + Send, right: impl FnOnce() -> T + Send) -> [T; 2] {
    let barrier = Barrier::new(2);
    std::thread::scope(|s| {
        let a = s.spawn(|| {
            barrier.wait();
            left()
        });
        let b = s.spawn(|| {
            barrier.wait();
            right()
        });
        [a.join().unwrap(), b.join().unwrap()]
    })
}

#[test]
#[ignore = "requires isolated PostgreSQL; run check.ps1 -M1"]
fn competing_patches_workers_and_atomic_failure() {
    let cli = Cli::new("race");
    cli.apply(parse(IDEA));
    cli.apply(parse(DESIGN));
    let [a, b] = race(
        || cli.apply(patch(1, "left")),
        || cli.apply(patch(1, "right")),
    );
    assert_eq!(cli.apply(patch(1, "left")), a);
    assert_eq!(cli.apply(patch(1, "right")), b);
    let (winner, loser) = if a.get("error").is_none() {
        (a, b)
    } else {
        (b, a)
    };
    assert_eq!(winner["document"]["revision"], 2);
    assert_eq!(loser["error"], "revision_conflict");
    assert_eq!(loser["head"], 2);
    assert_eq!(loser["changed_fields"], json!(["/draft/body"]));

    let mut db = connect("postgres");
    let edit=db.execute("UPDATE clade.revisions SET snapshot='{}' WHERE workspace='race' AND doc='DES-35' AND rev=1",&[]).unwrap_err();
    assert_eq!(edit.code().unwrap().code(), "55000");
    // Force the last insert to fail; the revision, inbox and outbox must roll back together.
    db.batch_execute(
        "ALTER TABLE clade.audit ADD CONSTRAINT injected
        CHECK (workspace <> 'race' OR request_id <> 'plan-9')",
    )
    .unwrap();
    let mut plan = parse(PLAN);
    plan["command"]["design"]["revision"] = json!(2);
    assert_eq!(cli.apply(plan.clone())["error"], "database_error");
    assert_eq!(cli.work("no-orphan")["idle"], true);
    assert_eq!(
        cli.query(json!({"op":"show","document":{"id":"PLAN-9","revision":1}}))["error"],
        "not_found"
    );
    db.batch_execute("ALTER TABLE clade.audit DROP CONSTRAINT injected")
        .unwrap();
    assert_eq!(cli.apply(plan)["document"]["revision"], 1);
    let results = race(|| cli.work("worker1"), || cli.work("worker2"));
    assert_eq!(results.iter().filter(|r| r["idle"] == true).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|r| r["simulated_approval"]["design"]["revision"] == 2)
            .count(),
        1
    );
    assert_eq!(cli.apply(parse(START))["status"], "ready");
    // A retry of the same job request is never interpreted as a new poll.
    let [x, y] = race(|| cli.work("shared"), || cli.work("shared"));
    assert_eq!(x, y);
    assert_eq!(x["lease"]["owner"], "A");
    assert_eq!(cli.ok("later")["submission"]["status"], "submitted");
}

#[test]
#[ignore = "requires isolated PostgreSQL; run check.ps1 -M1"]
fn workspace_path_scope_and_a_new_rule_can_block_dispatch() {
    let cli = Cli::new("scope");
    cli.setup();
    let other = Cli::new("neighbor");
    let query = json!({"op":"context","repository":"tasks","path":"src/tasks/a.rs"});
    assert_eq!(other.query(query.clone())["rules"], json!([]));
    assert_eq!(other.apply(parse(PLAN))["error"], "not_found");
    assert_eq!(other.query(parse(INSPECT))["error"], "not_found");
    assert_eq!(other.apply(parse(IDEA))["document"]["revision"], 1);
    let mut wrong = query.clone();
    wrong["repository"] = json!("another");
    assert_eq!(cli.query(wrong)["rules"], json!([]));
    let mut escape = query.clone();
    escape["path"] = json!("src/tasks/../private");
    assert_eq!(cli.query(escape)["error"], "invalid_path");
    let mut outside = parse(START);
    outside["request_id"] = json!("outside");
    outside["command"]["path"] = json!("src/tasks-admin/mod.rs");
    assert_eq!(cli.apply(outside)["error"], "path_binding_mismatch");
    cli.ok("claim");
    cli.ok("submit");
    let mut design = parse(DESIGN);
    design["request_id"] = json!("extra-design");
    design["command"]["id"] = json!("DES-36");
    cli.apply(design);
    let mut plan = parse(PLAN);
    plan["request_id"] = json!("extra-plan");
    plan["command"]["id"] = json!("PLAN-10");
    plan["command"]["design"]["id"] = json!("DES-36");
    cli.apply(plan);
    cli.ok("verify");
    cli.ok("extra-review");
    assert_eq!(cli.query(query)["rules"].as_array().unwrap().len(), 2);
    assert_eq!(cli.work("no-send")["error"], "path_binding_mismatch");
    let status = cli.query(parse(INSPECT));
    assert_eq!(status["can_dispatch"], false);
    assert_eq!(status["report"]["intents"], json!([]));
}

#[test]
#[ignore = "requires isolated PostgreSQL; run check.ps1 -M1"]
fn stale_review_and_revision_before_or_after_dispatch() {
    let stale = Cli::new("candidate");
    for text in [IDEA, DESIGN, PLAN] {
        stale.apply(parse(text));
    }
    stale.apply(patch(1, "change"));
    assert_eq!(stale.work("delayed-review")["error"], "stale_binding");
    assert_eq!(stale.apply(parse(START))["error"], "stale_binding");
    for name in ["before", "after"] {
        let cli = Cli::new(name);
        cli.setup();
        for step in ["claim", "submit", "verify"] {
            cli.ok(step);
        }
        if name == "after" {
            cli.ok("send");
        }
        assert_eq!(cli.apply(parse(AMEND))["document"]["revision"], 2);
        let status = cli.query(parse(INSPECT));
        assert_eq!(status["can_dispatch"], false);
        if name == "before" {
            assert_eq!(cli.work("send")["error"], "stale_binding");
            assert_eq!(status["report"]["intents"], json!([]));
        } else {
            assert!(status["report"]["pending"].is_object());
            cli.ok("lost");
            let receipt = cli.ok("check");
            assert_eq!(receipt["receipt"]["status"], "stopped");
            assert!(receipt["receipt"]["observed_commit"].is_string());
            assert!(receipt["receipt"]["pending"].is_null());
        }
    }
}

#[test]
#[ignore = "requires isolated PostgreSQL; run check.ps1 -M1"]
fn unknown_remote_stays_pending_until_matching_observation() {
    let cli = Cli::new("uncertain");
    cli.setup();
    for step in ["claim", "submit", "verify"] {
        cli.ok(step);
    }
    let mut db = connect("postgres");
    // An independently committed remote cannot be read reliably at first.
    db.batch_execute(
        "ALTER TABLE clade.simulated_remote ADD CONSTRAINT offline
        CHECK (workspace <> 'uncertain')",
    )
    .unwrap();
    assert_eq!(cli.work("send")["error"], "database_error");
    db.batch_execute("ALTER TABLE clade.simulated_remote DROP CONSTRAINT offline")
        .unwrap();
    let sent = cli.ok("send");
    cli.ok("lost");
    assert_eq!(cli.work("check")["error"], "outcome_unknown");
    let status = cli.query(parse(INSPECT));
    assert_eq!(status["report"]["state"]["status"], "reconciling");
    assert_eq!(status["report"]["pending"], sent["possibly_sent"]);
    assert_eq!(cli.work("idle")["idle"], true);
    db.execute(
        "INSERT INTO clade.simulated_remote VALUES ('uncertain','tasks',12,$1,'observed')",
        &[&sent["possibly_sent"]],
    )
    .unwrap();
    assert_eq!(
        cli.apply(json!({"request_id":"lookup","command":{"op":"reconcile","run":"csv-page"}}))["queued"],
        "check"
    );
    assert_eq!(cli.ok("again")["receipt"]["commit"], "observed");
    assert_eq!(
        cli.query(parse(INSPECT))["report"]["intents"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
#[ignore = "requires isolated PostgreSQL; run check.ps1 -M1"]
fn documented_files_and_offline_replay_agree() {
    let cli = Cli::new("guide");
    let apply = |name: &str| {
        let path = format!("fixtures/m1/{name}.json");
        let result = cli.call(&["apply", &path], None);
        assert!(result.get("error").is_none(), "{name}: {result}");
    };
    for file in ["idea", "design", "plan"] {
        apply(file);
    }
    cli.ok("review-page");
    apply("start");
    cli.ok("claim-a");
    apply("amend");
    assert_eq!(cli.work("late-a")["error"], "stale_binding");
    apply("plan-all");
    cli.ok("review-all");
    apply("start-all");
    for id in [
        "claim-b",
        "submit-b",
        "verify-b",
        "dispatch-b",
        "lost-b",
        "check-b",
    ] {
        cli.ok(id);
    }
    for (file, expected) in [("inspect", "stopped"), ("inspect-all", "succeeded")] {
        let path = format!("fixtures/m1/{file}.json");
        let view = cli.call(&["query", &path], None);
        assert_eq!(view["report"]["state"]["status"], expected);
        let log: clade_engine::Log = serde_json::from_value(view["run"]["log"].clone()).unwrap();
        assert_eq!(json!(clade_engine::replay(&log).unwrap()), view["report"]);
    }
}

#[test]
#[ignore = "requires isolated PostgreSQL; run check.ps1 -M1"]
fn pending_receipt_cannot_revive_a_replaced_plan_or_overlapping_rule() {
    for workspace in ["superseded", "overlap"] {
        let cli = Cli::new(workspace);
        cli.setup();
        for step in ["claim", "submit", "verify", "send"] {
            cli.ok(step);
        }
        let mut plan = parse(PLAN);
        plan["request_id"] = json!("replacement");
        if workspace == "superseded" {
            plan["command"]["base_rev"] = json!(1);
            plan["command"]["body"] = json!("revised criteria");
        } else {
            let mut design = parse(DESIGN);
            design["request_id"] = json!("also");
            design["command"]["id"] = json!("DES-36");
            cli.apply(design);
            plan["command"]["design"]["id"] = json!("DES-36");
            plan["command"]["id"] = json!("PLAN-10");
        }
        assert!(cli.apply(plan)["document"].is_object());
        cli.ok("lost");
        cli.ok("next-review");
        let result = cli.ok("lookup");
        assert_eq!(result["receipt"]["status"], "stopped");
        assert!(result["receipt"]["observed_commit"].is_string());
        assert_eq!(cli.query(parse(INSPECT))["can_dispatch"], false);
    }
}

#[test]
#[ignore = "requires isolated PostgreSQL; run check.ps1 -M1"]
fn expired_submission_is_audited_and_can_be_reclaimed() {
    let cli = Cli::new("lease");
    cli.setup();
    let first = cli.ok("claim");
    let mut reclaim = json!({"request_id":"busy","command":{"op":"reclaim","run":"csv-page"}});
    let mut db = connect("postgres");
    // Move only this test's claim into the past; no sleeps or system clock changes.
    db.execute(
        "UPDATE clade.runs SET snapshot=jsonb_set(
        jsonb_set(snapshot,'{log,events,0,at}','1'),'{log,events,0,event,until}','2')
        WHERE workspace='lease'",
        &[],
    )
    .unwrap();
    assert_eq!(cli.work("expired")["error"], "lease_expired");
    assert_eq!(cli.apply(reclaim.clone())["queued"], "execute");
    reclaim["request_id"] = json!("same-recovery");
    assert_eq!(cli.apply(reclaim.clone())["queued"], "execute");
    let second = cli.ok("retry");
    assert!(second["lease"]["epoch"].as_u64().unwrap() > first["lease"]["epoch"].as_u64().unwrap());
    reclaim["request_id"] = json!("busy-again");
    assert_eq!(cli.apply(reclaim)["error"], "lease_busy");
    assert_eq!(
        cli.ok("submit")["submission"]["head"],
        second["simulated_head"]
    );
    let audit = cli.query(json!({"op":"audit","after":0}));
    assert!(
        audit["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["result"]["error"] == "lease_expired")
    );
}

#[test]
#[ignore = "requires isolated PostgreSQL; run check.ps1 -M1"]
fn remote_conflict_is_not_an_absent_receipt() {
    let cli = Cli::new("remote");
    cli.setup();
    for step in ["claim", "submit", "verify", "send", "lost", "check"] {
        cli.ok(step);
    }
    let mut start = parse(START);
    start["request_id"] = json!("second");
    start["command"]["run"] = json!("other");
    assert_eq!(cli.apply(start)["status"], "ready");
    for step in ["claim2", "submit2", "verify2", "send2", "lost2"] {
        cli.ok(step);
    }
    let refusal = cli.work("check2");
    assert_eq!(refusal["error"], "target_mismatch");
    assert_eq!(refusal["expected"]["action"], "other");
    assert_eq!(refusal["observed"]["action"], "csv-page");
    assert_eq!(cli.work("idle")["idle"], true);
}

#[test]
#[ignore = "requires isolated PostgreSQL; run check.ps1 -M1"]
fn workspace_lock_requires_a_fresh_snapshot_after_waiting() {
    let mut db = connect("postgres");
    db.batch_execute("CREATE DATABASE clade_m1_rr").unwrap();
    db.batch_execute(
        "ALTER DATABASE clade_m1_rr SET default_transaction_isolation = 'repeatable read'",
    )
    .unwrap();
    let cli = Cli {
        workspace: "isolation",
        db: "clade_m1_rr",
        profile: "simulation",
    };
    assert_eq!(cli.call(&["migrate"], None)["version"], 1);
    let mut conn = connect(cli.db);
    assert_eq!(
        conn.query_one("SHOW transaction_isolation", &[])
            .unwrap()
            .get::<_, String>(0),
        "repeatable read"
    );
    conn.batch_execute(
        "ALTER TABLE clade.audit ADD CONSTRAINT read_committed
        CHECK (current_setting('transaction_isolation') = 'read committed')",
    )
    .unwrap();
    cli.setup();
    assert_eq!(cli.ok("claim")["lease"]["owner"], "A");
    // A waiter must see authority withdrawn while it was blocked. Use a
    // separate session to observe an actual wait, not a guessed sleep ordering.
    let mut holder = conn.transaction().unwrap();
    let pid: i32 = holder
        .query_one(
            "SELECT pg_backend_pid() FROM clade.workspaces WHERE workspace='isolation' FOR UPDATE",
            &[],
        )
        .unwrap()
        .get(0);
    let waiter = std::thread::spawn(move || cli.work("submit"));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
    loop {
        let waiting:bool = db.query_one(
            "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE $1=ANY(pg_blocking_pids(pid)))",
            &[&pid]).unwrap().get(0);
        if waiting {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "CLI did not wait for workspace lock"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(
        holder
            .execute(
                "UPDATE clade.documents SET effective=NULL
        WHERE workspace='isolation' AND doc='DES-35'",
                &[]
            )
            .unwrap(),
        1
    );
    holder.commit().unwrap();
    assert_eq!(waiter.join().unwrap()["error"], "not_approved");
    assert_eq!(cli.query(parse(INSPECT))["report"]["seq"], 1);
}

#[test]
#[ignore = "requires isolated PostgreSQL; run check.ps1 -M1"]
fn authorization_precedes_cached_requests_and_history_reads() {
    let cli = Cli::new("permissions");
    assert_eq!(cli.apply(parse(IDEA))["document"]["id"], "IDEA-12");
    let mut db = connect("postgres");
    db.execute(
        "UPDATE clade.workspaces SET owner_name='other_owner' WHERE workspace='permissions'",
        &[],
    )
    .unwrap();
    for result in [
        cli.apply(parse(IDEA)),
        cli.query(json!({"op":"audit","after":0})),
        cli.query(json!({"op":"show","document":{"id":"IDEA-12","revision":1}})),
        cli.call(&["migrate"], None),
        cli.work("denied"),
    ] {
        assert_eq!(
            result,
            json!({"schema":"clade.m1.v1","error":"unauthorized"})
        );
    }
}
