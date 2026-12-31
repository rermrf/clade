use clade_store::{Error, Store, project};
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

fn read(path: &OsStr) -> Result<Vec<u8>, Error> {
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
    Ok(bytes)
}

fn input<T: DeserializeOwned + Serialize>(path: &OsStr) -> Result<T, Error> {
    let bytes = read(path)?;
    let shape = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    parse(&bytes, &shape)
}

fn parse<T: DeserializeOwned + Serialize>(bytes: &[u8], shape: &Value) -> Result<T, Error> {
    let value: T = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if *shape != serde_json::to_value(&value).map_err(|_| invalid())? {
        return Err(invalid());
    }
    Ok(value)
}

fn execute(args: &[OsString]) -> Result<Value, Error> {
    match args {
        [op, path] if op == "baseline" => {
            let command = input(path)?;
            Store::connect()?.baseline(command)
        }
        [op, path] if op == "publish" => {
            let command = input(path)?;
            Store::connect()?.publication(command)
        }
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

fn emit(message: Value, failed: bool) -> ExitCode {
    let write = if failed {
        writeln!(io::stderr().lock(), "{message}")
    } else {
        writeln!(io::stdout().lock(), "{message}")
    };
    if write.is_err() {
        ExitCode::FAILURE
    } else if failed {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
    }
}

fn legacy(result: Result<Value, Error>) -> ExitCode {
    let mut result = result.unwrap_or_else(Error::response);
    if result.get("error").is_some() {
        result["schema"] = json!(SCHEMA);
        emit(result, true)
    } else {
        emit(json!({"schema":SCHEMA,"result":result}), false)
    }
}

fn documents(path: &OsStr, write: bool) -> ExitCode {
    let bytes = match read(path) {
        Ok(b) => b,
        Err(e) => return legacy(Err(e)),
    };
    let Ok(shape) = serde_json::from_slice::<Value>(&bytes) else {
        return legacy(Err(invalid()));
    };
    // Only select a decoder with this projection. Decode the original bytes
    // again so duplicate fields cannot disappear into a JSON map.
    let Some(version) = shape.get("schema") else {
        return legacy((|| {
            if write {
                let request = parse(&bytes, &shape)?;
                Store::connect()?.apply(request)
            } else {
                let query = parse(&bytes, &shape)?;
                Store::connect()?.query(query)
            }
        })());
    };
    let mut message = json!({"schema":project::SCHEMA});
    if write
        && let Some(id) = shape["request_id"]
            .as_str()
            .and_then(|id| clade_engine::EventId::try_from(id.to_owned()).ok())
    {
        message["request_id"] = json!(id);
    }
    let result = (|| {
        if version == "clade.project.v2" {
            message["schema"] = version.clone();
        } else if version != project::SCHEMA {
            return Err(Error::Refused(json!({"error":"unsupported_version"})));
        }
        if write {
            let request = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
            Store::connect()?.apply_project(request)
        } else {
            let query = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
            Store::connect()?.query_project(query)
        }
    })()
    .unwrap_or_else(Error::response);
    if let Some(code) = result.get("error") {
        message["error"] =
            json!({"code":code,"ref":result.get("document"),"retry":code=="database_error"});
        for key in ["base_rev", "head", "changed_fields"] {
            if let Some(detail) = result.get(key) {
                message["error"][key] = detail.clone();
            }
        }
        emit(message, true)
    } else {
        message["result"] = result;
        emit(message, false)
    }
}

pub fn run(args: &[OsString]) -> ExitCode {
    match args {
        [op, path] if op == "apply" || op == "query" => documents(path, op == "apply"),
        _ => legacy(execute(args)),
    }
}
