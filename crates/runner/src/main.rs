#![forbid(unsafe_code)]
mod experiment;
use clade_engine::device::Capability;
use clade_runner::Client;
use std::{env, path::PathBuf, process::ExitCode, time::Duration};

fn setting(key: &str) -> Result<String, &'static str> {
    env::var(key).map_err(|_| "missing_configuration")
}

async fn run() -> Result<(), &'static str> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.len() == 1 && args[0] == "experiment-verify" {
        return experiment::verify(false).await;
    }
    if args.len() == 1 && args[0] == "delivery-verify" {
        return experiment::verify(true).await;
    }
    if args.len() == 1 && args[0] == "experiment-processors" {
        return experiment::processors(setting("CLADE_TEST_IMAGE")?);
    }
    if args.len() == 1 && args[0] == "experiment-contract" {
        use clade_engine::device::context::agent::v2::{self, experiment};
        println!(
            "{}",
            serde_json::json!({"client":experiment::client_hash(),"model":experiment::MODEL,"endpoint":experiment::ROUTE,"task":experiment::TASK,"schema":v2::schema(),"developer":[v2::BASE,v2::DEV],"image":v2::IMAGE})
        );
        return Ok(());
    }
    if let [op, instance, id] = args.as_slice()
        && op == "discard-created"
    {
        clade_runner::discard_created(
            &setting("CLADE_DOCKER_ENDPOINT")?,
            instance.to_str().ok_or("invalid_instance")?,
            id.to_str().ok_or("invalid_instance")?,
        )
        .await?;
        println!("{{\"discarded\":true}}");
        return Ok(());
    }
    let [action, path] = args.as_slice() else {
        return Err("usage");
    };
    if action != "agent-once"
        && action != "processed-once"
        && action != "native-once"
        && action != "once"
        && action != "watch"
        && action != "context"
    {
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
    if action == "context" {
        let result = tokio::task::spawn_blocking(move || client.context_once(&cap))
            .await
            .map_err(|_| "client_failed")??;
        println!("{result}");
        return Ok(());
    }
    let registered = cap.model.as_str() == clade_engine::project::processor::MODEL;
    if registered != (action == "processed-once" || action == "agent-once") {
        return Err("invalid_editor");
    }
    let client = if action == "agent-once" {
        client.agent_snapshot()
    } else if registered {
        client.native_snapshot()
    } else if action == "native-once" {
        if cap.model.as_str() != clade_engine::project::candidate::EDITOR {
            return Err("invalid_editor");
        }
        client.native_snapshot()
    } else {
        client
    };
    let repo = PathBuf::from(setting("CLADE_DEVICE_REPO")?);
    let root = PathBuf::from(setting("CLADE_DEVICE_ROOT")?);
    let host = setting("CLADE_DOCKER_ENDPOINT")?;
    let network = env::var("CLADE_MODEL_NETWORK").ok();
    let mut failures = 0;
    loop {
        let attempt =
            if registered || cap.model.as_str() == clade_engine::project::candidate::EDITOR {
                client
                    .candidate_once(
                        &cap,
                        &repo,
                        &root,
                        &host,
                        setting("CLADE_MODEL_IMAGE")?,
                        setting("CLADE_TEST_IMAGE")?,
                    )
                    .await
            } else {
                client
                    .once(&cap, &repo, &root, &host, network.as_deref())
                    .await
            };
        let delay = match attempt {
            Ok(result) => {
                if result["idle"] != true || action != "watch" {
                    println!("{result}");
                }
                if action != "watch" {
                    return Ok(());
                }
                failures = 0;
                5
            }
            Err(error) if action != "watch" => return Err(error),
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
