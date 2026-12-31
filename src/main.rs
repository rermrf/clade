#![forbid(unsafe_code)]

mod import;
mod online;
mod web;

use clade_engine::{Log, LogError, SCHEMA, replay};
use serde::Serialize;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::num::NonZeroU64;
use std::process::ExitCode;

const MAX_INPUT: u64 = 1024 * 1024;

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Error {
    Usage,
    ReadFailed,
    InputTooLarge,
    InvalidLog,
    #[serde(untagged)]
    Log(LogError),
}

fn number<T: std::str::FromStr>(arg: &OsStr) -> Result<T, Error> {
    arg.to_str()
        .filter(|v| v.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|v| v.parse().ok())
        .ok_or(Error::Usage)
}

enum Injection {
    Duplicate(u64),
    Delay(u64, NonZeroU64),
}

fn parse_log(bytes: &[u8]) -> Result<Log, Error> {
    // Decode from bytes first: a Value alone would discard duplicate keys.
    // Serde also accepts positional structs and object-shaped unit variants;
    // v1 only allows the named JSON shapes produced by the typed contract.
    let log: Log = serde_json::from_slice(bytes).map_err(|_| Error::InvalidLog)?;
    let input: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| Error::InvalidLog)?;
    if input != serde_json::to_value(&log).map_err(|_| Error::InvalidLog)? {
        return Err(Error::InvalidLog);
    }
    Ok(log)
}

fn run(args: &[OsString]) -> Result<String, Error> {
    if args.is_empty() {
        return Ok(format!(
            "{} {}",
            env!("CARGO_PKG_NAME"),
            env!("CARGO_PKG_VERSION")
        ));
    }
    let [command, path, options @ ..] = args else {
        return Err(Error::Usage);
    };
    if command != "replay" {
        return Err(Error::Usage);
    }
    let injection = match options {
        [] => None,
        [flag, index] if flag == "--duplicate" => Some(Injection::Duplicate(number(index)?)),
        [flag, index, ticks] if flag == "--delay" => {
            Some(Injection::Delay(number(index)?, number(ticks)?))
        }
        _ => return Err(Error::Usage),
    };
    if !fs::metadata(path).is_ok_and(|meta| meta.is_file()) {
        return Err(Error::ReadFailed);
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_INPUT + 1).read_to_end(&mut bytes))
        .map_err(|_| Error::ReadFailed)?;
    if bytes.len() as u64 > MAX_INPUT {
        return Err(Error::InputTooLarge);
    }
    let mut log = parse_log(&bytes)?;
    match injection {
        None => Ok(()),
        Some(Injection::Duplicate(index)) => log.duplicate(index),
        Some(Injection::Delay(index, ticks)) => log.delay(index, ticks),
    }
    .map_err(Error::Log)?;
    let report = replay(&log).map_err(Error::Log)?;
    serde_json::to_string(&report).map_err(|_| Error::InvalidLog)
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|s| {
        matches!(
            s.to_str(),
            Some(
                "migrate"
                    | "apply"
                    | "query"
                    | "work"
                    | "import"
                    | "reindex"
                    | "serve"
                    | "invite"
                    | "revoke"
                    | "baseline"
                    | "publish"
                    | "deliver"
                    | "device-add"
            )
        )
    }) {
        return online::run(&args);
    }
    match run(&args) {
        Ok(output) => match writeln!(io::stdout().lock(), "{output}") {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        },
        Err(error) => {
            let message = serde_json::json!({"schema": SCHEMA, "error": error});
            if writeln!(io::stderr().lock(), "{message}").is_err() {
                return ExitCode::FAILURE;
            }
            ExitCode::from(2)
        }
    }
}
