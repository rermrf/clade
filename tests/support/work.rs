//! M5.5.3. Only external administrator inputs go through SQL. Never insert a
//! review, grant, effective pointer or approval in these fixtures.
use super::{database, db, isolated};
use postgres::Client;
use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};

#[path = "work/candidate.rs"]
mod candidate;
#[path = "work/context.rs"]
mod context;
#[path = "work/native.rs"]
mod native;
#[path = "work/processors.rs"]
mod processors;
#[path = "work/publication.rs"]
mod publication;

const CLI: &str = env!("CARGO_BIN_EXE_clade");
const AUTH: &str = include_str!("../../fixtures/m5-5/authority.json");
const SCHEMA: &str = "clade.project.v1";
const PATHS: [&str; 2] = ["src/catalog/search.go", "src/catalog/test.go"];
fn parse(raw: &str) -> Value {
    serde_json::from_str(raw).unwrap()
}

struct Lab {
    name: &'static str,
    db: Client,
    registry: Value,
    proposal: Value,
}
impl Lab {
    fn new(name: &'static str) -> Self {
        Self::configured(name, None)
    }
    fn configured(name: &'static str, config: Option<&processors::Config>) -> Self {
        assert!(
            name.starts_with("work_") && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        );
        db().batch_execute(&format!("CREATE DATABASE {name}"))
            .unwrap();
        let mut vector =
            parse(include_str!("../../fixtures/m5-5/contracts/vectors.json"))["vectors"][2].take();
        let mut registry = vector["registry"].take();
        let ops = if name == "work_ship" {
            json!(["add", "modify"])
        } else {
            json!(["add"])
        };
        let extra = json!({"path":PATHS[1],"ops":ops});
        registry["body"]["allowed"]["write_rules"]
            .as_array_mut()
            .unwrap()
            .push(extra.clone());
        if matches!(
            name,
            "work_editor"
                | "work_native"
                | "work_wide"
                | "work_frozen"
                | "work_missing"
                | "work_publish"
                | "work_ship"
                | "work_permits"
                | "work_renew"
                | "work_reconcile"
                | "work_elapsed"
        ) {
            candidate::configure(&mut registry["body"]["allowed"]);
        }
        if matches!(
            name,
            "work_native"
                | "work_wide"
                | "work_frozen"
                | "work_missing"
                | "work_publish"
                | "work_ship"
                | "work_permits"
                | "work_renew"
                | "work_reconcile"
                | "work_elapsed"
        ) {
            publication::configure(&mut registry, &mut vector);
            if name == "work_ship" {
                publication::shipping(&mut registry, &mut vector);
            }
        }
        if let Some(config) = config {
            config.registry(&mut registry, &mut vector);
        }
        let mut lab = Self {
            name,
            db: database(name),
            registry,
            proposal: Value::Null,
        };
        assert_eq!(lab.invoke(&["migrate"], None, None)["storage_version"], 14);
        for doc in [
            include_str!("../../fixtures/m5-5/idea.json"),
            include_str!("../../fixtures/m5-5/design.json"),
        ] {
            let mut msg = parse(doc);
            if let Some(cfg) = config
                && msg["op"] == "design"
            {
                msg["payload"]["draft"]["paths"] = json!(cfg.design);
            }
            assert_eq!(
                lab.invoke(&["apply", "-"], Some(msg), None)["status"],
                "draft"
            );
        }
        lab.invoke(&["apply","-"],Some(json!({"request_id":"guide","command":{"op":"page","class":"note","id":"Guide","repository":"catalog","body":"# 规范\n不要记录搜索内容。"}})),None);
        lab.register();
        let current = lab.query("registry.current", json!({"repo_id":"local-books"}));
        let mut profile = vector["profile"]["body"].take();
        profile["write_rules"].as_array_mut().unwrap().push(extra);
        if matches!(
            name,
            "work_editor"
                | "work_native"
                | "work_wide"
                | "work_frozen"
                | "work_missing"
                | "work_publish"
                | "work_ship"
                | "work_permits"
                | "work_renew"
                | "work_reconcile"
                | "work_elapsed"
        ) {
            candidate::configure(&mut profile);
        }
        if config.is_some() {
            profile = lab.registry["body"]["allowed"].clone();
        }
        profile["policy_ref"] = current["reference"].clone();
        let profile = lab.contract("profile", profile);
        let mut acceptance = vector["acceptance"]["body"].take();
        if config.is_some() {
            acceptance["design"] = lab
                .query("show", json!({"document":acceptance["design"]["doc"]}))["revision_ref"]
                .clone();
        }
        acceptance["profile"] = profile.clone();
        let spec = lab.contract("acceptance", acceptance);
        let mut plan = parse(include_str!("../../fixtures/m5-5/plan.json"));
        plan["payload"]["acceptance"] = json!({"spec":spec,"tasks":["search"]});
        let saved = lab.invoke(&["apply", "-"], Some(plan), None);
        let flow = include_str!("../../fixtures/m3/review.yaml");
        assert_eq!(lab.invoke(&["apply","-"],Some(json!({"request_id":"flow","command":{"op":"workflow","base_rev":0,"yaml":flow}})),None)["flow"],1);
        lab.proposal = json!({"order":"work-1","plan":saved["document"],"profile":profile,"spec":spec,
            "base":parse(AUTH)["base"],"paths":PATHS,"risk":"新增目录测试，注意访问范围","cost":"本地两项检查"});
        lab
    }
    fn command(&self, program: &str) -> Command {
        let mut cmd = isolated(program);
        cmd.env_remove("CLADE_FIXTURE_FORMAT");
        if matches!(self.name, "work_native" | "work_frozen" | "work_missing") {
            cmd.env("CLADE_FIXTURE_FORMAT", "sha1");
        }
        if matches!(
            self.name,
            "work_sources" | "work_processors" | "work_compile" | "work_failure"
        ) {
            cmd.env("CLADE_FIXTURE_FORMAT", "sha1");
        }
        if self.name == "work_wide" {
            cmd.env("CLADE_FIXTURE_FORMAT", "sha256");
        }
        cmd.env("CLADE_PG_DATABASE", self.name)
            .env("CLADE_WORKSPACE", "library");
        cmd
    }
    fn invoke(&self, args: &[&str], input: Option<Value>, expected: Option<&str>) -> Value {
        self.invoke_command(self.command(CLI), args, input, expected)
    }
    fn invoke_command(
        &self,
        mut cmd: Command,
        args: &[&str],
        input: Option<Value>,
        expected: Option<&str>,
    ) -> Value {
        let mut child = cmd
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if let Some(v) = &input {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(v.to_string().as_bytes())
                .unwrap();
        }
        let out = child.wait_with_output().unwrap();
        let (data, empty) = if out.status.success() {
            (&out.stdout, &out.stderr)
        } else {
            (&out.stderr, &out.stdout)
        };
        assert!(empty.is_empty());
        let wire: Value = serde_json::from_slice(data).unwrap();
        assert_eq!(
            out.status.code(),
            Some(if expected.is_some() { 2 } else { 0 }),
            "{wire}"
        );
        let schema = input
            .as_ref()
            .and_then(|v| v["schema"].as_str())
            .unwrap_or("clade.m1.v1");
        let project = matches!(schema, SCHEMA | "clade.project.v2");
        assert_eq!(wire["schema"], schema);
        if project {
            assert_eq!(wire["request_id"], input.unwrap()["request_id"]);
        }
        if let Some(code) = expected {
            assert_eq!(
                if project {
                    &wire["error"]["code"]
                } else {
                    &wire["error"]
                },
                code,
                "{wire}"
            );
        }
        wire["result"].clone()
    }
    fn query(&self, op: &str, payload: Value) -> Value {
        self.invoke(
            &["query", "-"],
            Some(json!({"schema":SCHEMA,"workspace":"library","op":op,"payload":payload})),
            None,
        )
    }
    fn apply(
        &self,
        op: &str,
        id: &str,
        base: u64,
        payload: &Value,
        expected: Option<&str>,
    ) -> Value {
        self.invoke(&["apply","-"],Some(json!({"schema":SCHEMA,"workspace":"library","request_id":id,"base_rev":base,"op":op,"payload":payload})),expected)
    }
    fn register(&mut self) {
        let r = &self.registry;
        self.db.execute("INSERT INTO clade.project_registry VALUES('library','local-books',$1,'catalog',$2)",&[&r["rev"].as_i64().unwrap(),&r.to_string()]).unwrap();
    }
    fn authority(&mut self, record: &Value) {
        self.db.execute("INSERT INTO clade.work_authorities SELECT 'library','local-books',coalesce(max(rev),0)+1,1,$1 FROM clade.work_authorities",&[&record.to_string()]).unwrap();
    }
    fn contract(&self, kind: &str, body: Value) -> Value {
        let saved = self.apply(
            &format!("{kind}.put"),
            kind,
            0,
            &json!({"repo_id":"local-books","id":kind,"body":body}),
            None,
        );
        assert_eq!(
            self.query(&format!("{kind}.get"), saved.clone())["status"],
            "frozen"
        );
        saved["reference"].clone()
    }
    fn propose(&self, id: &str, previous: u64) -> Value {
        self.apply("work.propose", id, previous, &self.proposal, None)
    }
    fn status(&self) -> Value {
        self.query("work.get", json!({"order":"work-1"}))
    }
    fn count(&mut self, table: &str) -> i64 {
        self.db
            .query_one(&format!("SELECT count(*) FROM clade.{table}"), &[])
            .unwrap()
            .get(0)
    }
    fn no_dispatch(&mut self) {
        for table in [
            "runs",
            "jobs",
            "outbox",
            "delivery_intents",
            "device_requests",
            "delivery_dispatches",
            "actions",
            "production_approvals",
            "approvals",
        ] {
            assert_eq!(self.count(table), 0, "{table}");
        }
    }
}

