//! No host database libraries or shell interpolation. The SDK runs offline
//! in an explicitly selected local Compose container, with bounded stdio.
use serde_json::Value;
use std::{
    env,
    io::{Read, Write},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub fn request(input: Value) -> Option<Value> {
    request_until(input, None)
}

pub(crate) fn request_until(input: Value, deadline: Option<Instant>) -> Option<Value> {
    let id = env::var("CLADE_LANCE_CONTAINER").ok()?;
    if id.len() != 64 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    // The Docker context can be changed globally. Do not send private tokens
    // to a TCP/SSH daemon; pin the local endpoint used for this request.
    let endpoint = match env::var("CLADE_DOCKER_ENDPOINT") {
        Ok(v) => v,
        Err(env::VarError::NotPresent) => String::from_utf8(docker(
            &[
                "context",
                "inspect",
                "--format",
                "{{.Endpoints.docker.Host}}",
            ],
            None,
            deadline,
        )?)
        .ok()?,
        Err(_) => return None,
    };
    let host = endpoint.trim();
    if !(host.starts_with("npipe:////./pipe/") || host.starts_with("unix:///")) {
        return None;
    }
    let reply = docker(
        &[
            "--host",
            host,
            "exec",
            "-i",
            &id,
            "timeout",
            if deadline.is_some() { "2" } else { "45" },
            "node",
            "-e",
            include_str!("../../../infra/lance/bridge.cjs"),
        ],
        Some(input),
        deadline,
    )?;
    serde_json::from_slice(&reply).ok()
}

fn docker(args: &[&str], input: Option<Value>, deadline: Option<Instant>) -> Option<Vec<u8>> {
    let until = deadline.unwrap_or_else(|| Instant::now() + Duration::from_secs(50));
    if Instant::now() >= until {
        return None;
    }
    let mut child = Command::new("docker")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    let mut stdout = child.stdout.take()?.take(65537);
    let writer = thread::spawn(move || {
        let Some(input) = input else { return Some(()) };
        let data = serde_json::to_vec(&input).ok()?;
        stdin.write_all(&data).ok()
    });
    let reader = thread::spawn(move || {
        let mut result = vec![];
        stdout.read_to_end(&mut result).ok()?;
        Some(result)
    });
    let success = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    writer.join().ok()??;
    let data = reader.join().ok()??;
    if !success || data.len() > 65536 {
        return None;
    }
    Some(data)
}
