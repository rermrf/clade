use clade_store::{Error, Mutation, Request, SourceFile, Store};
use serde_json::{Value, json};
use std::{ffi::OsStr, fs, io::Read, path::Path};

fn problem(code: &str) -> Error {
    Error::Refused(json!({"error":code}))
}
fn read_error(_: std::io::Error) -> Error {
    problem("read_failed")
}

fn scan(
    path: &Path,
    prefix: &str,
    files: &mut Vec<SourceFile>,
    remaining: &mut u64,
    entries: &mut usize,
) -> Result<(), Error> {
    let metadata = fs::symlink_metadata(path).map_err(read_error)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(problem("invalid_path"));
        }
    }
    if metadata.is_symlink() || prefix.len() > 512 || prefix.split('/').count() > 16 {
        return Err(problem("invalid_path"));
    }
    if metadata.is_dir() {
        for entry in fs::read_dir(path).map_err(read_error)? {
            *entries += 1;
            if *entries > 2048 {
                return Err(problem("invalid_batch"));
            }
            let entry = entry.map_err(read_error)?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| problem("invalid_path"))?;
            let relative = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            scan(&entry.path(), &relative, files, remaining, entries)?;
        }
    } else if metadata.is_file() && prefix.ends_with(".md") {
        let mut bytes = Vec::new();
        fs::File::open(path)
            .map_err(read_error)?
            .take(65537)
            .read_to_end(&mut bytes)
            .map_err(read_error)?;
        if files.len() >= 64 || bytes.len() > 65536 || bytes.len() as u64 > *remaining {
            return Err(problem("input_too_large"));
        }
        *remaining -= bytes.len() as u64;
        let body = String::from_utf8(bytes).map_err(|_| problem("invalid_text"))?;
        files.push(SourceFile {
            path: prefix.to_owned(),
            body,
        });
    }
    Ok(())
}

pub fn run(dir: &OsStr, confirm: Option<(&OsStr, &OsStr)>) -> Result<Value, Error> {
    let mut files = Vec::new();
    let mut remaining = crate::MAX_INPUT;
    scan(Path::new(dir), "", &mut files, &mut remaining, &mut 0)?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let mut store = Store::connect()?;
    if let Some((id, digest)) = confirm {
        let request_id = id
            .to_str()
            .ok_or_else(|| problem("invalid_input"))?
            .to_owned()
            .try_into()
            .map_err(|_| problem("invalid_input"))?;
        let digest = digest
            .to_str()
            .ok_or_else(|| problem("invalid_input"))?
            .to_owned();
        store.apply(Request {
            request_id,
            command: Mutation::Import { files, digest },
        })
    } else {
        store.preview(&files)
    }
}
