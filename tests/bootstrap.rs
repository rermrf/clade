//! .8-A1. This isolated owner drives the public CLI up to, never past, proposal.
use clade_engine::{
    device::context::agent::v2,
    project::{
        candidate::hash,
        processor::{Budget, ProcessorRef, Recipe, Role, Suite},
    },
};
use postgres::{Client, NoTls};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    env,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

#[path = "support/bootstrap/capacity.rs"]
mod capacity;

const TASK: &str = include_str!("../fixtures/m5-5/bootstrap/task.json");
const BLACK_BOX: &[u8] = include_bytes!("../fixtures/m5-5/bootstrap/observe.cjs");
const W: [&str; 5] = [
    "README.md",
    "crates/store/src/lib.rs",
    "src/doctor.rs",
    "src/main.rs",
    "tests/cli.rs",
];
const W2: [&str; 3] = ["README.md", "src/doctor.rs", "tests/doctor_hints.rs"];

fn package() -> String {
    let lf = |s: &str| hash(s.replace("\r\n", "\n").as_bytes());
    hash(
        format!(
            "{}{}",
            lf(TASK),
            lf(std::str::from_utf8(BLACK_BOX).unwrap())
        )
        .as_bytes(),
    )
}

fn clean(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.env_clear();
    for key in ["PATH", "WINDIR", "SYSTEMROOT", "TEMP", "TMP", "PATHEXT"] {
        if let Some(v) = env::var_os(key) {
            cmd.env(key, v);
        }
    }
    cmd.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        );
    cmd
}
fn git(repo: &Path, args: &[&str]) -> Vec<u8> {
    let out = clean("git")
        .current_dir(repo)
        .args(["--no-replace-objects", "-c", "core.hooksPath="])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "local Git operation failed");
    out.stdout
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap()
}
fn config(k: &str) -> String {
    env::var(format!("CLADE_M1_TEST_{k}")).unwrap()
}
fn db(name: &str) -> Client {
    let mut db = Client::configure()
        .host("127.0.0.1")
        .port(config("PORT").parse().unwrap())
        .user("clade_m0")
        .dbname(name)
        .password(config("PASSWORD"))
        .connect(NoTls)
        .unwrap();
    let dir: String = db.query_one("SHOW data_directory", &[]).unwrap().get(0);
    assert_eq!(dir, config("DATA"));
    assert!(dir.starts_with("/var/lib/postgresql/data/clade-pg-"));
    db
}
fn cli(repo: &Path, op: &str, input: Value, error: Option<&str>) -> Value {
    let mut cmd = clean(env!("CARGO_BIN_EXE_clade"));
    cmd.env("CLADE_PG_DATABASE", "bootstrap")
        .env("CLADE_PG_USER", "clade_m0")
        .env("CLADE_PG_PORT", config("PORT"))
        .env("CLADE_PG_PASSWORD", config("PASSWORD"))
        .env("CLADE_PROFILE", "production")
        .env("CLADE_WORKSPACE", "bootstrap")
        .env("CLADE_BASELINE_REPO", repo)
        .arg(op);
    if !input.is_null() {
        cmd.arg("-");
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if !input.is_null() {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.to_string().as_bytes())
            .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let (data, blank) = if out.status.success() {
        (out.stdout, out.stderr)
    } else {
        (out.stderr, out.stdout)
    };
    assert!(blank.is_empty());
    let mut wire: Value = serde_json::from_slice(&data).unwrap();
    let code = wire["error"]
        .as_str()
        .or_else(|| wire["error"]["code"].as_str());
    assert_eq!(code, error, "{op} {}", input["op"]);
    assert_eq!(out.status.code(), Some(if error.is_some() { 2 } else { 0 }));
    assert_eq!(
        wire["schema"],
        input["schema"].as_str().unwrap_or("clade.m1.v1")
    );
    wire["result"].take()
}

#[test]
fn two_distinct_rounds_have_exact_paths_and_bounded_observation() {
    let t: Value = serde_json::from_str(TASK).unwrap();
    assert_eq!(t["base"], "2c5698093e6e6845ccc0ac6c80c51aa6c2aa961d");
    assert_eq!(t["tree"], "23c3d238e6316b7adcc53ecf3d5bc39f2e035221");
    assert_eq!(t["timeout_ms"], 10000);
    assert_eq!(
        t["rust"],
        "sha256:786c9d8bfc0186b868cb621a650ee9066803ecf7a138dc294a5d8d127bfe6e2a"
    );
    let it = &t["iterations"];
    assert_eq!(it.as_array().unwrap().len(), 2);
    assert_ne!(it[0]["plan"], it[1]["plan"]);
    assert_eq!(it[0]["write"], json!(W));
    assert_eq!(it[1]["write"], json!(W2));
    assert_eq!(it[0]["add"], "src/doctor.rs");
    assert_eq!(it[1]["add"], "tests/doctor_hints.rs");
    assert_eq!(it[0]["readExtra"], json!(["Cargo.toml", "src/online.rs"]));
    assert_eq!(it[1]["readExtra"], json!(["src/main.rs", "tests/cli.rs"]));
}

fn build_input(p: &str) -> bool {
    matches!(
        p,
        "Cargo.toml"
            | "Cargo.lock"
            | "README.md"
            | "infra/lance/bridge.cjs"
            | "tests/cli.rs"
            | "fixtures/m0/csv-r7.json"
            | "fixtures/m0/csv-r8.json"
            | "fixtures/m0/csv-r7.expected.json"
            | "fixtures/m0/csv-r8.expected.json"
            | "fixtures/m1/design.json"
    ) || p.starts_with("src/")
        || p.starts_with("crates/")
            && (p.contains("/src/") || p.contains("/migrations/") || p.ends_with("/Cargo.toml"))
}
fn stage(repo: &Path, t: &Value) -> (Value, Vec<Value>) {
    let baseline = |input| cli(repo, "baseline", input, None);
    let input = json!({"op":"stage","repo_id":"clade","source_ref":"bootstrap","base":{"algorithm":"sha1","value":t["base"]},
      "policy":{"max_bytes":4194304,"max_objects":4096,"page_size":32,"storage_bytes":16777216,"grace_seconds":3600}});
    let r = baseline(input.clone());
    assert_eq!(baseline(input), r);
    let b = &r["baseline"];
    assert_eq!(
        b["base_tree"],
        json!({"algorithm":"sha1","value":t["tree"]})
    );
    assert_eq!(b["file_count"], 291);
    assert_eq!(b["byte_count"], 3642828);
    assert_eq!(
        b["manifest_sha256"],
        "07329ae5b44eb978d5bb7e8f7a79e48818e9d273f9985c791cba468695c51f2c"
    );
    assert_eq!(
        r["snapshot"],
        "20f50d7816f2ea0b0d0291c1846c0a5348714351d2f5fafa48617247a0bbb085"
    );
    let mut entries = vec![];
    for page in 0..10 {
        let v =
            baseline(json!({"op":"page","repo_id":"clade","snapshot":r["snapshot"],"page":page}));
        assert_eq!(v["pages"], 10);
        entries.extend(v["entries"].as_array().unwrap().iter().cloned());
    }
    assert_eq!(entries.len(), 291);
    assert_eq!(
        entries
            .iter()
            .filter(|e| text(&e["path"]).starts_with('.'))
            .count(),
        12
    );
    assert_eq!(
        clade_engine::project::digest_version("manifest", &entries, 2).unwrap(),
        b["manifest_sha256"]
    );
    println!(
        "B manifest={} snapshot={}",
        b["manifest_sha256"], r["snapshot"]
    );
    (r, entries)
}

fn register(t: &Value, entries: &[Value]) -> (Value, Value, Suite) {
    let first = &t["iterations"][0];
    let paths = entries
        .iter()
        .map(|e| text(&e["path"]))
        .collect::<BTreeSet<_>>();
    assert!(
        !paths
            .iter()
            .any(|p| p.contains("doctor") || p.contains("bootstrap"))
    );
    let mut compile: Vec<_> = paths
        .iter()
        .filter(|p| build_input(p))
        .map(|p| p.to_string())
        .collect();
    compile.push(text(&first["add"]).into());
    compile.sort();
    let image = text(&t["rust"]).strip_prefix("sha256:").unwrap();
    let bind = |role| ProcessorRef::bind(role, Recipe::RustCliPool, image.into()).unwrap();
    let suite = Suite {
        schema: 2,
        model: ProcessorRef::bind(Role::Model, Recipe::Structured, v2::IMAGE.into()).unwrap(),
        test: bind(Role::SelfTest),
        verify: bind(Role::Verify),
        build: ProcessorRef::bind(Role::Build, Recipe::RustCliArtifact, image.into()).unwrap(),
        compile,
        required_code: vec![],
        limits: Budget {
            window: 65536,
            output: 24576,
            total_output: 196608,
            tests: 3,
            actions: 64,
            fee_micros: 0,
            step_ms: 20000,
            log_bytes: 524288,
        },
    };
    let locks = ["Cargo.lock", "Cargo.toml"].map(
        |p| json!({"path":p,"sha256":entries.iter().find(|e|e["path"]==p).unwrap()["sha256"]}),
    );
    let mut read: BTreeSet<_> = W.into_iter().collect();
    read.extend(first["readExtra"].as_array().unwrap().iter().map(text));
    let writes = W.map(|p| {
        assert_eq!(paths.contains(p), first["add"] != p);
        assert!(suite.compile.iter().any(|c| c == p));
        json!({"path":p,"ops":[if first["add"]==p{"add"}else{"modify"}]})
    });
    assert!(
        read.iter()
            .all(|p| !p.starts_with('.') && suite.compile.iter().any(|c| c == p))
    );
    assert!(suite.compile.iter().all(|p| !p.starts_with('.')));
    let test = suite.test.component();
    let verify = suite.verify.component();
    let stages = ["build", "candidate", "pr", "promote", "rollback", "stage"];
    let handlers=stages.map(|stage|{
        let h=if stage=="build"{suite.build.component()}else{suite.verify.component()};
        json!({"stage":stage,"id":h.id,"digest":h.digest,"version":h.version,"parameter_schema":"fixed_v2","params":[]})
    });
    let rule = json!({"check":test,"inputs":["code"],"expected":{"kind":"exit","value":0},"matcher_ref":"equal_v1","result_schema_ref":"exit_v1","verifier_policy_ref":"protected","log_policy":"retained","timeout_ms":suite.test_ms()});
    let cap = json!({"repository":"clade","project_root":".","target_branch":"main","targets":[{"id":"linux","platform":"linux-amd64","output_kind":"rust"}],
        "read_rules":read,"write_rules":writes,"toolchain":{"image_digest":image,"tools":suite.components(),"lock_inputs":locks,"processors":suite},
        "handlers":handlers,"required_checks":[test.id],"environments":[{"logical":"preview","controlled_target":"isolated-preview","handler_ref":verify},
          {"logical":"release","controlled_target":"isolated-release","handler_ref":verify}],
        "data_class":"internal","budgets":{"attempts":2,"seconds":540,"files":5,"bytes":262144}});
    let mut registry = json!({"schema":1,"kind":"registry","workspace":"bootstrap","repo_id":"clade","id":"registry","rev":1,"origin":"fixture",
        "body":{"enabled":true,"allowed":cap,"issuer":"isolated-checker","verifier_digest":verify.digest,"checks":[{"stages":stages,"rule":rule}]}});
    let second = W2.map(|p| json!({"path":p,"ops":[if p==W2[2]{"add"}else{"modify"}]}));
    let ceiling = &mut registry["body"]["allowed"];
    ceiling["budgets"]["files"] = json!(6);
    ceiling["read_rules"]
        .as_array_mut()
        .unwrap()
        .push(json!(W2[2]));
    ceiling["write_rules"][2]["ops"] = json!(["add", "modify"]);
    ceiling["write_rules"]
        .as_array_mut()
        .unwrap()
        .push(second[2].clone());
    ceiling["toolchain"]["processors"]["compile"]
        .as_array_mut()
        .unwrap()
        .push(json!(W2[2]));
    registry["body"]["iterations"] = json!([writes, second]);
    registry["body"]["inspection_package"] = json!(package());
    let mut criterion = rule;
    for (k, v) in [
        ("id", json!("cli")),
        ("task", json!("diagnose")),
        ("required", json!(true)),
        ("stages", json!(stages)),
        ("source", json!({"id":"Design","revision":1})),
    ] {
        criterion[k] = v;
    }
    (registry, criterion, suite)
}

#[test]
#[ignore = "fresh disposable Compose only: check.ps1 -Offline -M3 -Bootstrap"]
fn native_bootstrap_without_authorization() {
    two_distinct_rounds_have_exact_paths_and_bounded_observation();
    let t: Value = serde_json::from_str(TASK).unwrap();
    let b = text(&t["base"]);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    git(
        dir,
        &["init", "--bare", "--template=", "--object-format=sha1"],
    );
    git(
        dir,
        &[
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.file.allow=always",
            "fetch",
            "--no-tags",
            "--no-write-fetch-head",
            env!("CARGO_MANIFEST_DIR"),
            &format!("{b}:refs/heads/main"),
        ],
    );
    git(dir, &["fsck", "--strict", "--no-dangling", b]);
    for path in W.into_iter().filter(|p| *p != "src/doctor.rs") {
        let bytes = git(dir, &["cat-file", "blob", &format!("{b}:{path}")]);
        if path.ends_with(".rs") {
            assert!(!String::from_utf8(bytes).unwrap().contains("doctor"));
        }
    }
    db("postgres")
        .batch_execute("CREATE DATABASE bootstrap")
        .unwrap();
    let mut database = db("bootstrap");
    let apply = |v| cli(dir, "apply", v, None);
    let query = |op: &str, payload| {
        cli(
            dir,
            "query",
            json!({"schema":"clade.project.v1","workspace":"bootstrap","op":op,"payload":payload}),
            None,
        )
    };
    let document = |op: &str, payload| {
        apply(
            json!({"schema":"clade.project.v1","workspace":"bootstrap","request_id":op,"op":op,"payload":payload}),
        )
    };
    assert_eq!(
        cli(dir, "migrate", Value::Null, None)["storage_version"],
        14
    );
    let (r, entries) = stage(dir, &t);
    let (registry, criterion, suite) = register(&t, &entries);
    let first = &t["iterations"][0];
    let paths = W.into_iter().chain(W2).collect::<BTreeSet<_>>();
    let design = format!("{}\nInspection SHA256 {}", text(&t["design"]), package());
    let requirement = document(
        "idea",
        json!({"id":"Requirement","repository":"clade","body":t["requirement"],"origin":"bootstrap"}),
    );
    assert_eq!(requirement["status"], "draft");
    let draft = document(
        "design",
        json!({"id":"Design","idea":requirement["document"],"repository":"clade","draft":{"body":design,"paths":paths}}),
    );
    assert_eq!(draft["status"], "draft");
    apply(
        json!({"request_id":"guide","command":{"op":"page","class":"note","id":"Guide","repository":"clade","body":t["guide"]}}),
    );
    database
        .execute(
            "INSERT INTO clade.project_registry VALUES('bootstrap','clade',1,'clade',$1)",
            &[&registry.to_string()],
        )
        .unwrap();
    let contract = |kind: &str, body: Value| {
        let saved = apply(
            json!({"schema":"clade.project.v1","workspace":"bootstrap","request_id":kind,"op":format!("{kind}.put"),"base_rev":0,"payload":{"id":kind,"repo_id":"clade","body":body}}),
        );
        let result = query(&format!("{kind}.get"), saved);
        assert_eq!(result["status"], "frozen");
        result
    };
    let mut cap = registry["body"]["allowed"].clone();
    cap["policy_ref"] = query("registry.current", json!({"repo_id":"clade"}))["reference"].clone();
    let registered: clade_engine::project::Record<clade_engine::project::Registry> =
        serde_json::from_value(registry.clone()).unwrap();
    let validate =
        |v: &Value| registered.validate_profile(&serde_json::from_value(v.clone()).unwrap());
    assert!(validate(&cap).is_err());
    let mut second = cap.clone();
    second["write_rules"] = registry["body"]["iterations"][1].clone();
    second["read_rules"] = json!([
        "README.md",
        "src/doctor.rs",
        "src/main.rs",
        "tests/cli.rs",
        "tests/doctor_hints.rs"
    ]);
    second["budgets"]["files"] = json!(3);
    validate(&second).unwrap();
    let mut missing_package = registered.clone();
    missing_package.body.inspection_package = None;
    assert!(missing_package.validate_registry().is_err());
    let mut repeated = registered.clone();
    let it = repeated.body.iterations.as_mut().unwrap();
    it[1] = it[0].clone();
    assert!(repeated.validate_registry().is_err());
    let mut alias = second.clone();
    alias["write_rules"][1]["ops"] = json!(["add"]);
    assert!(validate(&alias).is_err());
    println!("inspection package {}", package());
    cap["write_rules"] = registry["body"]["iterations"][0].clone();
    cap["budgets"]["files"] = json!(5);
    cap["read_rules"].as_array_mut().unwrap().pop();
    assert!(validate(&cap).is_err());
    cap["toolchain"]["processors"] = json!(suite);
    validate(&cap).unwrap();
    let mut missing = cap.clone();
    missing["toolchain"]["processors"]["compile"]
        .as_array_mut()
        .unwrap()
        .pop();
    assert!(validate(&missing).is_err());
    let profile = contract("profile", cap.clone());
    let spec = contract(
        "acceptance",
        json!({"profile":profile["reference"],"target_id":"linux",
        "requirement":query("show",json!({"document":requirement["document"]}))["revision_ref"],
        "design":query("show",json!({"document":draft["document"]}))["revision_ref"],
        "tasks":[{"id":"diagnose","depends_on":[],"source":requirement["document"]}],"criteria":[criterion],"platform_gates":cap["required_checks"]}),
    );
    let plan = document(
        "plan",
        json!({"id":first["plan"],"design":draft["document"],"body":first["body"],"acceptance":{"spec":spec["reference"],"tasks":["diagnose"]}}),
    );
    apply(
        json!({"request_id":"flow","command":{"op":"workflow","base_rev":0,"yaml":include_str!("../fixtures/m3/review.yaml")}}),
    );
    let mut auth: Value =
        serde_json::from_str(include_str!("../fixtures/m5-5/authority.json")).unwrap();
    auth["schema"] = json!(2);
    auth["pool"] = json!("bootstrap");
    auth["members"].as_array_mut().unwrap().retain(|m| {
        m["actions"].as_array().unwrap().contains(&json!("develop")) && m["account"] != "alias"
    });
    auth["baseline"] = r["baseline"].clone();
    auth["base"] = r["baseline"]["base"].clone();
    auth["tree"] = r["baseline"]["base_tree"].clone();
    auth["locks"] = cap["toolchain"]["lock_inputs"].clone();
    auth["compile"] = json!(suite.compile);
    auth["verify"]["handler"] = json!(suite.verify.component());
    auth["model_image"] = json!(v2::IMAGE);
    auth["reads"] = json!(48);
    auth["reader"] = json!({"capability":{"repository":"clade","pool":"bootstrap","tool":"codex","mode":"edit","model":"structured-json-v2","platform":"linux-amd64"},"devices":["isolated"],"turns":8,"optional":[]});
    let pin = |a: &Value, error| {
        cli(
            dir,
            "baseline",
            json!({"op":"pin","repo_id":"clade","snapshot":r["snapshot"],"rev":1,"policy_rev":1,"authority":a.to_string()}),
            error,
        )
    };
    let mut drift = auth.clone();
    drift["locks"][0]["sha256"] = json!(hash(b"drift"));
    pin(&drift, Some("baseline_mismatch"));
    let mut premature = auth.clone();
    premature["compile"] = second["toolchain"]["processors"]["compile"].clone();
    pin(&premature, Some("baseline_mismatch"));
    let mut narrowed = auth.clone();
    narrowed["compile"].as_array_mut().unwrap().pop();
    pin(&narrowed, Some("invalid_processors"));
    pin(&auth, None);
    let propose = |id: &str, paths: Vec<&str>, expected| {
        cli(
            dir,
            "apply",
            json!({"schema":"clade.project.v2","workspace":"bootstrap","request_id":id,"base_rev":0,"op":"work.propose",
        "payload":{"order":"bootstrap-first","plan":plan["document"],"profile":profile["reference"],"spec":spec["reference"],
        "base":auth["base"],"paths":paths,"risk":"只读检查和脱敏边界，禁止改变写权限","cost":"离线预检，无外发权"}}),
            expected,
        )
    };
    propose("partial", W[..4].to_vec(), Some("incomplete_scope"));
    let mut extra = W.to_vec();
    extra.push(W2[2]);
    propose("second", extra, Some("path_denied"));
    propose("first", W.to_vec(), None);
    propose("first", W.to_vec(), None);
    let row = database
        .query_one(
            "SELECT bundle FROM clade.work_orders WHERE action='develop'",
            &[],
        )
        .unwrap();
    let bundle: Value = row.get(0);
    assert_eq!(bundle["origin"], "fixture");
    let scope = &bundle["scope"];
    assert!(scope.get("model_permit").is_none());
    assert_eq!(scope["ranges"]["read"], cap["read_rules"]);
    assert_eq!(scope["ranges"]["write"], cap["write_rules"]);
    assert_eq!(scope["ranges"]["compile"], json!(suite.compile));
    assert_eq!(scope["data_policy"]["outbound"], false);
    assert_eq!(
        cli(dir, "baseline", json!({"op":"verify_all"}), None)["verified"],
        1
    );
    for name in [
        "runs",
        "jobs",
        "outbox",
        "device_requests",
        "actions",
        "approvals",
        "production_approvals",
        "delivery_intents",
    ] {
        let n: i64 = database
            .query_one(&format!("SELECT count(*) FROM clade.{name}"), &[])
            .unwrap()
            .get(0);
        assert_eq!(n, 0, "{name}");
    }
    println!(
        "unapproved profile={} acceptance={} C={} R=7 W=5",
        profile["reference"]["digest"],
        spec["reference"]["digest"],
        suite.compile.len()
    );
    capacity::rehearse(dir, scope, &spec["record"], &t, &design);
}
