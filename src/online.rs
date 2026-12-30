use clade_store::{Error, Store};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::process::ExitCode;

const SCHEMA: &str = "clade.m1.v1";

fn invalid() -> Error {
    Error::Refused(json!({"error":"invalid_input"}))
}

fn input<T: DeserializeOwned + Serialize>(path: &OsStr) -> Result<T, Error> {
    let read_failed = || Error::Refused(json!({"error":"read_failed"}));
    let reader: Box<dyn Read> = if path == "-" {
        Box::new(io::stdin().lock())
    } else if fs::metadata(path).is_ok_and(|m| m.is_file()) {
        Box::new(File::open(path).map_err(|_| read_failed())?)
    } else {
        return Err(read_failed());
    };
    let mut bytes = Vec::new();
    reader
        .take(super::MAX_INPUT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| read_failed())?;
    if bytes.len() as u64 > super::MAX_INPUT {
        return Err(Error::Refused(json!({"error":"input_too_large"})));
    }
    let value: T = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    let shape: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if shape != serde_json::to_value(&value).map_err(|_| invalid())? {
        return Err(invalid());
    }
    Ok(value)
}

fn execute(args: &[OsString]) -> Result<Value, Error> {
    match args {
        [op, path] if op == "deliver" => Store::connect()?.deliver(input(path)?),
        [op, id, path] if op == "device-add" => {
            let device = id
                .to_str()
                .ok_or_else(invalid)?
                .to_owned()
                .try_into()
                .map_err(|_| invalid())?;
            let cap = input(path)?;
            Store::connect()?.add_device(device, cap)
        }
        [op] if op == "serve" => crate::web::serve(),
        [op, account, role] if op == "invite" => {
            let name = account
                .to_str()
                .ok_or_else(invalid)?
                .to_owned()
                .try_into()
                .map_err(|_| invalid())?;
            let role = serde_json::from_value(json!(role.to_str().ok_or_else(invalid)?))
                .map_err(|_| invalid())?;
            Store::connect()?.membership(name, Some(role))
        }
        [op, account] if op == "revoke" => {
            let name = account
                .to_str()
                .ok_or_else(invalid)?
                .to_owned()
                .try_into()
                .map_err(|_| invalid())?;
            Store::connect()?.membership(name, None)
        }
        [op, id] if op == "reindex" => {
            let request_id = id
                .to_str()
                .ok_or_else(invalid)?
                .to_owned()
                .try_into()
                .map_err(|_| invalid())?;
            Store::connect()?.apply(clade_store::Request {
                request_id,
                command: clade_store::Mutation::Reindex {},
            })
        }
        [op, dir] if op == "import" => crate::import::run(dir, None),
        [op, dir, id, digest] if op == "import" => crate::import::run(dir, Some((id, digest))),
        [op] if op == "migrate" => Store::connect()?.migrate(),
        [op, path] if op == "apply" => {
            let request = input(path)?;
            Store::connect()?.apply(request)
        }
        [op, path] if op == "query" => {
            let query = input(path)?;
            Store::connect()?.query(query)
        }
        [op, id] if op == "work" => {
            let id = id
                .to_str()
                .ok_or_else(invalid)?
                .to_owned()
                .try_into()
                .map_err(|_| invalid())?;
            Store::connect()?.work(id)
        }
        _ => Err(Error::Refused(json!({"error":"usage"}))),
    }
}

pub fn run(args: &[OsString]) -> ExitCode {
    let mut result = execute(args).unwrap_or_else(Error::response);
    let (status, write) = if result.get("error").is_some() {
        result["schema"] = json!(SCHEMA);
        (ExitCode::from(2), writeln!(io::stderr().lock(), "{result}"))
    } else {
        let report = json!({"schema":SCHEMA,"result":result});
        (ExitCode::SUCCESS, writeln!(io::stdout().lock(), "{report}"))
    };
    if write.is_err() {
        ExitCode::FAILURE
    } else {
        status
    }
}
