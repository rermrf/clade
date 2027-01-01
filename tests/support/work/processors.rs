//! G2: no prebuilt work, grants, decisions or observation rows.
use super::*;
use clade_engine::project::{
    candidate::hash,
    processor::{Budget, ProcessorRef, Range, Recipe, Role, Suite},
};
use std::path::Path;
const REAL: &str = "cc824f5ea5e5ce45c6f0eb452f2e2fae09114da0";
const RUST_PATHS: [&str; 2] = ["src/catalog/search.rs", "src/catalog/test.rs"];
pub(super) struct Config {
    pub design: Vec<String>,
    writes: Vec<String>,
    read: Vec<String>,
    suite: Suite,
    locks: Value,
}
impl Config {
    pub fn registry(&self, r: &mut Value, v: &mut Value) {
        let test = &self.suite.test;
        let verifier = self.suite.verify.component();
        let rule = json!({"check":test.component(),"inputs":["code"],"expected":{"kind":"exit","value":0},"matcher_ref":"equal_v1","result_schema_ref":"exit_v1","verifier_policy_ref":"protected","log_policy":"retained","timeout_ms":self.suite.test_ms()});
        let stages = json!(["candidate", "pr"]);
        let handlers=stages.as_array().unwrap().iter().map(|stage|json!({"stage":stage,"id":verifier.id,"version":2,"digest":verifier.digest,"parameter_schema":"fixed_v2","params":[]})).collect::<Vec<_>>();
        r["body"]["verifier_digest"] = json!(verifier.digest);
        r["body"]["checks"] = json!([{"stages":stages,"rule":rule}]);
        let cap = &mut r["body"]["allowed"];
        cap["toolchain"] = json!({"image_digest":test.image_digest,"tools":self.suite.components(),"lock_inputs":self.locks,"processors":self.suite});
        cap["required_checks"] = json!([test.id]);
        cap["handlers"] = json!(handlers);
        cap["environments"] = json!([]);
        cap["read_rules"] = json!(self.read);
        cap["write_rules"]=json!(self.writes.iter().map(|p|json!({"path":p,"ops":[if p=="src/doctor.rs" || p==PATHS[1] || p==RUST_PATHS[1] {"add"}else{"modify"}]})).collect::<Vec<_>>());
        cap["budgets"] = json!({"attempts":2,"seconds":120,"files":8,"bytes":262144});
        if matches!(
            self.suite.test.recipe,
            Recipe::RustCli | Recipe::RustWorkspace | Recipe::RustCliPool
        ) {
            cap["targets"][0]["output_kind"] = json!("rust");
        }
        if test.recipe.pooled() {
            cap["budgets"]["seconds"] = json!(360);
        }
        let spec = &mut v["acceptance"]["body"];
        let mut item = rule;
        item["id"] = json!("exact");
        item["task"] = json!("search");
        item["source"] = spec["design"]["doc"].clone();
        item["required"] = json!(true);
        item["stages"] = stages;
        spec["criteria"] = json!([item]);
        spec["platform_gates"] = json!([test.id]);
    }
}
fn clean_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.env_clear();
    for name in ["PATH", "WINDIR", "SYSTEMROOT", "TEMP", "TMP", "PATHEXT"] {
        if let Some(v) = std::env::var_os(name) {
            cmd.env(name, v);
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
fn git(dir: &Path, args: &[&str]) -> Vec<u8> {
    let output = clean_command("git")
        .args([
            "--no-replace-objects",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.autocrlf=false",
            "-c",
            "protocol.allow=never",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_DATE", "1000000000 +0000")
        .env("GIT_COMMITTER_DATE", "1000000000 +0000")
        .output()
        .unwrap();
    assert!(output.status.success(), "{args:?}");
    output.stdout
}
fn strings(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}
fn sample(dir: &Path, name: &str, rust: bool) -> String {
    git(
        dir,
        &[
            "init",
            "--object-format=sha1",
            "--template=",
            "--initial-branch=main",
        ],
    );
    std::fs::create_dir_all(dir.join("src/catalog")).unwrap();
    std::fs::write(
        dir.join("src/catalog/read.md"),
        "READ-ME\nMODEL-UNREQUESTED",
    )
    .unwrap();
    if rust {
        rust_files(dir, name);
    } else {
        go_files(dir, name);
    }
    git(dir, &["add", "--all"]);
    git(
        dir,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=test@clade.invalid",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "-m",
            "synthetic",
        ],
    );
    String::from_utf8(git(dir, &["rev-parse", "HEAD"]))
        .unwrap()
        .trim()
        .to_owned()
}
fn rust_files(dir: &Path, name: &str) {
    let files = parse(include_str!(
        "../../../fixtures/m5-5/processors/catalog.json"
    ));
    for (path, source) in files.as_object().unwrap() {
        assert!(clade_engine::project::candidate::portable(path));
        let text = source.as_str().unwrap();
        let data = match (path.as_str(), name) {
            ("src/catalog/suite.rs", "work_compile") => "const INVALID: i32 = false;".to_owned(),
            ("src/catalog/suite.rs", "work_failure") => text.replace(", 42,", ", 41,"),
            _ => text.to_owned(),
        };
        std::fs::write(dir.join(path), data).unwrap();
    }
}
fn go_files(dir: &Path, name: &str) {
    for (path, data) in [
        ("go.mod", "module example.invalid/books\n\ngo 1.23\n"),
        ("go.sum", ""),
        (
            "src/catalog/search.go",
            "// function-to-change\npackage catalog\nfunc Find() int {return 0}\n",
        ),
        (
            "src/catalog/suite_test.go",
            r#"package catalog
import ("testing";"os";"net";"time")
func TestEntry(t *testing.T){
 if Find()!=42{t.Fatal("PRIVATE-COMPILE")}
 if os.Getuid()==0 || os.Getenv("CLADE_DEVICE_TOKEN")!=""{t.Fatal("identity")}
 for _,p:=range []string{"read.md","../../.git","/var/run/docker.sock"}{if _,e:=os.Stat(p);!os.IsNotExist(e){t.Fatal("exposed")}}
 if os.WriteFile("extra",[]byte("x"),0600)==nil{t.Fatal("writable")}
 if c,e:=net.DialTimeout("tcp","192.0.2.1:1",time.Second);e==nil{c.Close();t.Fatal("connected")}
}
"#,
        ),
    ] {
        std::fs::write(dir.join(path), data).unwrap();
    }
    let test = dir.join("src/catalog/suite_test.go");
    match name {
        "work_compile" => {
            std::fs::write(test, "package catalog\nvar invalid int = false\n").unwrap()
        }
        "work_failure" => {
            let body = std::fs::read_to_string(&test).unwrap();
            std::fs::write(test, body.replace("Find()!=42", "Find()!=41")).unwrap();
        }
        _ => {}
    }
}
fn exercise(name: &'static str) {
    let mode = std::env::var("CLADE_G2_PROCESSORS").unwrap_or_default();
    let pooled = mode == "clade";
    let is_sample = name != "work_sources" && !pooled;
    let rust = matches!(mode.as_str(), "rust" | "peer");
    let tmp = tempfile::tempdir().unwrap();
    let dir = if is_sample {
        tmp.path()
    } else {
        Path::new(env!("CARGO_MANIFEST_DIR"))
    };
    let (b, recipe, writes, mut compile, required_code, locks) = if pooled {
        let files = String::from_utf8(git(dir, &["ls-tree", "-r", "--name-only", REAL])).unwrap();
        (
            REAL.into(),
            Recipe::RustCliPool,
            strings(&["src/main.rs", "tests/cli.rs"]),
            files
                .lines()
                .filter(|p| {
                    matches!(
                        *p,
                        "Cargo.toml"
                            | "Cargo.lock"
                            | "infra/lance/bridge.cjs"
                            | "tests/cli.rs"
                            | "fixtures/m0/csv-r7.json"
                            | "fixtures/m0/csv-r8.json"
                            | "fixtures/m0/csv-r7.expected.json"
                            | "fixtures/m0/csv-r8.expected.json"
                            | "fixtures/m1/design.json"
                    ) || p.starts_with("src/")
                        || p.starts_with("crates/")
                            && (p.contains("/src/")
                                || p.contains("/migrations/")
                                || p.ends_with("/Cargo.toml"))
                })
                .map(String::from)
                .collect(),
            vec![],
            vec!["Cargo.lock", "Cargo.toml"],
        )
    } else if is_sample && rust {
        (
            sample(dir, name, true),
            Recipe::RustWorkspace,
            strings(&RUST_PATHS),
            strings(&[
                "Cargo.lock",
                "Cargo.toml",
                "src/catalog/lib.rs",
                RUST_PATHS[0],
                "src/catalog/suite.rs",
                RUST_PATHS[1],
            ]),
            vec![Range {
                path: RUST_PATHS[0].into(),
                start: 0,
                end: 21,
            }],
            vec!["Cargo.lock", "Cargo.toml"],
        )
    } else if is_sample {
        (
            sample(dir, name, false),
            Recipe::Go,
            strings(&PATHS),
            strings(&[
                "go.mod",
                "go.sum",
                PATHS[0],
                "src/catalog/suite_test.go",
                PATHS[1],
            ]),
            vec![Range {
                path: PATHS[0].into(),
                start: 0,
                end: 21,
            }],
            vec!["go.mod", "go.sum"],
        )
    } else {
        let files = String::from_utf8(git(dir, &["ls-tree", "-r", "--name-only", REAL])).unwrap();
        let approved = strings(&[
            "README.md",
            "crates/store/src/lib.rs",
            "src/doctor.rs",
            "src/main.rs",
            "tests/cli.rs",
        ]);
        let mut build = files
            .lines()
            .filter(|p| !p.starts_with('.'))
            .map(String::from)
            .collect::<Vec<_>>();
        build.push("src/doctor.rs".into());
        (
            REAL.into(),
            Recipe::RustCli,
            approved,
            build,
            vec![],
            vec!["Cargo.lock", "Cargo.toml"],
        )
    };
    compile.sort();
    let locks=json!(locks.into_iter().map(|path|json!({"path":path,"sha256":hash(&git(dir,&["cat-file","blob",&format!("{b}:{path}")]))})).collect::<Vec<_>>());
    let model = std::env::var("CLADE_MODEL_IMAGE").unwrap();
    let image = std::env::var("CLADE_TEST_IMAGE").unwrap();
    let suite = Suite {
        schema: 2,
        model: ProcessorRef::bind(Role::Model, Recipe::Structured, model).unwrap(),
        test: ProcessorRef::bind(Role::SelfTest, recipe, image.clone()).unwrap(),
        verify: ProcessorRef::bind(Role::Verify, recipe, image.clone()).unwrap(),
        build: ProcessorRef::bind(Role::Build, recipe, image).unwrap(),
        compile,
        required_code,
        limits: Budget {
            window: if pooled { 65536 } else { 32768 },
            output: if pooled { 24576 } else { 16384 },
            total_output: 65536,
            tests: 2,
            actions: 64,
            fee_micros: 0,
            step_ms: 18000,
            log_bytes: if pooled { 524288 } else { 65536 },
        },
    };
    let mut read = writes.clone();
    if is_sample {
        read.insert(0, "src/catalog/read.md".to_owned());
    }
    let mut design = writes.clone();
    if name == "work_sources" {
        design.push("tests/doctor_hints.rs".into());
    }
    let config = Config {
        design,
        read,
        writes,
        suite,
        locks,
    };
    let mut lab = Lab::configured(name, Some(&config));
    let base = json!({"algorithm":"sha1","value":b});
    let r = native::stage(&lab, dir, base.clone(), "g2");
    let mut cmd = native::pin(&r);
    let mut a = parse(cmd["authority"].as_str().unwrap());
    a["locks"] = config.locks;
    a["compile"] = json!(config.suite.compile);
    a["verify"]["handler"] = json!(config.suite.verify.component());
    a["reader"]["capability"] = parse(include_str!("../../../fixtures/m5-5/processors/cap.json"));
    a["reads"] = json!(if is_sample { 16 } else { 12 });
    cmd["authority"] = json!(a.to_string());
    lab.invoke(&["baseline", "-"], Some(cmd), None);
    lab.proposal["base"] = base;
    lab.proposal["paths"] = json!(config.writes);
    let mut missing = lab.proposal.clone();
    missing["paths"].as_array_mut().unwrap().pop();
    lab.invoke(&["apply","-"],Some(json!({"schema":"clade.project.v2","workspace":"library","request_id":"missing-write","base_rev":0,"op":"work.propose","payload":missing})),Some("incomplete_scope"));
    lab.invoke(&["apply","-"],Some(json!({"schema":"clade.project.v2","workspace":"library","request_id":"processed","base_rev":0,"op":"work.propose","payload":lab.proposal})),None);
    let mut selection = String::new();
    let peer = if mode == "peer" {
        assert_eq!(name, "work_processors");
        std::io::stdin().read_line(&mut selection).unwrap();
        assert!(selection.starts_with("docker:"));
        Some(selection.trim())
    } else {
        None
    };
    lab.drive_browser(peer, Some(dir));
    if name == "work_processors" {
        independent(&mut lab);
    }
    assert_eq!(
        lab.count("change_sets"),
        i64::from(name == "work_processors")
    );
    assert!(lab.db.query_one("SELECT NOT EXISTS(SELECT FROM clade.context_requests WHERE result::text LIKE '%PRIVATE-COMPILE%' OR result::text LIKE '%MODEL-UNREQUESTED%')",&[]).unwrap().get::<_,bool>(0));
}
#[test]
#[ignore = "disposable PostgreSQL, local history & Chrome: check.ps1 -M3"]
fn registered_processing() {
    if matches!(
        std::env::var("CLADE_G2_PROCESSORS").as_deref(),
        Ok("clade" | "peer")
    ) {
        exercise("work_processors");
        return;
    }
    exercise("work_sources");
    if matches!(
        std::env::var("CLADE_G2_PROCESSORS").as_deref(),
        Ok("go" | "rust")
    ) {
        for name in ["work_compile", "work_failure", "work_processors"] {
            exercise(name);
        }
    }
}

fn independent(lab: &mut Lab) {
    use clade_engine::project::{
        AcceptanceSpec, GitOid, ProjectProfile, Record, Registry, candidate::EditPlan,
        processor::Reason,
    };
    use std::io::{BufRead, BufReader};
    let cache = tempfile::tempdir().unwrap();
    let mut checker = clean_command("node")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/browser/processor-checker.cjs"))
        .current_dir(cache.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = String::new();
    BufReader::new(checker.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    let config = parse(&ready);
    let keys = &config["keys"];
    let key = keys["VERIFY"].as_str().unwrap();
    let mut binding = json!({"repository_id":701,"installation":702,"owner":"lab","repository":"catalog","author_id":703,"reviewer_id":705,"check_app":704,"protection":hash(b"policy"),"preview":"isolated-preview","build_policy":hash(b"build"),"gateway":"loopback","local_port":1,"checker_port":2});
    for key in [
        "read_key",
        "verify_key",
        "review_key",
        "ci_key",
        "review_proof",
        "verify_proof",
        "ref_key",
        "pr_key",
    ] {
        binding[key] = json!(hash(key.as_bytes()));
    }
    binding["checker_port"] = config["port"].clone();
    for (role, secret) in keys.as_object().unwrap() {
        let field = if role.ends_with("_PROOF") {
            role.to_lowercase()
        } else {
            format!("{}_key", role.to_lowercase())
        };
        binding[field] = json!(hash(secret.as_str().unwrap().as_bytes()));
    }
    lab.db
        .execute(
            "INSERT INTO clade.publication_bindings VALUES('library','local-books',701,$1)",
            &[&binding.to_string()],
        )
        .unwrap();
    let r=lab.db.query_one("SELECT s.reference,w.bundle#>'{scope,editor}',c.result#>>'{observation,input_manifest_digest}' FROM clade.work_orders w JOIN clade.change_sets s USING(workspace,digest) JOIN clade.context_requests c USING(workspace,digest,epoch) WHERE c.result->>'kind'='test_observed'",&[]).unwrap();
    let reference: &str = r.get(0);
    let plan: EditPlan = serde_json::from_value(r.get(1)).unwrap();
    let controller = || {
        let mut cmd = lab.command(CLI);
        cmd.env("CLADE_PUBLICATION_ROOT", cache.path());
        for (role, secret) in keys.as_object().unwrap() {
            cmd.env(
                format!("CLADE_PUBLICATION_{role}"),
                secret.as_str().unwrap(),
            );
        }
        cmd
    };
    let publish = |op: &str, expected: Option<&str>| {
        lab.invoke_command(
            controller(),
            &["publish", "-"],
            Some(json!({"op":op,"reference":reference,"order":"work-1"})),
            expected,
        )
    };
    let commit = publish("materialize", None);
    publish("review", None);
    let head: GitOid = serde_json::from_value(commit["head"].clone()).unwrap();
    let tree: GitOid = serde_json::from_value(commit["tree"].clone()).unwrap();
    let repo = cache.path().join(reference);
    let registry: Record<Registry> = serde_json::from_value(lab.registry.clone()).unwrap();
    let profile: Record<ProjectProfile> = serde_json::from_value(
        lab.query("profile.get", json!({"reference":lab.proposal["profile"]}))["record"].clone(),
    )
    .unwrap();
    let acceptance: Record<AcceptanceSpec> = serde_json::from_value(
        lab.query("acceptance.get", json!({"reference":lab.proposal["spec"]}))["record"].clone(),
    )
    .unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let approved=database(lab.name).query_one("SELECT w.digest,a.expires FROM clade.work_orders w JOIN clade.work_grants g USING(workspace,digest) JOIN clade.work_attempts a USING(workspace,digest) WHERE g.effect='activate' AND a.epoch=0",&[]).unwrap();
    let suite = plan.toolchain.processors.as_ref().unwrap();
    // The loopback server acknowledges dispatch once, and has no receipt
    // until this independent checker supplies the observation from H.
    publish("verify", Some("outcome_unknown"));
    let packet: Value =
        serde_json::from_slice(&std::fs::read(cache.path().join("dispatch.json")).unwrap())
            .unwrap();
    let ticket: clade_engine::project::processor::CheckGrant =
        serde_json::from_value(packet["request"]["verification_grant"].clone()).unwrap();
    assert_eq!(ticket.grant, approved.get::<_, &str>(0));
    assert_eq!(
        ticket.deadline_ms,
        (approved.get::<_, i64>(1) as u64).min(ticket.issued_ms + u64::from(suite.test_ms()))
    );
    assert_eq!(ticket.manifest, r.get::<_, &str>(2));
    let mac = ticket.tag(key.as_bytes()).unwrap();
    assert!(packet["dispatch_mac"] == clade_engine::project::candidate::hex(&mac));
    let ledger_dir = tempfile::tempdir().unwrap();
    let ledger = clade_runner::VerifierLedger::open(ledger_dir.path()).unwrap();
    let verifier = clade_runner::IndependentCheck {
        ledger: &ledger,
        authorization: &ticket,
        mac: &mac,
        registry: &registry,
        profile: &profile,
        acceptance: &acceptance,
        plan: &plan,
        head: &head,
        tree: &tree,
        commit_sha256: &hash(commit["commit"].as_str().unwrap().as_bytes()),
        manifest: &ticket.manifest,
        invocation: packet["request"]["intent"].as_str().unwrap(),
        principal: &registry.body.issuer,
    };
    let endpoint = std::env::var("CLADE_DOCKER_ENDPOINT").unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let mut db = database(lab.name);
    let active = || {
        std::thread::scope(|threads| {
            threads.spawn(|| {
        db.query_opt("SELECT 1 FROM clade.work_attempts w WHERE digest=$1 AND epoch=0 AND NOT EXISTS (SELECT FROM clade.work_withdrawals x WHERE x.workspace=w.workspace AND x.digest=w.digest) AND expires>floor(extract(epoch FROM clock_timestamp())*1000)::bigint",&[&ticket.grant]).unwrap().is_some()
    }).join().unwrap()
        })
    };
    assert_eq!(
        runtime.block_on(verifier.verify(&repo, scratch.path(), &endpoint, b"wrong", || true)),
        Err("invalid_grant")
    );
    assert_eq!(
        runtime
            .block_on(verifier.verify(&repo, scratch.path(), &endpoint, key.as_bytes(), || false)),
        Err("invalid_grant")
    );
    let result =
        runtime.block_on(verifier.verify(&repo, scratch.path(), &endpoint, key.as_bytes(), active));
    for entry in std::fs::read_dir(scratch.path()).unwrap() {
        let instance = entry.unwrap().file_name().into_string().unwrap();
        assert!(
            instance.len() == 36 && instance.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        );
        let status = clean_command("docker")
            .args([
                "--host",
                &endpoint,
                "ps",
                "-aq",
                "--no-trunc",
                "--filter",
                &format!("label=clade.instance={instance}"),
            ])
            .output();
        if !status.is_ok_and(|out| out.status.success() && out.stdout.is_empty()) {
            let path = scratch.keep();
            panic!(
                "unconfirmed verifier cleanup; retained {:?} instance={instance}",
                path.file_name()
            );
        }
    }
    let result = result.unwrap();
    assert_eq!(result.reason, Reason::Pass);
    let raw = std::fs::read(
        ledger_dir
            .path()
            .join(format!("test-{}.log", result.log_ref)),
    )
    .unwrap();
    clade_engine::project::processor::LogHeader::validate(&raw, &result, suite.limits.log_bytes)
        .unwrap();
    let header: Value = serde_json::from_slice(raw.split(|&b| b == 10).next().unwrap()).unwrap();
    println!(
        "PASS independent role={:?} elapsed_ms={} cpu_usec={} memory_peak={} scratch_bytes={} sampled_max={} pids_peak={} T={}",
        result.processor.role,
        result.ended - result.started,
        header["cpu_usec"],
        header["memory_peak"],
        header["scratch_bytes"],
        header["scratch_sampled_max_bytes"],
        header["pids_peak"],
        tree.value.as_str()
    );
    assert!(clade_engine::project::processor::LogHeader::validate(b"x", &result, 65536).is_err());
    assert!(result.verifies(&ticket, plan.toolchain.processors.as_ref().unwrap()));
    assert_eq!(
        runtime.block_on(verifier.verify(
            &repo,
            tempfile::tempdir().unwrap().path(),
            &endpoint,
            key.as_bytes(),
            || true
        )),
        Err("already_reserved")
    );
    assert_eq!(result.processor.role, Role::Verify);
    assert_eq!(result.input_manifest_digest, r.get::<_, &str>(2));
    let status = clean_command("docker")
        .args([
            "--host",
            &endpoint,
            "ps",
            "-aq",
            "--no-trunc",
            "--filter",
            &format!("id={}", header["container"].as_str().unwrap()),
        ])
        .output()
        .unwrap();
    assert!(status.status.success() && status.stdout.is_empty());
    let evidence = json!({"observation":result,"processor_log_hex":clade_engine::project::candidate::hex(&raw)});
    std::fs::write(
        cache.path().join("observed.json"),
        serde_json::to_vec(&evidence).unwrap(),
    )
    .unwrap();
    for fault in ["missing", "self"] {
        std::fs::write(cache.path().join("fault"), fault).unwrap();
        publish("check", Some("invalid_provenance"));
    }
    std::fs::write(cache.path().join("fault"), "ok").unwrap();
    let accepted = publish("check", None);
    let archive = lab.invoke_command(
        controller(),
        &["baseline", "-"],
        Some(json!({"op":"verify_all"})),
        None,
    );
    assert_eq!(archive["sealed"], 1);
    assert_eq!(
        accepted["record"]["body"]["results"][0]["log_sha256"],
        result.log_sha256
    );
    drop(checker.stdin.take());
    assert!(checker.wait().unwrap().success());
    println!(
        "PASS independent H={} manifest={}",
        head.value.as_str(),
        result.input_manifest_digest
    );
}