#[test]
#[ignore = "disposable PostgreSQL: check.ps1 -M3"]
fn work_authority_fixture_proposes_and_reads_develop_without_pr() {
    let mut lab = Lab::new("work_authority");
    let reject = |lab: &Lab, id, code| {
        lab.apply("work.propose", id, 0, &lab.proposal, Some(code));
    };
    reject(&lab, "missing", "authority_required");
    let mut bad = parse(AUTH);
    bad["verify"]["principal"] = bad["review"]["principal"].clone();
    lab.authority(&bad);
    reject(&lab, "duplicate-service", "invalid_authority");
    bad = parse(AUTH);
    bad["locks"][0]["content"] = json!("changed");
    lab.authority(&bad);
    reject(&lab, "wrong-lock", "baseline_mismatch");
    lab.authority(&parse(AUTH));
    for (id, pointer, value, code) in [
        ("bad-spec", "/spec/rev", json!(99), "stale_binding"),
        ("bad-profile", "/profile/rev", json!(99), "stale_acceptance"),
        (
            "bad-base",
            "/base/value",
            json!("d".repeat(40)),
            "baseline_mismatch",
        ),
        (
            "missing-path",
            "/paths",
            json!([PATHS[0]]),
            "incomplete_scope",
        ),
        (
            "wrong-path",
            "/paths",
            json!(["src/other.go"]),
            "path_denied",
        ),
    ] {
        let mut p = lab.proposal.clone();
        *p.pointer_mut(pointer).unwrap() = value;
        lab.apply("work.propose", id, 0, &p, Some(code));
    }
    let mut wrong = lab.proposal["spec"].clone();
    wrong["rev"] = json!(99);
    lab.invoke(&["query","-"],Some(json!({"schema":SCHEMA,"workspace":"library","op":"acceptance.get","payload":{"reference":wrong}})),Some("invalid_reference"));
    assert_eq!(lab.count("work_orders"), 0);
    let proposed = lab.propose("first", 0);
    assert_eq!(lab.propose("first", 0), proposed);
    let mut different = lab.proposal.clone();
    different["cost"] = json!("changed");
    lab.apply(
        "work.propose",
        "first",
        0,
        &different,
        Some("request_id_conflict"),
    );
    reject(&lab, "duplicate", "work_order_exists");
    let detail = lab.status();
    let b = &detail["bundle"];
    assert_eq!(proposed["action"], "develop");
    assert_eq!(proposed["digest"], detail["digest"]);
    assert_eq!(proposed["scope_digest"].as_str().unwrap().len(), 64);
    assert_eq!(proposed["scope_digest"], b["scope_digest"]);
    assert_eq!(detail["status"], "proposed");
    assert_eq!(detail["approved"], false);
    assert_eq!(detail["outbound"], false);
    assert_eq!(
        b["scope"]["writes"],
        json!([{"path":PATHS[0],"ops":["modify"]},{"path":PATHS[1],"ops":["add"]}])
    );
    assert_eq!(b["scope"]["purpose"], "develop");
    assert_eq!(b["scope"]["rules"].as_array().unwrap().len(), 2);
    assert!(b.get("pr").is_none() && b.get("head").is_none() && b.get("target").is_none());
    assert_eq!(lab.count("work_orders"), 1);
    assert_eq!(lab.count("work_grants"), 0);
    lab.no_dispatch();
    println!(
        "PASS work.propose -> work.get: {} / {}",
        detail["digest"], b["scope_digest"]
    );
}

