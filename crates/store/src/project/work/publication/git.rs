//! The repository is an administrator-owned, isolated object cache. We never
//! check out a file, use the device's index or evaluate repository attributes.
use super::*;
use clade_engine::project::candidate::{Baseline, File, oid};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::PathBuf,
    process::{Command as Git, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(super) struct Material {
    pub base: Baseline,
    pub edits: Vec<File>,
    pub record: Value,
}
struct Repo {
    dir: PathBuf,
    end: Instant,
}
fn failure() -> Error {
    invalid("git_failed")
}
impl Repo {
    fn run(&self, args: &[&str], input: Vec<u8>) -> Result<Vec<u8>> {
        if Instant::now() >= self.end {
            return refuse("git_timeout");
        }
        let mut cmd = Git::new("git");
        cmd.current_dir(&self.dir)
            .env_clear()
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .args([
                "--no-replace-objects",
                "--literal-pathspecs",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "protocol.allow=never",
                "-c",
                "core.autocrlf=false",
            ])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for k in ["PATH", "SystemRoot", "WINDIR", "TEMP", "TMP"] {
            if let Some(v) = std::env::var_os(k) {
                cmd.env(k, v);
            }
        }
        let mut child = cmd.spawn().map_err(|_| failure())?;
        let mut stdin = child.stdin.take().ok_or_else(failure)?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(failure)?
            .take(24 * 1024 * 1024 + 1);
        let writer = thread::spawn(move || stdin.write_all(&input));
        let reader = thread::spawn(move || {
            let mut bytes = vec![];
            stdout.read_to_end(&mut bytes).map(|_| bytes)
        });
        let exit = loop {
            match child.try_wait() {
                Ok(Some(code)) => break code.success(),
                Ok(None) if Instant::now() < self.end => thread::sleep(Duration::from_millis(5)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
            }
        };
        let written = writer.join();
        let read = reader.join();
        if !exit {
            return Err(failure());
        }
        written.map_err(|_| failure())?.map_err(|_| failure())?;
        let out = read.map_err(|_| failure())?.map_err(|_| failure())?;
        require(out.len() <= 24 * 1024 * 1024, "diff_overflow")?;
        Ok(out)
    }
    fn text(&self, args: &[&str], input: Vec<u8>) -> Result<String> {
        String::from_utf8(self.run(args, input)?).map_err(|_| failure())
    }
    fn object(&self, kind: &str, content: &str) -> Result<GitOid> {
        let id = oid(kind, content.as_bytes());
        let actual = self.text(
            &["hash-object", "--no-filters", "-w", "-t", kind, "--stdin"],
            content.as_bytes().to_vec(),
        )?;
        require(actual.trim() == id.value.as_str(), "git_object_mismatch")?;
        Ok(id)
    }
    fn write_tree(&self, files: &BTreeMap<&str, &str>, expected: &str) -> Result<()> {
        let mut index = vec![];
        for (path, text) in files {
            let blob = self.object("blob", text)?;
            index.extend(format!("100644 {}\t{path}\0", blob.value.as_str()).as_bytes());
        }
        self.run(&["read-tree", "--empty"], vec![])?;
        self.run(&["update-index", "-z", "--index-info"], index)?;
        require(
            self.text(&["write-tree"], vec![])?.trim() == expected,
            "tree_mismatch",
        )
    }
}
fn key(v: &Value) -> Result<&str> {
    v["value"]
        .as_str()
        .filter(|s| sha256(s))
        .ok_or(Error::CorruptData)
}
pub(super) fn preflight(reference: &str) -> Result<()> {
    let root = PathBuf::from(crate::setting("CLADE_PUBLICATION_ROOT")?)
        .canonicalize()
        .map_err(|_| Error::Configuration)?;
    require(
        root.is_dir()
            && !root
                .join(reference)
                .try_exists()
                .map_err(|_| Error::Configuration)?,
        "cache_exists",
    )?;
    let probe = root.join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&probe).map_err(|_| Error::Configuration)?;
    std::fs::remove_dir(&probe).map_err(|_| Error::Configuration)?;
    let repo = Repo {
        dir: root,
        end: Instant::now() + Duration::from_secs(4),
    };
    repo.run(&["--version"], vec![])?;
    Ok(())
}
impl Material {
    pub(super) fn materialize(&self, request: &Value, recover: bool) -> Result<Value> {
        let root = PathBuf::from(crate::setting("CLADE_PUBLICATION_ROOT")?)
            .canonicalize()
            .map_err(|_| Error::Configuration)?;
        let reference = text(&request["reference"])?;
        require(sha256(reference), "invalid_reference")?;
        let dir = root.join(reference);
        let body = &self.record["body"];
        let base = key(&body["subject"]["base"])?;
        let tree = key(&body["candidate_tree"])?;
        let when = request["started_ms"].as_u64().ok_or(Error::CorruptData)? / 1000;
        let ident = format!("Clade <builder@clade.invalid> {when} +0000");
        let raw = format!(
            "tree {tree}\nparent {base}\nauthor {ident}\ncommitter {ident}\n\nClade change {reference}\n\nClade-Intent: {}\n",
            text(&request["intent"])?
        );
        let head = oid("commit", raw.as_bytes());
        let h = head.value.as_str();
        if !recover {
            std::fs::create_dir(&dir).map_err(|_| invalid("cache_exists"))?;
        }
        require(
            dir.canonicalize().ok().as_ref() == Some(&dir),
            "cache_unavailable",
        )?;
        let repo = Repo {
            dir,
            end: Instant::now() + Duration::from_secs(30),
        };
        if !recover {
            repo.run(
                &[
                    "init",
                    "--bare",
                    "--object-format=sha256",
                    "--initial-branch=main",
                    "--template=",
                ],
                vec![],
            )?;
            let mut files: BTreeMap<_, _> = self
                .base
                .files
                .iter()
                .map(|f| (f.path.as_str(), f.text.as_str()))
                .collect();
            repo.write_tree(&files, key(&body["base_tree"])?)?;
            require(
                repo.object("commit", &self.base.commit)?.value.as_str() == base,
                "base_mismatch",
            )?;
            for file in &self.edits {
                files.insert(&file.path, &file.text);
            }
            repo.write_tree(&files, tree)?;
            require(repo.object("commit", &raw)? == head, "commit_mismatch")?;
        }
        // Recovery never rewrites an object, even when the cache is incomplete.
        require(
            repo.text(&["cat-file", "commit", h], vec![])? == raw
                && repo.text(&["cat-file", "commit", base], vec![])? == self.base.commit,
            "commit_mismatch",
        )?;
        let actual = repo.run(
            &[
                "diff-tree",
                "-r",
                "--raw",
                "-z",
                "--no-renames",
                "--no-abbrev",
                "--no-commit-id",
                base,
                h,
            ],
            vec![],
        )?;
        let mut paths = Vec::new();
        let mut expected = Vec::new();
        for e in body["entries"].as_array().ok_or(Error::CorruptData)? {
            let path = text(&e["path"])?;
            paths.push(path);
            let (mode, old, status) = if e["op"] == "modify" {
                ("100644", key(&e["before"]["blob_oid"])?.to_owned(), "M")
            } else {
                ("000000", "0".repeat(64), "A")
            };
            let new = key(&e["after"]["blob_oid"])?;
            expected.extend_from_slice(
                format!(":{mode} 100644 {old} {new} {status}\0{path}\0").as_bytes(),
            );
        }
        require(!expected.is_empty() && actual == expected, "diff_mismatch")?;
        let diff = repo.text(
            &[
                "diff-tree",
                "-r",
                "--patch",
                "--full-index",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                "--no-commit-id",
                base,
                h,
            ],
            vec![],
        )?;
        require(!diff.is_empty() && !diff.contains('\0'), "diff_mismatch")?;
        Ok(
            json!({"head":head,"parent":body["subject"]["base"],"tree":body["candidate_tree"],"diff":body["diff_digest"],"paths":paths,
            "change":reference,"difference":diff,"raw_sha256":hash(&actual),"commit":raw,"service":request["service"]}),
        )
    }
}
