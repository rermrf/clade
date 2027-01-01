//! The repository is an administrator-owned, isolated object cache. We never
//! check out a file, use the device's index or evaluate repository attributes.
use super::*;
use clade_engine::project::{
    GitAlgorithm,
    baseline::preserved,
    candidate::{Baseline, FILE_MAX, File, tree_objects},
};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::PathBuf,
    process::{Command as Git, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(in crate::project::work) struct Material {
    pub base: Baseline,
    pub edits: Vec<File>,
    pub record: Value,
}
pub(in crate::project::work) struct Repo {
    format: GitAlgorithm,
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
            .env(
                "GIT_CONFIG_GLOBAL",
                if cfg!(windows) { "NUL" } else { "/dev/null" },
            )
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("LC_ALL", "C")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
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
        let id = self.format.object(kind, content.as_bytes());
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
            let blob = self.format.object("blob", text.as_bytes());
            if !self
                .dir
                .join("objects")
                .join(&blob.value.as_str()[..2])
                .join(&blob.value.as_str()[2..])
                .is_file()
            {
                self.object("blob", text)?;
            }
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
fn key(v: &Value, format: GitAlgorithm) -> Result<&str> {
    let oid: GitOid = decode(v.clone())?;
    require(oid.valid() && oid.algorithm == format, "invalid_git_oid")?;
    text(&v["value"])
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
        format: GitAlgorithm::Sha256,
        end: Instant::now() + Duration::from_secs(4),
    };
    repo.run(&["--version"], vec![])?;
    Ok(())
}
fn commit_text(request: &Value, base: &str, tree: &str) -> Result<String> {
    let reference = text(&request["reference"])?;
    let when = request["started_ms"].as_u64().ok_or(Error::CorruptData)? / 1000;
    let ident = format!("Clade <builder@clade.invalid> {when} +0000");
    let raw = format!(
        "tree {tree}\nparent {base}\nauthor {ident}\ncommitter {ident}\n\nClade change {reference}\n\nClade-Intent: {}\n",
        text(&request["intent"])?
    );
    Ok(raw)
}
impl Material {
    // Diff only the changed projection. No commit, checkout or operator repository
    // exists here. Tree and change identities are calculated over the full B.
    pub(in crate::project::work) fn preview(&self) -> Result<(String, String)> {
        let scratch = tempfile::tempdir().map_err(|_| failure())?;
        let format = self.format()?;
        let repo = Repo {
            dir: scratch.path().to_path_buf(),
            format,
            end: Instant::now() + Duration::from_secs(8),
        };
        let version = repo.text(&["--version"], vec![])?;
        repo.run(
            &[
                "init",
                "--bare",
                &format!("--object-format={}", format.name()),
                "--initial-branch=main",
                "--template=",
            ],
            vec![],
        )?;
        let tree = |set: Vec<File>| -> Result<String> {
            let oid = if set.is_empty() {
                format.object("tree", b"")
            } else {
                clade_engine::project::candidate::file_tree(&set, format, true).map_err(invalid)?
            };
            let map = set
                .iter()
                .map(|f| (f.path.as_str(), f.text.as_str()))
                .collect();
            repo.write_tree(&map, oid.value.as_str())?;
            Ok(oid.value.as_str().to_owned())
        };
        let before = tree(
            self.base
                .files
                .iter()
                .filter(|f| self.edits.iter().any(|e| e.path == f.path))
                .cloned()
                .collect(),
        )?;
        let after = tree(self.edits.clone())?;
        let patch = repo.text(
            &[
                "diff-tree",
                "-r",
                "--patch",
                "--text",
                "--full-index",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--no-renames",
                "--no-commit-id",
                &before,
                &after,
            ],
            vec![],
        )?;
        self.check_patch(&patch)?;
        require(!patch.is_empty() && patch.len() <= 65536, "diff_overflow")?;
        Ok((version.trim().to_owned(), patch))
    }
    pub(in crate::project::work) fn check_recorded(
        &self,
        request: &Value,
        receipt: &Value,
    ) -> Result<()> {
        let format = self.format()?;
        let body = &self.record["body"];
        let b = key(&body["subject"]["base"], format)?;
        let t = key(&body["candidate_tree"], format)?;
        let raw = commit_text(request, b, t)?;
        require(
            receipt["head"] == json!(format.object("commit", raw.as_bytes()))
                && receipt["commit"] == raw
                && receipt["tree"] == body["candidate_tree"]
                && receipt["parent"] == body["subject"]["base"]
                && receipt["diff"] == body["diff_digest"]
                && receipt["change"] == request["reference"],
            "commit_mismatch",
        )?;
        self.check_patch(text(&receipt["difference"])?)
    }
    pub(in crate::project::work) fn materialize(
        &self,
        request: &Value,
        recover: bool,
    ) -> Result<Value> {
        let root = PathBuf::from(crate::setting("CLADE_PUBLICATION_ROOT")?)
            .canonicalize()
            .map_err(|_| Error::Configuration)?;
        self.write_at(root, request, recover)
    }
    fn write_at(&self, root: PathBuf, request: &Value, recover: bool) -> Result<Value> {
        let reference = text(&request["reference"])?;
        require(sha256(reference), "invalid_reference")?;
        let dir = root.join(reference);
        let body = &self.record["body"];
        let format = self.format()?;
        let base = key(&body["subject"]["base"], format)?;
        let tree = key(&body["candidate_tree"], format)?;
        let raw = commit_text(request, base, tree)?;
        let head = format.object("commit", raw.as_bytes());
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
            format,
            end: Instant::now() + Duration::from_secs(30),
        };
        let native = self.record["schema"] == 2;
        if recover && native {
            repo.check_cache()?;
        }
        if !recover {
            repo.run(
                &[
                    "init",
                    "--bare",
                    &format!("--object-format={}", format.name()),
                    "--initial-branch=main",
                    "--template=",
                ],
                vec![],
            )?;
            if native {
                std::fs::write(repo.dir.join("config"), repo.config()).map_err(|_| failure())?;
                repo.check_cache()?;
            }
            let mut files: BTreeMap<_, _> = self
                .base
                .files
                .iter()
                .map(|f| (f.path.as_str(), f.text.as_str()))
                .collect();
            repo.write_tree(&files, key(&body["base_tree"], format)?)?;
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
        require(
            repo.text(&["rev-parse", "--show-object-format"], vec![])?
                .trim()
                == format.name(),
            "cache_format_mismatch",
        )?;
        if self.record["schema"] == 2 {
            let actual = PathBuf::from(
                repo.text(&["rev-parse", "--absolute-git-dir"], vec![])?
                    .trim_end(),
            )
            .canonicalize()
            .map_err(|_| failure())?;
            require(
                actual == repo.dir
                    && repo
                        .text(&["rev-parse", "--is-bare-repository"], vec![])?
                        .trim()
                        == "true",
                "cache_unavailable",
            )?;
            // diff-tree can omit unchanged subtrees. Read and hash every retained object too.
            let (_, mut objects) = closure(&self.base.files, format)?;
            let (_, target) = self.target()?;
            for (id, obj) in target {
                insert(&mut objects, id, obj)?;
            }
            repo.compare(&objects)?;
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
                (
                    "100644",
                    key(&e["before"]["blob_oid"], format)?.to_owned(),
                    "M",
                )
            } else {
                ("000000", "0".repeat(base.len()), "A")
            };
            let new = key(&e["after"]["blob_oid"], format)?;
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
                "--text",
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
        if native {
            self.check_patch(&diff)?;
            if let Some(review) = body.get("confirmation") {
                require(
                    review["patch"] == hash(diff.as_bytes())
                        && review["git"] == repo.text(&["--version"], vec![])?.trim(),
                    "stale_diff",
                )?;
            }
        }
        require(!diff.is_empty() && !diff.contains('\0'), "diff_mismatch")?;
        Ok(
            json!({"head":head,"parent":body["subject"]["base"],"tree":body["candidate_tree"],"diff":body["diff_digest"],"paths":paths,
            "change":reference,"difference":diff,"raw_sha256":hash(&actual),"commit":raw,"service":request["service"]}),
        )
    }
}

// A bounded, unfiltered byte view, independent of working-tree encodings.
pub(in crate::project::work) type Objects = BTreeMap<String, (&'static str, Vec<u8>)>;
fn insert(map: &mut Objects, id: String, obj: (&'static str, Vec<u8>)) -> Result<()> {
    if let Some(old) = map.get(&id) {
        require(*old == obj, "object_conflict")?;
    } else {
        map.insert(id, obj);
    }
    Ok(())
}
pub(in crate::project::work) fn closure(
    files: &[File],
    format: GitAlgorithm,
) -> Result<(GitOid, Objects)> {
    let mut objects = Objects::new();
    let mut pairs = Vec::new();
    for f in files {
        let id = format.object("blob", f.text.as_bytes());
        insert(
            &mut objects,
            id.value.as_str().into(),
            ("blob", f.text.as_bytes().to_vec()),
        )?;
        pairs.push((f.path.as_str(), id));
    }
    let (root, trees) = tree_objects(&pairs, format, true).map_err(invalid)?;
    for (id, bytes) in trees {
        insert(&mut objects, id.value.as_str().into(), ("tree", bytes))?;
    }
    Ok((root, objects))
}
impl Material {
    // Check the textual representation independently of Git's raw status list.
    // Replay each hunk against the approved preimage, including absent final LF.
    fn check_patch(&self, patch: &str) -> Result<()> {
        let bad = || invalid("diff_mismatch");
        let mut lines = patch.split_inclusive('\n').peekable();
        for edit in &self.edits {
            let path = &edit.path;
            require(
                lines.next() == Some(format!("diff --git a/{path} b/{path}\n").as_str()),
                "diff_mismatch",
            )?;
            let old = self
                .base
                .files
                .iter()
                .find(|f| f.path == *path)
                .map_or("", |f| f.text.as_str());
            let mut before = old.split_inclusive('\n');
            let mut next = String::new();
            let mut in_hunk = false;
            let mut line_no = 1;
            while let Some(&line) = lines.peek() {
                if line.starts_with("diff --git ") {
                    break;
                }
                lines.next();
                if let Some(header) = line.strip_prefix("@@ -") {
                    let n = header
                        .split([',', ' '])
                        .next()
                        .and_then(|s| s.parse::<usize>().ok())
                        .ok_or_else(bad)?;
                    while line_no < n {
                        next.push_str(before.next().ok_or_else(bad)?);
                        line_no += 1;
                    }
                    in_hunk = true;
                    continue;
                }
                if !in_hunk {
                    continue;
                }
                let mut text = line.get(1..).ok_or_else(bad)?;
                if lines
                    .peek()
                    .is_some_and(|v| v.starts_with("\\ No newline at end of file"))
                {
                    text = text.strip_suffix('\n').ok_or_else(bad)?;
                    lines.next();
                }
                let op = line.as_bytes()[0];
                if op == b' ' || op == b'-' {
                    require(before.next() == Some(text), "diff_mismatch")?;
                    line_no += 1;
                }
                if op == b' ' || op == b'+' {
                    next.push_str(text);
                }
            }
            next.extend(before);
            require(in_hunk && next == edit.text, "diff_mismatch")?;
        }
        require(lines.next().is_none(), "diff_mismatch")
    }
    fn format(&self) -> Result<GitAlgorithm> {
        match self.record["schema"].as_u64() {
            Some(1) => Ok(GitAlgorithm::Sha256),
            Some(2) => decode(self.record["body"]["baseline"]["format"].clone()),
            _ => refuse("unsupported_version"),
        }
    }
    fn target(&self) -> Result<(GitOid, Objects)> {
        let mut files = self.base.files.clone();
        for edit in &self.edits {
            if let Some(old) = files.iter_mut().find(|f| f.path == edit.path) {
                old.text.clone_from(&edit.text);
            } else {
                files.push(edit.clone());
            }
        }
        let pair = closure(&files, self.format()?)?;
        require(
            json!(pair.0) == self.record["body"]["candidate_tree"],
            "tree_mismatch",
        )?;
        Ok(pair)
    }
    pub(super) fn target_sha256(&self) -> Result<String> {
        let (tree, objects) = self.target()?;
        Ok(hash(&objects[tree.value.as_str()].1))
    }
}
impl Repo {
    fn config(&self) -> &'static str {
        match self.format {
            GitAlgorithm::Sha1 => "[core]\n\tbare = true\n\trepositoryformatversion = 0\n",
            GitAlgorithm::Sha256 => {
                "[core]\n\tbare = true\n\trepositoryformatversion = 1\n[extensions]\n\tobjectformat = sha256\n"
            }
        }
    }
    fn check_cache(&self) -> Result<()> {
        let bad = || invalid("cache_unavailable");
        for name in [
            ".git",
            "commondir",
            "config.worktree",
            "objects/info/alternates",
            "objects/info/http-alternates",
            "info/attributes",
        ] {
            if self.dir.join(name).try_exists().map_err(|_| bad())? {
                return Err(bad());
            }
        }
        // No redirection through object fanout, pack directories or local config.
        require(self.dir.join("HEAD").is_file(), "cache_unavailable")?;
        let mut dirs = vec![self.dir.clone()];
        let mut remaining = 40000usize;
        while let Some(dir) = dirs.pop() {
            for item in std::fs::read_dir(&dir).map_err(|_| bad())? {
                remaining = remaining.checked_sub(1).ok_or_else(bad)?;
                let path = item.map_err(|_| bad())?.path();
                let meta = path.symlink_metadata().map_err(|_| bad())?;
                if meta.is_symlink() || !(meta.is_dir() || meta.is_file()) {
                    return Err(bad());
                }
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if meta.file_attributes() & 0x400 != 0 {
                        return Err(bad());
                    }
                }
                if meta.is_dir() {
                    dirs.push(path);
                }
            }
        }
        let config = self.dir.join("config");
        if config.metadata().map_err(|_| bad())?.len() != self.config().len() as u64
            || std::fs::read(config).map_err(|_| bad())? != self.config().as_bytes()
        {
            return Err(bad());
        }
        Ok(())
    }
    fn batch(&self, ids: &[&str]) -> Result<Vec<Vec<u8>>> {
        let mut result = vec![];
        // Bound both the subprocess output and the number of records.
        for chunk in ids.chunks(16) {
            let output = self.run(
                &["cat-file", "--batch"],
                (chunk.join("\n") + "\n").into_bytes(),
            )?;
            let mut rest = &output[..];
            for id in chunk {
                let end = rest.iter().position(|b| *b == b'\n').ok_or_else(failure)?;
                let header = std::str::from_utf8(&rest[..end]).map_err(|_| failure())?;
                let mut meta = header.split(' ');
                require(meta.next() == Some(*id), "object_conflict")?;
                let kind = meta.next().ok_or_else(failure)?;
                let len = meta
                    .next()
                    .and_then(|v| v.parse::<usize>().ok())
                    .ok_or_else(failure)?;
                require(len <= FILE_MAX && meta.next().is_none(), "invalid_file")?;
                rest = &rest[end + 1..];
                require(
                    rest.get(len) == Some(&b'\n')
                        && self.format.object(kind, &rest[..len]).value.as_str() == *id,
                    "object_conflict",
                )?;
                result.push(rest[..len].to_vec());
                rest = &rest[len + 1..];
            }
            require(rest.is_empty(), "object_conflict")?;
        }
        Ok(result)
    }
    fn compare(&self, objects: &Objects) -> Result<()> {
        let ids: Vec<_> = objects.keys().map(String::as_str).collect();
        for ((kind, expected), actual) in objects.values().zip(self.batch(&ids)?) {
            require(
                *expected == actual && matches!(*kind, "blob" | "tree"),
                "object_conflict",
            )?;
        }
        Ok(())
    }
    pub(in crate::project::work) fn read_source(
        base: &GitOid,
        max_bytes: usize,
    ) -> Result<Baseline> {
        require(base.valid(), "invalid_git_oid")?;
        let dir = PathBuf::from(crate::setting("CLADE_BASELINE_REPO")?)
            .canonicalize()
            .map_err(|_| Error::Configuration)?;
        Self::read_at(dir, base, max_bytes)
    }
    fn read_at(dir: PathBuf, base: &GitOid, max_bytes: usize) -> Result<Baseline> {
        let repo = Self {
            dir,
            end: Instant::now() + Duration::from_secs(30),
            format: base.algorithm,
        };
        require(
            repo.text(&["rev-parse", "--show-object-format"], vec![])?
                .trim()
                == base.algorithm.name(),
            "repository_mismatch",
        )?;
        let gitdir = PathBuf::from(
            repo.text(&["rev-parse", "--absolute-git-dir"], vec![])?
                .trim_end(),
        )
        .canonicalize()
        .map_err(|_| failure())?;
        require(
            (gitdir == repo.dir || gitdir == repo.dir.join(".git"))
                && !gitdir
                    .join("objects/info/alternates")
                    .try_exists()
                    .map_err(|_| failure())?,
            "repository_mismatch",
        )?;
        let b = base.value.as_str();
        let commit = repo.text(&["cat-file", "commit", b], vec![])?;
        require(
            commit.len() <= FILE_MAX && repo.format.object("commit", commit.as_bytes()) == *base,
            "baseline_mismatch",
        )?;
        let list = repo.text(&["ls-tree", "-rlz", b], vec![])?;
        let mut size = 0usize;
        let mut rows = vec![];
        for item in list.split_terminator('\0') {
            let (meta, path) = item.split_once('\t').ok_or_else(failure)?;
            let mut fields = meta
                .strip_prefix("100644 blob ")
                .ok_or_else(|| invalid("invalid_mode"))?
                .split_ascii_whitespace();
            let id = fields.next().ok_or_else(failure)?;
            let len = fields
                .next()
                .and_then(|n| n.parse::<usize>().ok())
                .ok_or_else(failure)?;
            require(
                len <= FILE_MAX && rows.len() < 1024 && preserved(path),
                "invalid_file",
            )?;
            size += len;
            require(size <= max_bytes, "baseline_overflow")?;
            rows.push((path, id, len));
        }
        rows.sort_unstable();
        let data = repo.batch(&rows.iter().map(|r| r.1).collect::<Vec<_>>())?;
        let mut files = vec![];
        for ((path, id, len), bytes) in rows.into_iter().zip(data) {
            require(
                bytes.len() == len && repo.format.object("blob", &bytes).value.as_str() == id,
                "object_conflict",
            )?;
            files.push(File {
                path: path.into(),
                text: String::from_utf8(bytes).map_err(|_| invalid("invalid_file"))?,
            });
        }
        let (tree, objects) = closure(&files, repo.format)?;
        require(
            commit.starts_with(&format!("tree {}\n", tree.value.as_str())),
            "tree_mismatch",
        )?;
        repo.compare(&objects)?;
        Ok(Baseline {
            files,
            commit,
            model_image: String::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clade_engine::project::{
        Budgets, FileOp, LockInput, Toolchain, WriteRule,
        baseline::BaselineRef,
        candidate::{EDITOR, EditPlan, Edits, TEST, component, difference},
    };

    #[test]
    #[ignore = "requires local 62ca0ce Git objects and Git plumbing"]
    fn original_native_tree_survives_device_loss() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let b: GitOid =
            decode(json!({"algorithm":"sha1","value":"62ca0ce74730c6448dd3e7a398d3846b964cd7e2"}))
                .unwrap();
        let mut source = Repo::read_at(dir, &b, 4194304).unwrap();
        source.model_image = hash(b"editor");
        let (snapshot, manifest) = BaselineRef::create(
            "audit".to_owned().try_into().unwrap(),
            "clade".to_owned().try_into().unwrap(),
            "original".to_owned().try_into().unwrap(),
            b.clone(),
            &source,
            hash(b"retention"),
        )
        .unwrap();
        let lock = manifest.iter().find(|f| f.path == "Cargo.lock").unwrap();
        let edits = Edits {
            test: TEST.to_owned().try_into().unwrap(),
            edits: vec![
                File {
                    path: "audit.txt".into(),
                    text: "new\n".into(),
                },
                File {
                    path: "compose.yaml".into(),
                    text: format!(
                        "{}\n# isolated test\n",
                        source
                            .files
                            .iter()
                            .find(|f| f.path == "compose.yaml")
                            .unwrap()
                            .text
                    ),
                },
            ],
        };
        let mut plan = EditPlan {
            base: b.clone(),
            base_tree: snapshot.base_tree.clone(),
            snapshot: Some(snapshot.clone()),
            allowed_reads: edits.edits.iter().map(|f| f.path.clone()).collect(),
            writes: edits
                .edits
                .iter()
                .zip([FileOp::Add, FileOp::Modify])
                .map(|(f, op)| WriteRule {
                    path: f.path.clone(),
                    ops: vec![op],
                })
                .collect(),
            toolchain: Toolchain {
                processors: None,
                image_digest: hash(b"test"),
                tools: vec![component(TEST), component(EDITOR)],
                lock_inputs: vec![LockInput {
                    path: lock.path.clone(),
                    sha256: lock.sha256.clone(),
                }],
            },
            model_image: source.model_image.clone(),
            budget: Budgets {
                seconds: 60,
                attempts: 1,
                files: 2,
                bytes: 16384,
            },
        };
        let (t, d, entries) = difference(&plan, &source, &edits, "clade").unwrap();
        plan.writes[0].path = ".gitignore".into();
        assert_eq!(plan.verify(&source), Err("path_denied"));
        let record = json!({"schema":2,"body":{"subject":{"base":b},"baseline":snapshot,"base_tree":snapshot.base_tree,"candidate_tree":t,"diff_digest":d,"entries":entries}});
        let m = Material {
            base: source,
            edits: edits.edits,
            record,
        };
        let request = json!({"reference":hash(b"synthetic"),"intent":hash(b"intent"),"service":"test","started_ms":1710000000000u64});
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let h = m.write_at(root.clone(), &request, false).unwrap();
        assert_eq!(m.write_at(root.clone(), &request, true).unwrap(), h);
        let repo = Repo {
            dir: root.join(request["reference"].as_str().unwrap()),
            end: Instant::now() + Duration::from_secs(30),
            format: b.algorithm,
        };
        let id = h["head"]["value"].as_str().unwrap();
        let parents = repo
            .text(&["rev-list", "--parents", "-1", id], vec![])
            .unwrap();
        assert_eq!(parents.trim(), format!("{} {}", id, b.value.as_str()));
        assert_eq!(
            repo.text(&["rev-parse", &format!("{id}^{{tree}}")], vec![])
                .unwrap()
                .trim(),
            t.value.as_str()
        );
        assert_eq!(
            repo.text(
                &["diff", "--no-renames", "--full-index", b.value.as_str(), id],
                vec![]
            )
            .unwrap(),
            h["difference"]
        );
        assert_eq!(h["diff"], d);
        println!("isolated native H={id} T={} D={d}", t.value.as_str());
        // An unchanged, hidden blob is not touched by diff-tree, but must still exist.
        let header = repo.dir.join("HEAD");
        std::fs::rename(&header, repo.dir.join("detached")).unwrap();
        assert!(m.write_at(root.clone(), &request, true).is_err());
        std::fs::rename(repo.dir.join("detached"), &header).unwrap();
        let oid = manifest
            .iter()
            .find(|f| f.path == ".gitignore")
            .unwrap()
            .blob_oid
            .value
            .as_str();
        let blob = repo.dir.join("objects").join(&oid[..2]).join(&oid[2..]);
        std::fs::rename(&blob, repo.dir.join("quarantined")).unwrap();
        assert!(m.write_at(root.clone(), &request, true).is_err());
        std::fs::create_dir_all(repo.dir.join("objects/info")).unwrap();
        let alternate = repo.dir.join("objects/info/alternates");
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.git/objects");
        std::fs::write(&alternate, source.to_str().unwrap()).unwrap();
        assert!(m.write_at(root.clone(), &request, true).is_err());
        std::fs::remove_file(alternate).unwrap();
        std::fs::rename(repo.dir.join("quarantined"), &blob).unwrap();
        std::fs::create_dir_all(repo.dir.join("info")).unwrap();
        std::fs::write(repo.dir.join("info/attributes"), "* -diff\n").unwrap();
        assert!(m.write_at(root, &request, true).is_err());
        assert!(m.check_patch("Binary files differ\n").is_err());
    }
}
