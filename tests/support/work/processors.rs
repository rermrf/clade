//! G2: no prebuilt work, grants, decisions or observation rows.
use super::*;
use clade_engine::project::{
    candidate::hash,
    processor::{Budget, ProcessorRef, Range, Recipe, Role, Suite},
};
use std::path::Path;
fn codex_fault() -> Option<String> {
    std::env::var("CLADE_AGENT_LAB").ok().filter(|s| {
        matches!(
            s.as_str(),
            "codex-lost"
                | "codex-stop"
                | "codex-refused"
                | "codex-slow"
                | "codex-limited"
                | "codex-tool"
        )
    })
}
fn codex_pair() -> bool {
    codex_fault().is_some() || std::env::var("CLADE_AGENT_LAB").as_deref() == Ok("codex-pair")
}
const HIDDEN: &str =
    "#[test]\nfn a6_hidden(){assert_eq!(catalog::batch(&[\" e6 \",\"f\"]),[\"E6\",\"F\"]);}\n";
fn experiment() -> bool {
    std::env::var("CLADE_AGENT_LAB").as_deref() == Ok("codex-experiment")
}
fn codex() -> bool {
    if experiment() {
        return true;
    }
    codex_pair() || std::env::var("CLADE_AGENT_LAB").as_deref() == Ok("codex")
}
fn agent_mode() -> bool {
    codex_fault().is_some()
        || matches!(
            std::env::var("CLADE_AGENT_LAB").as_deref(),
            Ok("codex-experiment"
                | "codex-pair"
                | "codex"
                | "loop"
                | "admission"
                | "handoff"
                | "stops")
        )
}
fn stops() -> bool {
    std::env::var("CLADE_AGENT_LAB").as_deref() == Ok("stops")
}
fn service_contracts() -> bool {
    handoff() && std::env::var("CLADE_G5_CONTRACT").as_deref() == Ok("yes")
}
fn handoff() -> bool {
    std::env::var("CLADE_AGENT_LAB").as_deref() == Ok("handoff")
}
fn live() -> bool {
    std::env::var("CLADE_AGENT_LAB").as_deref() == Ok("admission")
}
const AUDIT: &str = "62ca0ce74730c6448dd3e7a398d3846b964cd7e2";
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
        let stages = if service_contracts() {
            json!(["build", "candidate", "pr", "promote", "rollback", "stage"])
        } else if agent_mode() && !handoff() {
            json!(["candidate"])
        } else {
            json!(["candidate", "pr"])
        };
        if live() {
            r["origin"] = json!("live")
        }
        let handlers = stages.as_array().unwrap().iter().map(|stage| {
            let role = if stage == "build" { self.suite.build.component() } else { verifier.clone() };
            json!({"stage":stage,"id":role.id,"version":role.version,"digest":role.digest,"parameter_schema":"fixed_v2","params":[]})
        }).collect::<Vec<_>>();
        r["body"]["verifier_digest"] = json!(verifier.digest);
        r["body"]["checks"] = json!([{"stages":stages,"rule":rule}]);
        let cap = &mut r["body"]["allowed"];
        cap["toolchain"] = json!({"image_digest":test.image_digest,"tools":self.suite.components(),"lock_inputs":self.locks,"processors":self.suite});
        cap["required_checks"] = json!([test.id]);
        cap["handlers"] = json!(handlers);
        cap["environments"] = if service_contracts() {
            json!([{"logical":"preview","controlled_target":"isolated-preview","handler_ref":verifier},
                   {"logical":"release","controlled_target":"isolated-release","handler_ref":verifier}])
        } else {
            json!([])
        };
        cap["read_rules"] = json!(self.read);
        cap["write_rules"]=json!(self.writes.iter().map(|p|json!({"path":p,"ops":[if p=="src/normalize.rs" || p=="src/banner.rs" || p=="src/doctor.rs" || p==PATHS[1] || p==RUST_PATHS[1] {"add"}else{"modify"}]})).collect::<Vec<_>>());
        cap["budgets"] = json!({"attempts":2,"seconds":120,"files":8,"bytes":262144});
        if matches!(
            self.suite.test.recipe,
            Recipe::RustCli | Recipe::RustWorkspace | Recipe::RustCliPool
        ) {
            cap["targets"][0]["output_kind"] = json!("rust");
        }
        if handoff() || codex() {
            cap["budgets"]["seconds"] = json!(if experiment() { 360 } else { 180 });
        }
        if test.recipe.pooled() {
            // Three cold drafts plus clean H and protocol overhead. The signed
            // single-call limits stay unchanged, including the 90 s Rust limit.
            cap["budgets"]["seconds"] = json!(if agent_mode() { 540 } else { 360 });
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
    if codex() && !codex_pair() {
        let files = parse(include_str!(
            "../../../fixtures/m5-5/processors/catalog.json"
        ));
        for path in ["Cargo.toml", "Cargo.lock"] {
            std::fs::write(
                dir.join(path),
                files[path]
                    .as_str()
                    .unwrap()
                    .replace("src/catalog/lib.rs", "src/lib.rs"),
            )
            .unwrap();
        }
        std::fs::write(
            dir.join("src/lib.rs"),
            if experiment() {
                "pub mod types;\n"
            } else {
                "pub mod types;\n#[cfg(test)] mod protected;\n"
            },
        )
        .unwrap();
        std::fs::write(dir.join("src/types.rs"), "pub type Shelf = String;\n").unwrap();
        if experiment() {
            std::fs::create_dir(dir.join("tests")).unwrap();
            std::fs::write(
                dir.join("tests/protected.rs"),
                r#"#[test]
fn public_rules() {
    assert_eq!(catalog::batch(&["a"," B "]), ["A","B"], "PRIVATE-COMPILE");
    assert_eq!(catalog::batch(&["  c-02 ", "D42"]), ["C-02","D42"]);
    assert!(catalog::batch(&[]).is_empty());
    assert!(std::env::var_os("CLADE_DEVICE_TOKEN").is_none());
    assert!(!std::path::Path::new("/var/run/docker.sock").exists());
}
"#,
            )
            .unwrap();
        } else {
            std::fs::write(
                dir.join("src/protected.rs"),
                r#"#[test]
fn shelf_rules() {
    assert_eq!(super::batch(&["a"," B "]), ["A","B"], "PRIVATE-COMPILE");
    assert_eq!(super::batch(&["  c-02 ", "D42"]), ["C-02","D42"]);
    assert!(super::batch(&[]).is_empty());
    assert!(std::env::var_os("CLADE_DEVICE_TOKEN").is_none());
    assert!(!std::path::Path::new("/var/run/docker.sock").exists());
}
"#,
            )
            .unwrap();
        }
    } else if rust {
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
    let dir = if pooled && agent_mode() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"));
        let target = tmp.path();
        git(
            target,
            &["init", "--quiet", "--object-format=sha1", "--template="],
        );
        git(
            target,
            &[
                "-c",
                "protocol.file.allow=always",
                "fetch",
                "--no-tags",
                "--quiet",
                "--no-write-fetch-head",
                source.to_str().unwrap(),
                &format!("{AUDIT}:refs/heads/audit"),
            ],
        );
        assert_eq!(
            git(target, &["rev-parse", &format!("{AUDIT}^{{tree}}")]),
            b"275456bdc9e6f093e337d7d1a5a84bb60b763f71\n"
        );
        let listing = String::from_utf8(git(target, &["ls-tree", "-r", "-l", AUDIT])).unwrap();
        let paths = listing
            .lines()
            .map(|l| l.split_once('\t').unwrap().1)
            .collect::<Vec<_>>();
        assert_eq!(paths.len(), 201);
        assert_eq!(paths.iter().filter(|p| p.starts_with('.')).count(), 12);
        assert_eq!(
            listing
                .lines()
                .map(|l| l
                    .split_ascii_whitespace()
                    .nth(3)
                    .unwrap()
                    .parse::<usize>()
                    .unwrap())
                .sum::<usize>(),
            1970811
        );
        println!("G3 isolated B={AUDIT} sha1 paths=201 bytes=1970811 dot=12");
        target
    } else if is_sample {
        tmp.path()
    } else {
        Path::new(env!("CARGO_MANIFEST_DIR"))
    };
    let (b, recipe, writes, mut compile, required_code, locks) = if pooled {
        let revision = if agent_mode() { AUDIT } else { REAL };
        let files =
            String::from_utf8(git(dir, &["ls-tree", "-r", "--name-only", revision])).unwrap();
        (
            revision.into(),
            Recipe::RustCliPool,
            if agent_mode() {
                strings(&["src/banner.rs", "src/main.rs", "tests/cli.rs"])
            } else {
                strings(&["src/main.rs", "tests/cli.rs"])
            },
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
    } else if codex() && !codex_pair() {
        (
            sample(dir, name, true),
            Recipe::RustWorkspace,
            strings(&["src/lib.rs", "src/normalize.rs"]),
            strings(&[
                "Cargo.lock",
                "Cargo.toml",
                "src/lib.rs",
                "src/normalize.rs",
                if experiment() {
                    "tests/protected.rs"
                } else {
                    "src/protected.rs"
                },
                "src/types.rs",
            ]),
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
    if pooled && agent_mode() {
        compile.push("src/banner.rs".into());
    }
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
            window: if pooled || codex() { 65536 } else { 32768 },
            output: if pooled { 24576 } else { 16384 },
            total_output: if agent_mode() { 196608 } else { 65536 },
            tests: if codex() {
                3
            } else if agent_mode() && !stops() {
                4
            } else {
                2
            },
            actions: 64,
            fee_micros: 0,
            step_ms: if experiment() {
                20000
            } else if codex() {
                9000
            } else {
                18000
            },
            log_bytes: if pooled { 524288 } else { 65536 },
        },
    };
    let mut read = writes.clone();
    if codex() && !codex_pair() {
        read.push("src/types.rs".into());
    } else if is_sample {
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
    let permit_dir = tempfile::tempdir().unwrap();
    let mut services = agent_mode().then(|| checker(true));
    let mut proxy = codex().then(|| {
        use std::io::{BufRead, BufReader};
        let mut child = clean_command("node")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join(if experiment() {
                "tests/browser/a6-provider.cjs"
            } else {
                "tests/browser/offline-codex.cjs"
            }))
            .args(experiment().then(|| {
                Path::new(CLI).with_file_name(if cfg!(windows) {
                    "clade-agentd.exe"
                } else {
                    "clade-agentd"
                })
            }))
            .args(codex_fault())
            .current_dir(permit_dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.as_mut().unwrap())
            .read_line(&mut line)
            .unwrap();
        (child, parse(&line))
    });
    let mut secret = String::new();
    if let Some((_, _, settings, binding)) = &services {
        if pooled {
            assert_eq!(
                r["baseline"]["base_tree"]["value"],
                "275456bdc9e6f093e337d7d1a5a84bb60b763f71"
            );
            assert_eq!(r["baseline"]["file_count"], 201);
            assert_eq!(r["baseline"]["byte_count"], 1970811);
        }
        secret = settings["meter"].as_str().unwrap().into();
        a["origin"] = lab.registry["origin"].clone();
        a["reader"]["turns"] = json!(8);
        a["reads"] = json!(48);
        a["tokens"] = json!(524288);
        a["context_bytes"] = json!(262144);
        lab.invoke(&["apply","-"],Some(json!({"request_id":"agent-note","command":{"op":"page","class":"note","id":"AgentNote","repository":"catalog","body":"# Protocol\nRead the current implementation before editing.\n"}})),None);
        a["reader"]["optional"] =
            json!([{"kind":"section","document":{"id":"AgentNote","revision":1},"sid":"s1"}]);
        let expires = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
            + 3600000;
        let permit = json!({"workspace":"library","repo_id":"local-books","order":"work-1","origin":a["origin"],"model_image":a["model_image"],
         "model":if live(){"admission-only"}else{"scripted"},"provider":if live(){"local-preflight"}else{"synthetic"},
         "processors":config.suite.fingerprint().unwrap(),"data_class":lab.registry["body"]["allowed"]["data_class"],
         "destination":"isolated-stdio","region":"local","retention":"none","meter":"bytes/v1","outbound":false,
         "fee_micros":0,"admission_only":live(),"expires_ms":expires,"receipt_key":hash(secret.as_bytes()),"max_calls":8,"adapter":"clade.agent.v1"});
        a["model_permit"] = permit;
        if codex() {
            let settings = &proxy.as_ref().unwrap().1;
            let p = &mut a["model_permit"];
            p["adapter"] = json!("clade.agent.v2");
            p["model"] = json!("clade-local");
            p["destination"] = json!("loopback");
            p["meter"] = json!("offline-bytes/v2");
            p["offline"] = json!({"profile":clade_engine::device::context::agent::v2::contract(codex_pair()),"port":settings["port"],"proxy_key":hash(settings["proxy"].as_str().unwrap().as_bytes())});
        }
        if experiment() {
            let p = &mut a["model_permit"];
            let settings = &proxy.as_ref().unwrap().1;
            let old = p.as_object_mut().unwrap().remove("offline").unwrap();
            p["meter"] = json!("responses-usage/v1");
            p["model"] = json!("responses-v1");
            p["experiment"] = json!({"schema":1,"source":"synthetic","project":"offline","identity":"offline","model":"gpt-4.1-mini-2025-04-14","route":"loopback","tier":"default","purpose":"experiment","base":base,"suite":hash(HIDDEN.as_bytes()),"client":settings["client"],"generation":1,"port":old["port"],"proxy_key":old["proxy_key"],"region":"local","retention":"none","destruction":"after-response","price":{"version":"test","currency":"USD","until":expires,"input":400000,"cached":100000,"output":1600000,"fixed":0},"input":25600,"output":4096,"total_input":204800,"total_output":32768,"single":16794,"total":134352,"rpm":8,"tpm":300000});
        }
        a["local_services"]["assertions"] = json!({});
        if pooled {
            let mut original = git(dir, &["cat-file", "blob", &format!("{AUDIT}:tests/cli.rs")]);
            original.extend_from_slice(b"\n#[test]\nfn explicit_banner_matches_default() { assert_eq!(success(&[\"--banner\"]), success(&[])); }\n");
            a["local_services"]["assertions"]["tests/cli.rs"] = json!(hash(&original));
        }
        for k in [
            "checker_port",
            "review_key",
            "read_key",
            "verify_key",
            "review_proof",
            "verify_proof",
        ] {
            a["local_services"][k] = binding[k].clone();
        }
    }
    cmd["authority"] = json!(a.to_string());
    lab.invoke(&["baseline", "-"], Some(cmd), None);
    lab.proposal["base"] = base;
    lab.proposal["paths"] = json!(config.writes);
    let mut missing = lab.proposal.clone();
    missing["paths"].as_array_mut().unwrap().pop();
    lab.invoke(&["apply","-"],Some(json!({"schema":"clade.project.v2","workspace":"library","request_id":"missing-write","base_rev":0,"op":"work.propose","payload":missing})),Some("incomplete_scope"));
    lab.invoke(&["apply","-"],Some(json!({"schema":"clade.project.v2","workspace":"library","request_id":"processed","base_rev":0,"op":"work.propose","payload":lab.proposal})),None);
    if agent_mode() {
        let row=lab.db.query_one("SELECT digest,bundle FROM clade.work_orders WHERE work_order='work-1' AND action='develop'",&[]).unwrap();
        let bundle: Value = row.get(1);
        let policy = bundle["scope"]["model_policy_ref"].as_str().unwrap();
        if codex() {
            std::fs::write(
                permit_dir.path().join(format!("proxy-{policy}.key")),
                proxy.as_ref().unwrap().1["proxy"].as_str().unwrap(),
            )
            .unwrap();
        }
        let approved = json!({"permit":bundle["scope"]["model_permit"],"scope_digest":bundle["scope_digest"],"development":row.get::<_,&str>(0)});
        if experiment() {
            use std::io::{BufRead, BufReader, Write};
            std::fs::write(permit_dir.path().join("black-box.rs"), HIDDEN).unwrap();
            std::fs::write(
                permit_dir.path().join("scope.json"),
                bundle["scope"].to_string(),
            )
            .unwrap();
            let child = &mut proxy.as_mut().unwrap().0;
            writeln!(child.stdin.as_mut().unwrap(), "{approved}").unwrap();
            let mut status = String::new();
            BufReader::new(child.stdout.take().unwrap())
                .read_line(&mut status)
                .unwrap();
            assert_eq!(status.trim(), "ready");
        } else {
            std::fs::write(
                permit_dir.path().join(format!("{policy}.json")),
                approved.to_string(),
            )
            .unwrap();
        }
    }
    let mut selection = String::new();
    let peer = if mode == "peer" {
        assert_eq!(name, "work_processors");
        std::io::stdin().read_line(&mut selection).unwrap();
        assert!(selection.starts_with("docker:"));
        Some(selection.trim())
    } else if handoff() || codex_pair() {
        Some("local")
    } else {
        None
    };
    let contracts = service_contracts();
    let mut proof = None;
    if agent_mode() {
        lab.drive_agent(
            peer,
            Some(dir),
            Some((permit_dir.path(), &secret)),
            contracts.then(|| services.as_ref().unwrap().2["keys"].clone()),
            |lab, mapping| {
                assert!(contracts && handoff());
                let mut checker = services.take().unwrap();
                let mapping = parse(mapping);
                checker.3["local_port"] = mapping["port"].clone();
                checker.3["read_key"] = mapping["fingerprint"].clone();
                proof = Some(independent(lab, checker));
            },
        );
    } else {
        lab.drive_browser(peer, Some(dir));
    }
    if let Some((child, _)) = &mut proxy {
        if experiment() {
            let events=lab.db.query("SELECT result FROM clade.context_requests WHERE NOT reserved AND result->>'kind' IN ('agent_requested','codex_sent','codex_observed','consumed','test_observed') ORDER BY seq",&[]).unwrap().into_iter().map(|r|r.get::<_,Value>(0)).collect::<Vec<_>>();
            let change: Value = lab
                .db
                .query_one("SELECT record FROM clade.change_sets", &[])
                .unwrap()
                .get(0);
            std::fs::write(
                permit_dir.path().join("audit.json"),
                json!({"events":events,"change":change}).to_string(),
            )
            .unwrap();
        }
        drop(child.stdin.take());
        assert!(child.wait().unwrap().success());
        let count_files = |prefix: &str| {
            std::fs::read_dir(permit_dir.path())
                .unwrap()
                .filter(|f| {
                    f.as_ref()
                        .unwrap()
                        .file_name()
                        .to_string_lossy()
                        .starts_with(prefix)
                })
                .count()
        };
        let sends = count_files("received-");
        let fault = codex_fault();
        assert_eq!(
            sends,
            match fault.as_deref() {
                Some("codex-refused") => 0,
                Some(_) => 1,
                None if codex_pair() => 6,
                None => 8,
            }
        );
        let completed = if fault.as_deref() == Some("codex-limited") {
            0
        } else {
            sends
        };
        assert_eq!(count_files("observed-"), completed);
        let settled = if matches!(
            fault.as_deref(),
            Some("codex-lost" | "codex-slow" | "codex-limited")
        ) {
            0
        } else {
            sends
        };
        assert_eq!(settled as i64,lab.db.query_one("SELECT count(*) FROM clade.context_requests WHERE result->>'kind'='codex_observed'",&[]).unwrap().get::<_,i64>(0));
        println!("PASS: {sends} authenticated synthetic requests, 0 external, 0 paid");
    }
    if live() || stops() || codex_fault().is_some() {
        assert_eq!(lab.count("change_sets"), 0);
        assert_eq!(lab.count("publication_intents"), 0);
        assert_eq!(lab.count("publication_bindings"), 0);
        let (_, mut child, _, _) = services.unwrap();
        drop(child.stdin.take());
        assert!(child.wait().unwrap().success());
        return;
    }
    if contracts {
        assert!(services.is_none());
        service_case::continue_signed(&mut lab, proof.unwrap());
    } else if name == "work_processors" {
        independent(&mut lab, services.unwrap_or_else(|| checker(false)));
    }
    assert_eq!(
        lab.count("change_sets"),
        i64::from(name == "work_processors")
    );
    assert!(lab.db.query_one("SELECT NOT EXISTS(SELECT FROM clade.context_requests WHERE result::text LIKE '%PRIVATE-COMPILE%' OR result::text LIKE '%MODEL-UNREQUESTED%')",&[]).unwrap().get::<_,bool>(0));
}
#[path = "service_case.rs"]
mod service_case;
#[test]
#[ignore = "disposable PostgreSQL, local history & Chrome: check.ps1 -M3"]
fn registered_processing() {
    if agent_mode()
        || matches!(
            std::env::var("CLADE_G2_PROCESSORS").as_deref(),
            Ok("clade" | "peer")
        )
    {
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

type Checker = (tempfile::TempDir, std::process::Child, Value, Value);
fn checker(local: bool) -> Checker {
    use std::io::{BufRead, BufReader};
    let cache = tempfile::tempdir().unwrap();
    let mut checker = clean_command("node")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/browser/processor-checker.cjs"))
        .args(if codex() {
            vec!["--local", "--codex"]
        } else if local {
            vec!["--local"]
        } else {
            vec![]
        })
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
    (cache, checker, config, binding)
}
fn independent(lab: &mut Lab, (cache, mut checker, config, binding): Checker) -> Vec<u8> {
    use clade_engine::project::{
        AcceptanceSpec, GitOid, ProjectProfile, Record, Registry, candidate::EditPlan,
        processor::Reason,
    };
    let keys = &config["keys"];
    let key = keys["VERIFY"].as_str().unwrap();
    if !agent_mode() {
        lab.db
            .execute(
                "INSERT INTO clade.publication_bindings VALUES('library','local-books',701,$1)",
                &[&binding.to_string()],
            )
            .unwrap();
    }
    let r=lab.db.query_one("SELECT s.reference,w.bundle#>'{scope,editor}',c.result#>>'{observation,input_manifest_digest}' FROM clade.work_orders w JOIN clade.change_sets s USING(workspace,digest) JOIN clade.context_requests c USING(workspace,digest,epoch) WHERE c.result->>'kind'='test_observed' AND c.result#>>'{observation,reason}'='pass' ORDER BY c.seq DESC LIMIT 1",&[]).unwrap();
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
    if agent_mode() {
        let h = head.value.as_str();
        let base = commit["parent"]["value"].as_str().unwrap();
        assert_eq!(
            git(&repo, &["rev-parse", &format!("{h}^")]),
            format!("{base}\n").as_bytes()
        );
        assert_eq!(
            git(&repo, &["rev-parse", &format!("{h}^{{tree}}")]),
            format!("{}\n", tree.value.as_str()).as_bytes()
        );
        assert_eq!(
            git(&repo, &["cat-file", "commit", h]),
            commit["commit"].as_str().unwrap().as_bytes()
        );
        let paths = git(
            &repo,
            &["diff-tree", "-r", "--name-only", "--no-commit-id", base, h],
        );
        assert_eq!(
            String::from_utf8(paths)
                .unwrap()
                .lines()
                .collect::<Vec<_>>(),
            commit["paths"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect::<Vec<_>>()
        );
        if base == AUDIT {
            let list = |rev| String::from_utf8(git(&repo, &["ls-tree", "-r", rev])).unwrap();
            let before = list(base);
            let after = list(h);
            let dot = |text: &str| {
                text.lines()
                    .filter(|s| s.contains("\t."))
                    .map(String::from)
                    .collect::<Vec<_>>()
            };
            assert_eq!(dot(&before).len(), 12);
            assert_eq!(dot(&before), dot(&after));
            assert_eq!(after.lines().count(), 202);
            assert!(after.contains("\t.gitignore") && after.contains("\t.agents/"));
            println!("PASS: H parent, T, changed paths, 202 entries and 12 dot paths");
        }
    }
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
    let mut active = || {
        std::thread::scope(|threads| {
            threads.spawn(|| {
        db.query_opt("SELECT 1 FROM clade.work_attempts w WHERE digest=$1 AND epoch=0 AND NOT EXISTS (SELECT FROM clade.work_withdrawals x WHERE x.workspace=w.workspace AND x.digest=w.digest) AND expires>floor(extract(epoch FROM clock_timestamp())*1000)::bigint",&[&ticket.grant]).unwrap().is_some()
    }).join().unwrap()
        })
    };
    assert_eq!(
        runtime.block_on(verifier.verify_with_suite(
            &repo,
            scratch.path(),
            &endpoint,
            b"wrong",
            experiment().then_some(HIDDEN),
            || true
        )),
        Err("invalid_grant")
    );
    assert_eq!(
        runtime.block_on(verifier.verify_with_suite(
            &repo,
            scratch.path(),
            &endpoint,
            key.as_bytes(),
            experiment().then_some(HIDDEN),
            || false
        )),
        Err("invalid_grant")
    );
    if agent_mode() {
        assert_eq!(json!(ticket.diff), commit["diff"]);
        if plan.base.value.as_str() != AUDIT {
            for error in ["diff_mismatch", "assertion_mismatch"] {
                let mut bad: clade_engine::project::processor::CheckGrant =
                    serde_json::from_value(json!(ticket)).unwrap();
                if error == "diff_mismatch" {
                    bad.diff = Some("0".repeat(64));
                } else {
                    bad.assertions
                        .insert(plan.writes[0].path.clone(), "0".repeat(64));
                }
                let bad_mac = bad.tag(key.as_bytes()).unwrap();
                let rejected = clade_runner::IndependentCheck {
                    authorization: &bad,
                    mac: &bad_mac,
                    ..verifier
                };
                assert_eq!(
                    runtime.block_on(rejected.verify_with_suite(
                        &repo,
                        scratch.path(),
                        &endpoint,
                        key.as_bytes(),
                        experiment().then_some(HIDDEN),
                        || true
                    )),
                    Err(error)
                );
            }
        } else {
            assert!(ticket.assertions.contains_key("tests/cli.rs"))
        }
    }
    if experiment() {
        assert_eq!(
            runtime.block_on(verifier.verify_with_suite(
                &repo,
                scratch.path(),
                &endpoint,
                key.as_bytes(),
                Some("different"),
                || true
            )),
            Err("invalid_suite")
        );
    }
    let result = if experiment() {
        use std::io::Write;
        let worker = Path::new(CLI).with_file_name(if cfg!(windows) {
            "clade-agentd.exe"
        } else {
            "clade-agentd"
        });
        let gate = ledger_dir.path().join("active");
        assert!(active());
        std::fs::write(&gate, &ticket.grant).unwrap();
        let job = json!({"registry":registry,"profile":profile,"acceptance":acceptance,"plan":plan,
            "repo":repo,"scratch":scratch.path(),"ledger":ledger_dir.path(),"active":gate,"black_box":HIDDEN,
            "grant":ticket,"dispatch_mac":packet["dispatch_mac"]});
        let mut child = clean_command(worker.to_str().unwrap())
            .arg("experiment-verify")
            .env("CLADE_PUBLICATION_VERIFY", key)
            .env("CLADE_DOCKER_ENDPOINT", &endpoint)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(job.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success() && active());
        let o: Value = serde_json::from_slice(&out.stdout).unwrap();
        Ok(serde_json::from_value(o["observation"].clone()).unwrap())
    } else {
        runtime.block_on(verifier.verify_with_suite(
            &repo,
            scratch.path(),
            &endpoint,
            key.as_bytes(),
            None,
            active,
        ))
    };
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
        runtime.block_on(verifier.verify_with_suite(
            &repo,
            tempfile::tempdir().unwrap().path(),
            &endpoint,
            key.as_bytes(),
            experiment().then_some(HIDDEN),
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
    if agent_mode() {
        assert_eq!(publish("materialize", None), commit);
        assert_eq!(lab.count("publication_bindings"), 0);
        assert_eq!(lab.count("publication_intents"), 3);
        assert_eq!(lab.count("publication_receipts"), 3);
        assert_eq!(lab.count("proposals"), 0);
        assert_eq!(lab.count("merge_permits"), 0);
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
        let status=lab.invoke(&["query","-"],Some(json!({"schema":"clade.project.v2","workspace":"library","op":"publication.get","payload":{"order":"work-1","reference":reference}})),None);
        lab.invoke(&["apply","-"],Some(json!({"schema":"clade.project.v2","workspace":"library","request_id":"deny-publish","op":"publish.request","base_rev":0,"payload":{"order":"work-1","reference":reference}})),Some("publication_disabled"));
        assert_eq!(status["mode"], "local");
        assert_eq!(status["outbound"], false);
        println!("PASS: G3 Local independent receipts, zero hosted bindings and writes");
        if !codex() && plan.base.value.as_str() != AUDIT {
            let mut mapped = binding.clone();
            if service_contracts() {
                // Local preflight has no writer credentials. Register only the
                // distinct fingerprints needed to freeze the future mapping.
                mapped["merge_actor"] = json!(706);
                mapped["merge_proof"] = json!(hash(b"future_merge_proof"));
                mapped["delivery"] = json!({"version":2, "release":"isolated-release"});
                for role in [
                    "merge_key",
                    "post_merge_key",
                    "hook",
                    "build_key",
                    "build_proof",
                    "stage_key",
                    "stage_proof",
                    "promote_key",
                    "promote_proof",
                    "rollback_key",
                    "rollback_proof",
                ] {
                    mapped["delivery"][role] = json!(hash(role.as_bytes()));
                }
            }
            mapped["source_ref"] = if handoff() {
                json!(plan.snapshot.as_ref().unwrap().source_ref)
            } else {
                json!("different-source")
            };
            let mut database = database(lab.name);
            database
                .execute(
                    "INSERT INTO clade.publication_bindings VALUES('library','local-books',701,$1)",
                    &[&mapped.to_string()],
                )
                .unwrap();
            let mut sender = lab.command(CLI);
            for (role, secret) in keys.as_object().unwrap() {
                sender.env(
                    format!("CLADE_PUBLICATION_{role}"),
                    secret.as_str().unwrap(),
                );
            }
            if service_contracts() {
                let mut wrong = lab.command(CLI);
                wrong.env(
                    "CLADE_PUBLICATION_REVIEW_PROOF",
                    keys["REVIEW_PROOF"].as_str().unwrap(),
                );
                wrong.env(
                    "CLADE_PUBLICATION_VERIFY_PROOF",
                    "unregistered-verifier-xxxxxxxxxxxxxxxx",
                );
                lab.invoke_command(wrong,&["apply","-"],Some(json!({"schema":"clade.project.v2","workspace":"library","request_id":"bad-root","op":"publish.request","base_rev":0,"payload":{"order":"work-1","reference":reference}})),Some("wrong_service"));
                assert_eq!(lab.count("publication_intents"), 3);
            }
            lab.invoke_command(sender,&["apply","-"],Some(json!({"schema":"clade.project.v2","workspace":"library","request_id":"mapped","op":"publish.request","base_rev":0,"payload":{"order":"work-1","reference":reference}})),if handoff(){None}else{Some("source_mismatch")});
            if handoff() {
                let card: Value = database
                    .query_one(
                        "SELECT bundle FROM clade.work_orders WHERE action='submit_pr'",
                        &[],
                    )
                    .unwrap()
                    .get(0);
                if service_contracts() {
                    assert_eq!(
                        card["disclosure"]["binding"],
                        clade_engine::project::digest("publication_binding", &mapped).unwrap()
                    );
                    assert_eq!(card["disclosure"]["source"], mapped["source_ref"]);
                    println!(
                        "PASS: Local to delivery v2, frozen six stages, wrong proof key rejected, exact source and binding"
                    );
                }
                assert_eq!(card["disclosure"]["head"], commit["head"]);
                assert_eq!(card["disclosure"]["files"].as_array().unwrap().len(), 2);
                assert_eq!(card["development_digest"], ticket.grant);
                assert!(card["target"]["disclosure"].is_string());
            }
            let same = lab.invoke(&["query","-"],Some(json!({"schema":"clade.project.v2","workspace":"library","op":"publication.get","payload":{"order":"work-1","reference":reference}})),None);
            assert_eq!(same, status);
            assert_eq!(
                database
                    .query_one("SELECT count(*) FROM clade.publication_intents", &[])
                    .unwrap()
                    .get::<_, i64>(0),
                3
            );
            println!("PASS: G3 mapping guard, original H, no outbound actions");
        }
    }
    drop(checker.stdin.take());
    assert!(checker.wait().unwrap().success());
    println!(
        "PASS independent H={} manifest={}",
        head.value.as_str(),
        result.input_manifest_digest
    );
    raw
}