#[test]
#[ignore = "disposable PostgreSQL: check.ps1 -M3"]
fn withdrawal_reissue_and_authority_fences() {
    let mut lab = Lab::new("work_fences");
    lab.authority(&parse(AUTH));
    let first = lab.propose("initial", 0);
    assert_eq!(
        lab.status()["bundle"]["scope"]["mandatory"][3]["revision"]["doc"]["id"],
        "Guide"
    );
    let revoke = json!({"order":"work-1","action":"develop","digest":first["digest"],"reason":"change of scope"});
    assert_eq!(
        lab.apply("work.withdraw", "withdraw", 1, &revoke, None)["withdrawn"],
        true
    );
    assert_eq!(lab.propose("initial", 0), first);
    assert_eq!(lab.status()["status"], "blocked");
    let second = lab.propose("new", 1);
    assert_eq!(second["serial"], 2);
    assert_ne!(second["digest"], first["digest"]);
    lab.apply(
        "work.withdraw",
        "old-revoke",
        1,
        &revoke,
        Some("stale_card"),
    );
    assert_eq!(lab.status()["current"], true);
    lab.authority(&parse(AUTH));
    assert_eq!(lab.status()["reason"], "work_authorities");
    lab.propose("newer", 2);
    lab.registry["rev"] = json!(2);
    lab.registry["body"]["enabled"] = json!(false);
    lab.register();
    assert_eq!(lab.status()["reason"], "project_registry");
    lab.registry["rev"] = json!(3);
    lab.registry["body"]["enabled"] = json!(true);
    lab.register();
    assert_eq!(lab.status()["current"], false);
    lab.no_dispatch();
}

