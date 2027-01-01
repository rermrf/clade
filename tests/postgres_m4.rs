//! End-to-end test against a dedicated Compose project. No personal Codex home.
use clade_engine::device::{Capability, Change, Failure, Grant, Operation, Request};
use clade_runner::Client;
use postgres::NoTls;
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::Barrier,
};

fn setting(key: &str) -> String {
    env::var(format!("CLADE_M1_TEST_{key}")).unwrap()
}
fn isolated(bin: &str) -> Command {
    let mut cmd = Command::new(bin);
    cmd.env("CLADE_PG_PORT", setting("PORT"))
        .env("CLADE_PG_PASSWORD", setting("PASSWORD"))
        .env("CLADE_PG_USER", "clade_m0")
        .env("CLADE_PG_DATABASE", "postgres")
        .env("CLADE_PROFILE", "production")
        .env("CLADE_WORKSPACE", "network");
    cmd
}
fn cli(args: &[&str], input: Value) -> Value {
    let mut child = isolated(env!("CARGO_BIN_EXE_clade"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "command: {}", args[0]);
    serde_json::from_slice::<Value>(&out.stdout).unwrap()["result"].take()
}
fn write(id: &str, command: Value) -> Value {
    cli(&["apply", "-"], json!({"request_id":id,"command":command}))
}
fn status(run: &str) -> Value {
    cli(&["query", "-"], json!({"op":"execution","run":run}))
}

fn exhausted(action: &str) {
    let mut child = isolated(env!("CARGO_BIN_EXE_clade"))
        .args(["apply", "-"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let command = json!({"request_id":format!("no-{action}"),"command":{"op":"control","run":"control","epoch":3,"action":action}});
    child
        .stdin
        .take()
        .unwrap()
        .write_all(command.to_string().as_bytes())
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert_eq!(result.status.code(), Some(2));
    assert_eq!(
        serde_json::from_slice::<Value>(&result.stderr).unwrap()["error"],
        "budget_exhausted"
    );
}
fn provision(id: &str, cap: &Capability) -> String {
    cli(&["device-add", id, "-"], json!(cap))["token"]
        .as_str()
        .unwrap()
        .into()
}
fn schedule(id: &str, cap: &Capability) {
    let v = write(
        &format!("schedule-{id}"),
        json!({"op":"schedule","run":id,"capability":cap,"budget_seconds":180,"attempts":3}),
    );
    assert_eq!(v["status"], "queued");
}
fn poll(cap: &Capability, id: &str) -> Request {
    Request {
        id: id.to_owned().try_into().unwrap(),
        command: Operation::Poll {
            capability: cap.clone(),
        },
    }
}
fn update(g: &Grant, change: Change) -> Operation {
    Operation::Update {
        fence: g.fence.clone(),
        change,
    }
}
fn submit(g: &Grant) -> Operation {
    update(
        g,
        Change::Submit {
            head: g.head.clone(),
            digest: "a".repeat(64),
            changed: false,
            report: "test receipt".into(),
        },
    )
}
fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "user.name=Clade Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgSign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8(out.stdout).unwrap().trim().into()
}
struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn device_host(port: u16, token: &str, request: &Request, barrier: &Barrier) -> (String, Value) {
    let endpoint = env::var("CLADE_DOCKER_ENDPOINT").unwrap();
    assert!(endpoint.starts_with("npipe:////./pipe/") || endpoint.starts_with("unix:///"));
    let mut child = Command::new("docker")
        .args([
            "--host",
            &endpoint,
            "run",
            "--rm",
            "-i",
            "--read-only",
            "--network",
            "none",
            "--user",
            "node",
            "node:22-bookworm-slim",
            "node",
            "-e",
            include_str!("browser/device.cjs"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(input, "{}", json!({"token":token,"request":request})).unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    let packet = output.next();
    barrier.wait();
    let packet: Value = serde_json::from_str(&packet.unwrap().unwrap()).unwrap();
    let mut socket = std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).unwrap();
    socket
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .unwrap();
    socket
        .write_all(packet["message"].as_str().unwrap().as_bytes())
        .unwrap();
    let mut reply = String::new();
    socket.read_to_string(&mut reply).unwrap();
    writeln!(input, "{}", json!(reply)).unwrap();
    drop(input);
    let result = output.next().unwrap().unwrap();
    assert!(child.wait().unwrap().success());
    (
        packet["host"].as_str().unwrap().into(),
        serde_json::from_str(&result).unwrap(),
    )
}

fn isolated_database() -> postgres::Client {
    let mut db = postgres::Client::configure()
        .host("127.0.0.1")
        .port(setting("PORT").parse().unwrap())
        .user("clade_m0")
        .password(setting("PASSWORD"))
        .dbname("postgres")
        .connect(NoTls)
        .unwrap();
    let data: String = db.query_one("SHOW data_directory", &[]).unwrap().get(0);
    assert_eq!(data, setting("DATA"));
    assert!(data.starts_with("/var/lib/postgresql/data/clade-pg-"));
    assert_eq!(cli(&["migrate"], Value::Null)["storage_version"], 13);
    db
}

fn start_service(workspace: &str) -> (Server, String) {
    let mut server = Server(
        isolated(env!("CARGO_BIN_EXE_clade"))
            .arg("serve")
            .env("CLADE_WORKSPACE", workspace)
            .env("CLADE_WEB_PORT", "0")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut ready = String::new();
    BufReader::new(server.0.stderr.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    (
        server,
        ready.trim().strip_prefix("Clade ").unwrap().to_string(),
    )
}

#[test]
#[ignore = "Docker Compose and Chrome required: check.ps1 -M4"]
fn device_network() {
    let mut db = isolated_database();
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("fixture repo");
    let root = tmp.path().join("trees");
    fs::create_dir_all(repo.join("src/tasks")).unwrap();
    fs::create_dir(&root).unwrap();
    git(&repo, &["init", "-q"]);
    let path = repo.join("src/tasks/sample.json");
    let revision = |text: &str| {
        fs::write(&path, text).unwrap();
        git(&repo, &["add", "src/tasks/sample.json"]);
        git(&repo, &["commit", "-qm", "fixture"]);
        git(&repo, &["rev-parse", "HEAD"])
    };
    let base = revision("{}");
    let head = revision("{\"n\":1}");
    let (_server, url) = start_service("network");
    let port = url
        .strip_prefix("http://localhost:")
        .unwrap()
        .parse::<u16>()
        .unwrap();
    let seed = isolated("node")
        .env("CLADE_EXEC", env!("CARGO_BIN_EXE_clade"))
        .args(["tests/browser/network.cjs", &url, &base, &head])
        .status()
        .unwrap();
    assert!(seed.success());
    let formatter: Capability =
        serde_json::from_str(include_str!("../fixtures/m4/formatter.json")).unwrap();
    let codex: Capability =
        serde_json::from_str(include_str!("../fixtures/m4/reviewer.json")).unwrap();
    let token_a = provision("a", &formatter);
    let token_b = provision("b", &formatter);
    let a = Client::new(port, token_a.clone()).unwrap();
    let b = Client::new(port, token_b.clone()).unwrap();
    assert!(a.send(&poll(&codex, "wrong")).is_err());
    schedule("race", &formatter);
    let barrier = Barrier::new(2);
    let request = poll(&formatter, "poll-1");
    let ((host_a, x), (host_b, y)) = std::thread::scope(|s| {
        let first = s.spawn(|| device_host(port, &token_a, &request, &barrier));
        let second = s.spawn(|| device_host(port, &token_b, &request, &barrier));
        (first.join().unwrap(), second.join().unwrap())
    });
    assert_ne!(host_a, host_b);
    let (winner, loser, won, idle) = if x["idle"] == true {
        (&b, &a, y, x)
    } else {
        (&a, &b, x, y)
    };
    assert_eq!(idle["idle"], true);
    let old: Grant = serde_json::from_value(won).unwrap();
    assert!(winner.send(&poll(&codex, "poll-1")).is_err());
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM clade.audit WHERE result->>'error'='request_id_conflict'",
            &[]
        )
        .unwrap()
        .get::<_, i64>(0),
        1
    );
    assert_eq!(winner.send(&request).unwrap()["fence"], json!(old.fence));
    assert_eq!(
        winner.call(update(&old, Change::Recover {})).unwrap()["fence"],
        json!(old.fence)
    );
    assert!(loser.call(update(&old, Change::Heartbeat {})).is_err());
    let key = |g: &Grant| Change::Prepared {
        tree: g.fence.instance.clone(),
        head: g.head.clone(),
    };
    winner.call(update(&old, key(&old))).unwrap();
    db.execute(
        "UPDATE clade.executions SET deadline=1 WHERE run='race'",
        &[],
    )
    .unwrap();
    assert!(winner.call(submit(&old)).is_err());
    let new: Grant =
        serde_json::from_value(loser.send(&poll(&formatter, "next")).unwrap()).unwrap();
    assert_eq!(new.fence.epoch, 2);
    assert_ne!(new.fence.instance, old.fence.instance);
    assert!(winner.call(submit(&old)).is_err());
    assert!(winner.send(&request).is_err());
    loser.call(update(&new, key(&new))).unwrap();
    assert_eq!(loser.call(submit(&new)).unwrap()["status"], "submitted");
    let detail = status("race");
    assert_eq!(detail["history"][0]["ended"], "expired");
    assert_eq!(
        db.query_one(
            "SELECT count(*) FROM clade.device_requests WHERE result->>'error'='stale_attempt'",
            &[]
        )
        .unwrap()
        .get::<_, i64>(0),
        2
    );
    let inspect = cli(&["query", "-"], json!({"op":"inspect","run":"race"}));
    assert_eq!(inspect["report"]["state"]["status"], "submitted");
    assert_eq!(inspect["can_dispatch"], false);
    let replayed =
        clade_engine::replay(&serde_json::from_value(inspect["run"]["log"].clone()).unwrap())
            .unwrap();
    assert_eq!(json!(replayed), inspect["report"]);
    println!("PASS: independent owners, reconnect, epoch fencing and late diagnostics");
    let agent = |name: &str, cap: &Capability, fixture: &str| {
        let token = provision(name, cap);
        let program = Path::new(env!("CARGO_BIN_EXE_clade"))
            .with_file_name(format!("clade-agentd{}", env::consts::EXE_SUFFIX));
        let result = Command::new(program)
            .args(["once", fixture])
            .env("CLADE_DEVICE_PORT", port.to_string())
            .env("CLADE_DEVICE_TOKEN", token)
            .env("CLADE_DEVICE_ROOT", &root)
            .env("CLADE_DEVICE_REPO", &repo)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };
    schedule("format", &formatter);
    let edit = agent("writer", &formatter, "fixtures/m4/formatter.json");
    assert_eq!(edit["released"], false);
    let edited = root
        .join(edit["instance"].as_str().unwrap())
        .join("src/tasks/sample.json");
    assert_eq!(fs::read_to_string(edited).unwrap(), "{ \"n\": 1 }\n");
    assert_eq!(fs::read_to_string(path).unwrap(), "{\"n\":1}");
    schedule("codex", &codex);
    let review = agent("reviewer", &codex, "fixtures/m4/reviewer.json");
    assert_eq!(review["released"], true);
    let facts = status("codex");
    let details = &facts["history"][0]["details"];
    assert!(details["turn"].is_string() && details["thread"].is_string());
    assert_eq!(
        details["receipt"]["report"],
        "Fixture review: inspect the selected file."
    );
    println!(
        "PASS: Prettier edit, Codex App Server review with local fixture, clean tree reclaimed"
    );
    schedule("control", &formatter);
    let control = |id: &str, action: &str, epoch: i64| {
        write(
            id,
            json!({"op":"control","run":"control","epoch":epoch,"action":action}),
        )
    };
    let first: Grant =
        serde_json::from_value(a.send(&poll(&formatter, "control")).unwrap()).unwrap();
    control("pause", "pause", 1);
    assert!(a.call(submit(&first)).is_err());
    control("resume", "resume", 1);
    b.send(&poll(&formatter, "take")).unwrap();
    control("handoff", "takeover", 2);
    let last: Grant = serde_json::from_value(a.send(&poll(&formatter, "last")).unwrap()).unwrap();
    exhausted("takeover");
    assert_eq!(status("control")["status"], "active");
    a.call(update(
        &last,
        Change::Failed {
            reason: Failure::Interrupted,
        },
    ))
    .unwrap();
    exhausted("resume");
    assert_eq!(status("control")["status"], "paused");
    assert_eq!(
        b.send(&poll(&formatter, "exhausted")).unwrap()["idle"],
        true
    );
    control("cancel", "cancel", 3);
    schedule("expiry", &formatter);
    let expired: Grant =
        serde_json::from_value(a.send(&poll(&formatter, "expiry")).unwrap()).unwrap();
    db.execute("UPDATE clade.jobs SET deadline=1 WHERE run='expiry'", &[])
        .unwrap();
    assert!(a.call(update(&expired, Change::Heartbeat {})).is_err());
    schedule("revoke", &formatter);
    let revoke: Grant =
        serde_json::from_value(b.send(&poll(&formatter, "revoke")).unwrap()).unwrap();
    write("disable", json!({"op":"disable_device","device":"b"}));
    assert!(b.call(update(&revoke, Change::Recover {})).is_err());
    assert_eq!(status("revoke")["status"], "paused");
    assert_eq!(b.send(&poll(&formatter, "revoked")), Err("unauthorized"));
    schedule("stall", &codex);
    let reader = Client::new(port, provision("reader", &codex)).unwrap();
    let controller = Client::new(port, provision("controller", &codex)).unwrap();
    let stuck: Grant = serde_json::from_value(reader.send(&poll(&codex, "read")).unwrap()).unwrap();
    assert_eq!(reader.send(&poll(&codex, "busy")), Err("device_busy"));
    let item = |v: &str| Change::Progress {
        item: v.to_owned().try_into().unwrap(),
    };
    for change in [
        key(&stuck),
        Change::Thread {
            thread: "thread".to_string().try_into().unwrap(),
        },
        Change::Turn {
            turn: "turn".to_string().try_into().unwrap(),
        },
        item("A"),
        item("B"),
    ] {
        reader.call(update(&stuck, change)).unwrap();
    }
    let before = status("stall")["history"][0].clone();
    std::thread::sleep(std::time::Duration::from_millis(1050));
    reader.call(update(&stuck, item("A"))).unwrap();
    reader.call(update(&stuck, Change::Heartbeat {})).unwrap();
    let after = status("stall")["history"][0].clone();
    assert_eq!(after["progress"], before["progress"]);
    assert!(after["deadline"].as_i64() > before["deadline"].as_i64());
    db.execute(
        "UPDATE clade.executions SET progress=1 WHERE run='stall'",
        &[],
    )
    .unwrap();
    let takeover = controller.send(&poll(&codex, "stalled")).unwrap();
    assert_eq!(takeover["fence"]["epoch"], 2);
    assert_eq!(reader.call(submit(&stuck)), Err("lease_lost"));
    db.execute(
        "INSERT INTO clade.devices(workspace,device,capability,fingerprint)
        SELECT 'network','fixture-'||n,'{}','unused-'||n FROM generate_series(1,101) n",
        &[],
    )
    .unwrap();
    let page = cli(&["query", "-"], json!({"op":"devices"}));
    assert_eq!(page["more"], true);
    let more = cli(
        &["query", "-"],
        json!({"op":"devices","after":page["after"]}),
    );
    assert_eq!(more["more"], false);
    assert_eq!(
        page["devices"].as_array().unwrap().len() + more["devices"].as_array().unwrap().len(),
        107
    );
    assert!(!page.to_string().contains("fingerprint"));
    schedule("revision", &formatter);
    let rev = Client::new(port, provision("rev", &formatter)).unwrap();
    let held: Grant = serde_json::from_value(rev.send(&poll(&formatter, "job")).unwrap()).unwrap();
    assert_eq!(held.fence.run.as_str(), "revision");
    cli(&["apply", "fixtures/m1/amend.json"], Value::Null);
    assert_eq!(rev.call(submit(&held)), Err("lease_lost"));
    assert_eq!(status("revision")["status"], "cancelled");
    println!(
        "PASS: pause, resume, takeover, attempt and time budgets, cancellation, device revocation"
    );
    if env::var("CLADE_M4_HANDOFF").as_deref() == Ok("yes") {
        // Use another workspace. No previous grant or simulated clock mutation
        // may influence the real-time race.
        let mut harness = isolated("node");
        harness.env("CLADE_WORKSPACE", "handoff");
        let mut mode = String::new();
        std::io::stdin()
            .lock()
            .take(80)
            .read_line(&mut mode)
            .unwrap();
        let mode = mode.trim_end_matches(['\r', '\n']);
        let selection = if mode == "local" {
            vec!["--local"]
        } else if let Some(id) = mode.strip_prefix("docker:") {
            vec!["--docker-peer", id]
        } else {
            vec![
                "--peer",
                mode.strip_prefix("peer:")
                    .expect("missing handoff selection"),
            ]
        };
        let mut migration = isolated(env!("CARGO_BIN_EXE_clade"));
        assert!(
            migration
                .env("CLADE_WORKSPACE", "handoff")
                .arg("migrate")
                .status()
                .unwrap()
                .success()
        );
        let (_coordinator, url) = start_service("handoff");
        let agent = Path::new(env!("CARGO_BIN_EXE_clade"))
            .with_file_name(format!("clade-agentd{}", env::consts::EXE_SUFFIX));
        let result = harness
            .env("CLADE_EXEC", env!("CARGO_BIN_EXE_clade"))
            .env("CLADE_TEST_AGENT", agent)
            .args(["tests/browser/handoff.cjs", &url])
            .args(selection)
            .stdin(Stdio::null())
            .status()
            .unwrap();
        assert!(result.success());
        verify_handoff(&mut db);
    }
}

fn verify_handoff(db: &mut postgres::Client) {
    let rows = db
        .query(
            "SELECT device,payload#>>'{change,digest}',result->>'status',result->>'error',
        payload#>>'{fence,instance}',payload#>>'{fence,epoch}' FROM clade.device_requests
        WHERE workspace='handoff' AND payload#>>'{change,kind}'='submit' ORDER BY device",
            &[],
        )
        .unwrap();
    assert_eq!(rows.len(), 2);
    let stale = rows
        .iter()
        .find(|r| r.get::<_, Option<&str>>(3) == Some("stale_attempt"))
        .unwrap();
    let accepted = rows
        .iter()
        .find(|r| r.get::<_, Option<&str>>(2) == Some("submitted"))
        .unwrap();
    assert_ne!(stale.get::<_, &str>(0), accepted.get::<_, &str>(0));
    assert_ne!(stale.get::<_, &str>(4), accepted.get::<_, &str>(4));
    assert_eq!(stale.get::<_, &str>(5), "1");
    assert_eq!(accepted.get::<_, &str>(5), "2");
    let log: Value = db
        .query_one(
            "SELECT snapshot->'log' FROM clade.runs WHERE workspace='handoff' AND run='handoff'",
            &[],
        )
        .unwrap()
        .get(0);
    let digest = accepted.get::<_, &str>(1);
    let recorded: String = db
        .query_one(
            "SELECT details#>>'{receipt,candidate_sha256}' FROM clade.executions
        WHERE workspace='handoff' AND run='handoff' AND epoch=2 AND ended='submitted'
          AND device=$1 AND instance=$2",
            &[&accepted.get::<_, &str>(0), &accepted.get::<_, &str>(4)],
        )
        .unwrap()
        .get(0);
    assert_eq!(digest, recorded);
    let report = clade_engine::replay(&serde_json::from_value(log.clone()).unwrap()).unwrap();
    assert_eq!(report.schema, clade_engine::NETWORK_SCHEMA);
    let clade_engine::Phase::Submitted { head } = report.state else {
        panic!("missing accepted candidate")
    };
    assert_eq!(head.as_str(), format!("candidate-{digest}"));
    let events = log["events"].as_array().unwrap();
    let claims: Vec<_> = events
        .iter()
        .filter(|e| e["event"]["kind"] == "claim")
        .collect();
    assert_eq!(claims.len(), 2);
    assert_eq!(claims[0]["source"], stale.get::<_, &str>(0));
    assert_eq!(claims[1]["source"], accepted.get::<_, &str>(0));
    assert!(claims[1]["at"].as_u64().unwrap() >= claims[0]["event"]["until"].as_u64().unwrap());
    assert_eq!(events.last().unwrap()["source"], accepted.get::<_, &str>(0));
    assert_eq!(events.last().unwrap()["event"]["kind"], "submit");
    let audit = db
        .query(
            "SELECT event->>'device', result FROM clade.audit WHERE workspace='handoff'
        AND event#>>'{operation,change,kind}'='submit' ORDER BY seq",
            &[],
        )
        .unwrap();
    assert_eq!(audit.len(), 2);
    assert_eq!(audit[0].get::<_, &str>(0), stale.get::<_, &str>(0));
    assert_eq!(audit[0].get::<_, Value>(1)["error"], "stale_attempt");
    assert_eq!(audit[1].get::<_, &str>(0), accepted.get::<_, &str>(0));
    assert_eq!(audit[1].get::<_, Value>(1)["status"], "submitted");
    println!("PASS: real-time handoff, one submitted result, one stale diagnostic, v2 replay");
}
