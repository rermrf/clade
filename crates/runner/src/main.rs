#![forbid(unsafe_code)]
use clade_engine::device::Capability;
use clade_runner::Client;
use std::{env, path::PathBuf, process::ExitCode, time::Duration};

fn setting(key: &str) -> Result<String, &'static str> {
    env::var(key).map_err(|_| "missing_configuration")
}

async fn run() -> Result<(), &'static str> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [action, path] = args.as_slice() else {
        return Err("usage");
    };
    if action != "once" && action != "watch" {
        return Err("usage");
    }
    if std::fs::metadata(path)
        .map_err(|_| "invalid_capability")?
        .len()
        > 4096
    {
        return Err("invalid_capability");
    }
    let cap: Capability =
        serde_json::from_slice(&std::fs::read(path).map_err(|_| "invalid_capability")?)
            .map_err(|_| "invalid_capability")?;
    let client = Client::new(
        setting("CLADE_DEVICE_PORT")?
            .parse()
            .map_err(|_| "invalid_port")?,
        setting("CLADE_DEVICE_TOKEN")?,
    )?;
    let repo = PathBuf::from(setting("CLADE_DEVICE_REPO")?);
    let root = PathBuf::from(setting("CLADE_DEVICE_ROOT")?);
    let host = setting("CLADE_DOCKER_ENDPOINT")?;
    let network = env::var("CLADE_MODEL_NETWORK").ok();
    let mut failures = 0;
    loop {
        let attempt = client
            .once(&cap, &repo, &root, &host, network.as_deref())
            .await;
        let delay = match attempt {
            Ok(result) => {
                if result["idle"] != true || action == "once" {
                    println!("{result}");
                }
                if action == "once" {
                    return Ok(());
                }
                failures = 0;
                5
            }
            Err(error) if action == "once" => return Err(error),
            Err("interrupted") => return Ok(()),
            Err(error @ ("device_busy" | "lease_lost" | "timeout")) => {
                if error != "device_busy" {
                    eprintln!("{}", serde_json::json!({"task_error":error}));
                }
                failures = 0;
                5
            }
            Err("transport_error") if failures < 5 => {
                failures += 1;
                1u64 << failures
            }
            Err(error) => return Err(error),
        };
        tokio::select! {_=tokio::time::sleep(Duration::from_secs(delay))=>{},_=tokio::signal::ctrl_c()=>return Ok(())}
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => {
            eprintln!("{}", serde_json::json!({"error":code}));
            ExitCode::from(2)
        }
    }
}