#[test]
#[ignore = "disposable PostgreSQL: check.ps1 -M3"]
fn access_epoch_blocks_history_and_cannot_revive_work() {
    let mut lab = Lab::new("work_hold");
    lab.authority(&parse(AUTH));
    let proposal = lab.propose("first", 0);
    lab.db
        .batch_execute("INSERT INTO clade.repository_holds VALUES('library','catalog')")
        .unwrap();
    lab.invoke(&["query","-"],Some(json!({"schema":SCHEMA,"workspace":"library","op":"work.get","payload":{"order":"work-1"}})),Some("unauthorized"));
    lab.apply(
        "work.propose",
        "first",
        0,
        &lab.proposal,
        Some("unauthorized"),
    );
    lab.db
        .batch_execute(
            "DELETE FROM clade.repository_holds WHERE workspace='library' AND repository='catalog'",
        )
        .unwrap();
    let card = lab.status();
    assert_eq!(card["digest"], proposal["digest"]);
    assert_eq!(card["reason"], "workspaces");
    assert_eq!(card["current"], false);
    lab.no_dispatch();
}

// Trusted snapshot inputs for fixture-only downstream decisions. Neither
// the project caller nor the browser may choose these fields.
impl Lab {
    fn trials(&mut self, phase: &str) {
        let dev = self.status();
        let historical = phase == "historic";
        if historical {
            assert_eq!(dev["reason"], "approval_expired");
        } else {
            assert_eq!(dev["status"], "queued");
        }
        let diff =
            "src/catalog/search.go\n- prefix\n+ exact\nsrc/catalog/test.go\n+ verify exact title";
        let candidate = json!({"head":{"algorithm":"sha1","value":"c".repeat(40)},"tree":{"algorithm":"sha1","value":"d".repeat(40)},
            "diff":clade_engine::project::digest("trial_diff",&diff).unwrap(),"change":"b".repeat(64),"paths":PATHS,"review":"c".repeat(64),"checks":"d".repeat(64),"reviewer":"reviewer"});
        let deploy = json!({"intent":"switch","environment":"isolated-release","commit":{"algorithm":"sha1","value":"e".repeat(40)},"build":"build",
            "artifact":"1".repeat(64),"appendix":"2".repeat(64),"acceptance":"3".repeat(64),"merge_signer":"merger",
            "previous":{"state":"installed","id":"current","artifact":"4".repeat(64)}});
        let mut back = deploy.clone();
        back["intent"] = json!(if historical {
            "restore-again"
        } else {
            "restore"
        });
        back["previous"] = json!({"state":"installed","id":"switch","artifact":deploy["artifact"]});
        back["artifact"] = deploy["previous"]["artifact"].clone();
        back["merge_signer"] = json!("chair");
        back["build"] = json!("prior-build");
        back["commit"] = dev["bundle"]["base"].clone();
        back["appendix"] = json!("5".repeat(64));
        back["acceptance"] = json!("6".repeat(64));
        let mut empty = deploy.clone();
        empty["previous"] = json!({"state":"empty"});
        empty["intent"] = json!("bootstrap");
        let mut shared = deploy.clone();
        shared["intent"] = json!("shared");
        let mut shared_back = back.clone();
        shared_back["intent"] = json!("shared");
        let rows = match phase {
            "activated" => vec![(
                "submit_pr",
                json!({"action":"submit_pr","candidate":candidate,"branch":"clade/books","target":"main","body_digest":"1".repeat(64),"disclosure":"2".repeat(64)}),
            )],
            "submitted" => vec![(
                "merge",
                json!({"action":"merge","candidate":candidate,"pr":42,"proposal":"3".repeat(64),"ci":"4".repeat(64),"pr_review":"5".repeat(64),"protection":"6".repeat(64),"preview":"isolated-preview","build_policy":"7".repeat(64)}),
            )],
            "merged" => vec![
                (
                    "shared",
                    json!({"action":"promote","deployment":shared,"stage":"stage"}),
                ),
                (
                    "shared-back",
                    json!({"action":"rollback","deployment":shared_back,"predecessor":"current","current_parent":"current"}),
                ),
                (
                    "promote",
                    json!({"action":"promote","deployment":deploy,"stage":"stage"}),
                ),
                (
                    "empty",
                    json!({"action":"promote","deployment":empty,"stage":"stage"}),
                ),
                (
                    "expired",
                    json!({"action":"promote","deployment":deploy,"stage":"stage"}),
                ),
                (
                    "empty-back",
                    json!({"action":"rollback","deployment":empty,"predecessor":"current","current_parent":"current"}),
                ),
                (
                    "wrong",
                    json!({"action":"rollback","deployment":back,"predecessor":"unrelated","current_parent":"current"}),
                ),
                (
                    "rollback",
                    json!({"action":"rollback","deployment":back,"predecessor":"current","current_parent":"current"}),
                ),
            ],
            "historic" => vec![(
                "historic",
                json!({"action":"rollback","deployment":back,"predecessor":"current","current_parent":"current"}),
            )],
            _ => panic!("unknown phase"),
        };
        for (id, t) in rows {
            let lifetime = if id == "expired" { -1_i64 } else { 900_000 };
            let (risk, cost, difference, parent) = match t["action"].as_str().unwrap() {
                "submit_pr" => ("候选代码将出域", "分支与 PR 各一次", diff, None),
                "merge" => ("主干将变更", "一次条件合并", diff, Some("submit_pr")),
                "promote" => ("隔离目标将切换", "一次安装", "安装检索版本", Some("merge")),
                "rollback" => ("撤销检索功能", "一次回退", "恢复直接前驱", None),
                _ => panic!("unknown action"),
            };
            let mut record = json!({"target":t,"risk":risk,"cost":cost,"difference":difference});
            if let Some(action) = parent {
                record["parent"] = self
                    .query("work.get", json!({"order":"work-1","action":action}))["digest"]
                    .clone();
            }
            self.db.execute("INSERT INTO clade.work_trials VALUES('library',$1,$2,$3,floor(extract(epoch FROM clock_timestamp())*1000)::bigint+$4::bigint)",
                &[&id,&dev["digest"].as_str().unwrap(),&record.to_string(),&lifetime]).unwrap();
        }
    }

