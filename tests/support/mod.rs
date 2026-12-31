use postgres::{Client, NoTls};
use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Barrier;

pub const IDEA: &str = include_str!("../../fixtures/m1/idea.json");
pub const DESIGN: &str = include_str!("../../fixtures/m1/design.json");
pub const PLAN: &str = include_str!("../../fixtures/m1/plan.json");
pub const START: &str = include_str!("../../fixtures/m1/start.json");

pub fn parse(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn env(key: &str) -> String {
    std::env::var(format!("CLADE_M1_TEST_{key}")).expect("use tests/postgres/check.ps1 -M1")
}

pub fn connect(db: &str) -> Client {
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
pub struct Cli {
    pub workspace: &'static str,
    pub db: &'static str,
    pub profile: &'static str,
}

impl Cli {
    pub fn new(workspace: &'static str) -> Self {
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

    pub fn call(&self, args: &[&str], input: Option<Value>) -> Value {
        self.call_with(args, input, &[])
    }
    pub fn call_with(&self, args: &[&str], input: Option<Value>, envs: &[(&str, &str)]) -> Value {
        let (success, message) = self.invoke(args, input, envs);
        assert_eq!(message["schema"], "clade.m1.v1");
        if success {
            message["result"].clone()
        } else {
            message
        }
    }

    pub fn invoke(
        &self,
        args: &[&str],
        input: Option<Value>,
        envs: &[(&str, &str)],
    ) -> (bool, Value) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_clade"))
            .envs(envs.iter().copied())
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
        if success {
            assert!(output.stderr.is_empty());
        } else {
            assert_eq!(output.status.code(), Some(2));
            assert!(output.stdout.is_empty());
        }
        (success, message)
    }

    pub fn apply(&self, v: Value) -> Value {
        self.call(&["apply", "-"], Some(v))
    }
    pub fn query(&self, v: Value) -> Value {
        self.call(&["query", "-"], Some(v))
    }
    pub fn work(&self, id: &str) -> Value {
        self.call(&["work", id], None)
    }
    pub fn ok(&self, id: &str) -> Value {
        let v = self.work(id);
        assert!(
            v.get("error").is_none() && v.get("idle").is_none(),
            "{id}: {v}"
        );
        v
    }
    pub fn setup(&self) {
        for text in [IDEA, DESIGN, PLAN] {
            let result = self.apply(parse(text));
            assert_eq!(result["document"]["revision"], 1, "{result}");
        }
        assert_eq!(self.ok("review")["simulated_approval"]["generation"], 1);
        let result = self.apply(parse(START));
        assert_eq!(result["status"], "ready", "{result}");
    }
}

pub fn race<T: Send>(left: impl FnOnce() -> T + Send, right: impl FnOnce() -> T + Send) -> [T; 2] {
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