    fn effects(&mut self) -> Value {
        self.db
            .query_one(
                "SELECT jsonb_agg(effect ORDER BY effect) FROM clade.work_grants",
                &[],
            )
            .unwrap()
            .get(0)
    }
    // Browser and database owner synchronize only at named checkpoints. No
    // invitations, credentials or decisions are passed over this channel.
    fn browser(&mut self) {
        self.browser_with_peer(None);
    }
    fn browser_with_peer(&mut self, peer: Option<&str>) {
        self.drive_browser(peer, None);
    }
    fn drive_browser(&mut self, peer: Option<&str>, source: Option<&std::path::Path>) {
        self.drive_agent(peer, source, None, None, |_, _| {
            panic!("unexpected continuation")
        })
    }
    fn drive_agent(
        &mut self,
        peer: Option<&str>,
        source: Option<&std::path::Path>,
        permit: Option<(&std::path::Path, &str)>,
        proofs: Option<Value>,
        mut continuation: impl FnMut(&mut Self, &str),
    ) {
        use std::io::{BufRead, BufReader};
        let mut node = self.command("node");
        if self.name == "work_ship"
            && let Ok(sample) = std::env::var("CLADE_SHIPMENT_SAMPLE")
            && !sample.is_empty()
        {
            if sample == "typescript" {
                node.env("CLADE_MATRIX_TS", std::env::var("CLADE_MATRIX_TS").unwrap());
            }
            node.env("CLADE_SHIPMENT_SAMPLE", sample);
        }
        if self.name == "work_ship" && std::env::var("CLADE_SHIPMENT_PAIR").as_deref() == Ok("yes")
        {
            node.env("CLADE_SHIPMENT_PAIR", "yes");
            if let Ok(fault) = std::env::var("CLADE_DELIVERY_FAULT") {
                node.env("CLADE_DELIVERY_FAULT", fault);
            }
        }
        if let Some((path, key)) = permit {
            node.env("CLADE_MODEL_PERMITS", path)
                .env("CLADE_MODEL_RECEIPT_KEY", key)
                .env_remove("CLADE_LIVE_MODEL_IMAGE");
            if self.registry["origin"] == "live" {
                node.env(
                    "CLADE_LIVE_MODEL_IMAGE",
                    std::env::var("CLADE_MODEL_IMAGE").unwrap(),
                );
            }
        }
        if let Some(dir) = source {
            node.env("CLADE_G2_REPO", dir);
        }
        let cache = tempfile::tempdir().unwrap();
        if matches!(
            self.name,
            "work_native"
                | "work_wide"
                | "work_frozen"
                | "work_missing"
                | "work_publish"
                | "work_ship"
                | "work_permits"
                | "work_renew"
                | "work_reconcile"
                | "work_elapsed"
        ) {
            node.env("CLADE_PUBLICATION_ROOT", cache.path());
        }
        if let Some(keys) = proofs {
            assert!(self.name == "work_processors" && peer == Some("local"));
            for role in ["REVIEW_PROOF", "VERIFY_PROOF"] {
                node.env(
                    format!("CLADE_PUBLICATION_{role}"),
                    keys[role].as_str().unwrap(),
                );
            }
            node.env("CLADE_PUBLICATION_ROOT", cache.path());
        }
        node.arg("tests/browser/work.cjs");
        let mut selection = String::new();
        let selected = if matches!(self.name, "work_context" | "work_editor")
            && std::env::var("CLADE_M4_HANDOFF").as_deref() == Ok("yes")
        {
            std::io::stdin().read_line(&mut selection).unwrap();
            Some(selection.trim())
        } else {
            peer
        };
        if let Some(mode) = selected {
            if mode == "local"
                && matches!(self.name, "work_native" | "work_wide" | "work_processors")
            {
                node.arg("--local");
            } else {
                let id = mode.strip_prefix("docker:").expect("explicit Docker peer");
                assert!(id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()));
                node.args(["--docker-peer", id]);
            }
        }
        let mut child = node
            .env("CLADE_EXEC", CLI)
            .env("CLADE_WEB_PORT", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut phases = vec![];
        for line in BufReader::new(child.stdout.take().unwrap()).lines() {
            let line = line.unwrap();
            let Some(key) = line.strip_prefix("CHECK ") else {
                println!("{line}");
                continue;
            };
            if key == "shipment-revoke" {
                assert_eq!(self.name, "work_ship");
                assert_eq!(
                    self.db
                        .query_one("SELECT reason FROM clade.shipment_events WHERE seq=3", &[])
                        .unwrap()
                        .get::<_, &str>(0),
                    "revoked"
                );
                assert_eq!(self.count("shipment_events"), 4);
                writeln!(child.stdin.as_mut().unwrap(), "ok").unwrap();
                continue;
            }
            if key == "shipment-next" {
                assert_eq!(self.name, "work_ship");
                let old: String = self
                    .db
                    .query_one(
                        "SELECT record FROM clade.work_authorities ORDER BY rev DESC LIMIT 1",
                        &[],
                    )
                    .unwrap()
                    .get(0);
                let mut a = parse(&old);
                let m:Value=self.db.query_one("SELECT proof->'body' FROM clade.shipment_results JOIN clade.shipments USING(workspace,intent) WHERE action='merge'",&[]).unwrap().get(0);
                a["base"] = m["commit"].clone();
                a["tree"] = m["tree"].clone();
                a["editor"]["commit"] = m["raw"].clone();
                let mut files = a["editor"]["files"].as_array().unwrap()[..2].to_vec();
                for row in self.db.query("SELECT path,convert_from(string_agg(content,''::bytea ORDER BY part),'UTF8') FROM clade.candidate_parts GROUP BY path ORDER BY path",&[]).unwrap(){
                    files.push(json!({"path":row.get::<_,&str>(0),"text":row.get::<_,&str>(1)}));
                }
                a["editor"]["files"] = json!(files);
                self.db.batch_execute("CREATE OR REPLACE FUNCTION clade.now_ms() RETURNS bigint VOLATILE LANGUAGE sql AS $$ SELECT floor(extract(epoch FROM clock_timestamp())*1000)::bigint $$").unwrap();
                self.authority(&a);
                assert_eq!(
                    self.db
                        .query_one("SELECT reason FROM clade.shipment_events WHERE seq=2", &[])
                        .unwrap()
                        .get::<_, &str>(0),
                    "baseline_advanced"
                );
                self.proposal["base"] = a["base"].clone();
                self.propose("next", 1);
                writeln!(child.stdin.as_mut().unwrap(), "ok").unwrap();
                continue;
            }
            if key == "shipment-expire" {
                assert_eq!(self.name, "work_ship");
                self.db.batch_execute("CREATE OR REPLACE FUNCTION clade.now_ms() RETURNS bigint VOLATILE LANGUAGE sql AS $$ SELECT 90000000+floor(extract(epoch FROM clock_timestamp())*1000)::bigint $$;
                INSERT INTO clade.post_merge_grants(workspace,invocation,approval,issuer,expires_ms)
                SELECT workspace,repeat('7',64),approval,request#>>'{registry,body,issuer}',clade.now_ms()+850000 FROM clade.shipments WHERE action='merge'").unwrap();
                writeln!(child.stdin.as_mut().unwrap(), "ok").unwrap();
                continue;
            }
            if key.starts_with("permit-") {
                assert_eq!(self.name, "work_permits");
                publication::permit_checkpoint(self, key);
                writeln!(child.stdin.as_mut().unwrap(), "ok").unwrap();
                continue;
            }
            if key == "agent-backup" {
                assert!(self.name == "work_processors" && permit.is_some());
                native::agent_backup(self);
                writeln!(child.stdin.as_mut().unwrap(), "ok").unwrap();
                continue;
            }
            if let Some(mapping) = key.strip_prefix("service-local ") {
                assert!(
                    self.name == "work_processors" && permit.is_some() && peer == Some("local")
                );
                continuation(self, mapping);
                writeln!(child.stdin.as_mut().unwrap(), "ok").unwrap();
                continue;
            }
            if let Some(fault) = key.strip_prefix("archive ") {
                native::archive_fault(self, fault);
                writeln!(child.stdin.as_mut().unwrap(), "ok").unwrap();
                continue;
            }
            if let Some(config) = key.strip_prefix("binding ") {
                assert!(matches!(
                    self.name,
                    "work_native"
                        | "work_wide"
                        | "work_frozen"
                        | "work_missing"
                        | "work_publish"
                        | "work_ship"
                        | "work_permits"
                        | "work_renew"
                        | "work_reconcile"
                        | "work_elapsed"
                ));
                self.db.execute("INSERT INTO clade.publication_bindings VALUES ('library','local-books',701,$1)",&[&config]).unwrap();
                writeln!(child.stdin.as_mut().unwrap(), "ok").unwrap();
                continue;
            }
            match key {
                "index-missing"=>self.db.batch_execute("UPDATE clade.catalog SET indexed=generation,model='ri384-cjk2-v1',active='m2_00000000000000000000000000000000',blocks='[]'").unwrap(),
                "required-only"|"renew-reader"=>{
                    let mut a=parse(AUTH);
                    a["reader"]=parse(include_str!("../../fixtures/m5-5/reader.json"));
                    if key=="required-only"{a["reads"]=json!(6);}else{a["required"][0]["revision"]=json!(2);}
                    self.authority(&a);
                }
                "expire"=>self.db.batch_execute("UPDATE clade.work_attempts SET deadline=0 WHERE status='leased'").unwrap(),
                "activated"=>{
                    assert_eq!(self.effects(),json!(["activate"]));
                    assert_eq!(self.count("work_reviews"),4);self.no_dispatch();self.trials(key);
                }
                "signed"=>{
                    assert_eq!(self.effects(),json!(["activate","create_pr","merge","promote","publish_ref","rollback"]));
                    assert_eq!(self.count("work_reviews"),11);self.no_dispatch();
                }
                "short"|"normal"=>{
                    let mut a=parse(AUTH);if key=="short" {a["ttl_seconds"]=json!(8);}
                    self.authority(&a);
                }
                "new-guide"=>{let mut a=parse(AUTH);a["required"][0]["revision"]=json!(2);self.authority(&a);}
                "submitted"|"merged"|"historic"=>self.trials(key),
                "hold"=>{
                    if self.name=="work_context" && std::env::var("CLADE_LANCE_CONTAINER").is_ok_and(|s|!s.is_empty()){
                        let start=std::time::Instant::now();
                        while self.db.query_opt("SELECT 1 FROM clade.context_requests WHERE request='interrupted' AND reserved",&[]).unwrap().is_none(){
                            assert!(start.elapsed().as_secs()<5);
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                    }
                    self.db.batch_execute("INSERT INTO clade.repository_holds VALUES('library','catalog')").unwrap();
                }
                "restore"=>self.db.batch_execute("DELETE FROM clade.repository_holds WHERE workspace='library' AND repository='catalog'").unwrap(),
                _=>panic!("unexpected checkpoint"),
            }
            phases.push(key.to_owned());
            writeln!(child.stdin.as_mut().unwrap(), "ok").unwrap();
        }
        assert!(child.wait().unwrap().success());
        if matches!(
            self.name,
            "work_sources" | "work_processors" | "work_compile" | "work_failure"
        ) {
            assert!(phases.is_empty());
            return;
        }
        if matches!(
            self.name,
            "work_editor"
                | "work_native"
                | "work_wide"
                | "work_frozen"
                | "work_missing"
                | "work_publish"
                | "work_ship"
                | "work_permits"
                | "work_renew"
                | "work_reconcile"
                | "work_elapsed"
        ) {
            assert!(phases.is_empty());
            return;
        }
        if self.name == "work_context" {
            assert_eq!(
                phases,
                [
                    "index-missing",
                    "expire",
                    "required-only",
                    "renew-reader",
                    "hold",
                    "restore"
                ]
            );
            return;
        }
        assert_eq!(
            phases,
            [
                "activated",
                "submitted",
                "merged",
                "signed",
                "short",
                "historic",
                "normal",
                "new-guide",
                "hold",
                "restore"
            ]
        );
    }
}

#[test]
#[ignore = "Chrome and disposable PostgreSQL: check.ps1 -M3"]
fn browser_decisions_are_bound_and_single_use() {
    let mut lab = Lab::new("work_browser");
    lab.authority(&parse(AUTH));
    lab.propose("first", 0);
    lab.browser();
    assert_eq!(lab.db.query_one("SELECT count(*) FROM clade.work_grants g JOIN clade.work_orders w USING(workspace,digest)
      WHERE w.bundle#>>'{target,deployment,intent}'='shared'",&[]).unwrap().get::<_,i64>(0),1);
    for table in [
        "work_grants",
        "work_reviews",
        "work_orders",
        "work_withdrawals",
        "work_authorities",
        "work_trials",
    ] {
        assert!(
            lab.db
                .execute(&format!("DELETE FROM clade.{table}"), &[])
                .is_err(),
            "{table}"
        );
    }
    assert!(lab.db.query_one("SELECT count(*)>0 FROM clade.audit WHERE result->>'error'='stale_card' AND event->>'browser'='develop'",&[]).unwrap().get::<_,bool>(0));
    assert!(lab.db.query_one("SELECT count(*)=0 FROM clade.work_reviews r JOIN clade.work_orders w USING(workspace,digest)
        LEFT JOIN clade.audit a ON a.workspace=r.workspace AND a.request_id=r.ceremony AND a.event->>'browser'=w.action
        AND a.result->>'digest'=w.digest AND (a.result->>'seq')::integer=r.seq WHERE a.seq IS NULL",&[]).unwrap().get::<_,bool>(0));
    println!(
        "PASS: signed event audit, immutable history, zero device, intent and delivery writes at five-action checkpoint"
    );
}

#[test]
#[ignore = "disposable PostgreSQL: check.ps1 -M3"]
fn context_requires_explicit_sources_and_reliable_metering() {
    let mut lab = Lab::new("work_meter");
    let mut a = parse(AUTH);
    a["reader"] = parse(include_str!("../../fixtures/m5-5/reader.json"));
    a["tokenizer"]["digest"] = json!("0".repeat(64));
    lab.authority(&a);
    lab.apply(
        "work.propose",
        "meter",
        0,
        &lab.proposal,
        Some("unsupported_meter"),
    );
    a["tokenizer"] = parse(AUTH)["tokenizer"].clone();
    a["context_bytes"] = json!(16);
    lab.authority(&a);
    lab.apply(
        "work.propose",
        "limit",
        0,
        &lab.proposal,
        Some("context_overflow"),
    );
    assert_eq!(lab.count("work_orders"), 0);
}
