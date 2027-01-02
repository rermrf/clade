use super::*;
use crate::worktree::git;
use clade_engine::{
    fixed::covers,
    project::{
        FileOp, GitOid,
        candidate::{FILE_MAX, File, check_paths, portable, tree_objects},
    },
};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::PathBuf,
};

type Files = BTreeMap<String, String>;
pub(super) struct Snapshot {
    pub dir: PathBuf,
    original: Files,
    expected: Files,
}
fn check(path: &Path, dir: bool) -> Result<()> {
    let m = path.symlink_metadata().map_err(|_| "missing_file")?;
    if m.is_symlink()
        || (if dir {
            !m.is_dir()
        } else {
            !m.is_file() || m.len() > FILE_MAX as u64
        })
    {
        return Err("unsafe_file");
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Stable Rust on Windows does not expose nlink. Ask the local
        // filesystem for link names; fail closed on unsupported volumes.
        if !dir {
            let system = std::env::var_os("SystemRoot").ok_or("unsafe_file")?;
            let result =
                std::process::Command::new(PathBuf::from(system).join("System32/fsutil.exe"))
                    .args(["hardlink", "list"])
                    .arg(path)
                    .env_clear()
                    .output()
                    .map_err(|_| "unsafe_file")?;
            if !result.status.success()
                || result
                    .stdout
                    .split(|&b| b == b'\n')
                    .filter(|line| !line.is_empty())
                    .count()
                    != 1
            {
                return Err("unsafe_file");
            }
        }
        if m.file_attributes() & 0x400 != 0 {
            return Err("unsafe_file");
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if !dir && (m.mode() & 0o7777 != 0o644 || m.nlink() != 1) {
            return Err("unsafe_file");
        }
    }
    Ok(())
}
fn write(dir: &Path, path: &str, text: &str, create: bool) -> Result<()> {
    let mut dest = dir.to_path_buf();
    let mut parts = path.split('/');
    let name = parts.next_back().ok_or("unsafe_path")?;
    check(&dest, true)?;
    for part in parts {
        dest.push(part);
        if !dest.try_exists().map_err(|_| "unsafe_path")? {
            fs::create_dir(&dest).map_err(|_| "invalid_root")?;
        }
        check(&dest, true)?;
    }
    dest.push(name);
    // Never truncate an existing inode: even an unexpected hard link cannot
    // redirect a write outside the private instance.
    if !create {
        check(&dest, false)?;
        fs::remove_file(&dest).map_err(|_| "invalid_file")?;
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&dest)
        .map_err(|_| "invalid_file")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o644))
            .map_err(|_| "invalid_file")?;
    }
    file.write_all(text.as_bytes()).map_err(|_| "invalid_file")
}
fn scan(root: &Path, dir: &Path, expected: &Files, out: &mut Files) -> Result<()> {
    check(dir, true)?;
    for item in fs::read_dir(dir).map_err(|_| "unsafe_file")? {
        let path = item.map_err(|_| "unsafe_file")?.path();
        let rel = path
            .strip_prefix(root)
            .map_err(|_| "invalid_path")?
            .to_str()
            .ok_or("unsafe_path")?
            .replace(std::path::MAIN_SEPARATOR, "/");
        if expected.keys().any(|k| k.starts_with(&format!("{rel}/"))) {
            scan(root, &path, expected, out)?;
            continue;
        }
        let wanted = expected.get(&rel).ok_or("unexpected_changes")?;
        check(&path, false)?;
        let mut text = String::new();
        fs::File::open(&path)
            .and_then(|f| f.take(FILE_MAX as u64 + 1).read_to_string(&mut text))
            .map_err(|_| "invalid_file")?;
        if &text != wanted || out.insert(rel, text).is_some() {
            return Err("unexpected_changes");
        }
    }
    Ok(())
}
impl Snapshot {
    pub async fn prepare(
        repo: &Path,
        root: &Path,
        fence: &Fence,
        plan: &EditPlan,
        parts: &[Part],
    ) -> Result<Self> {
        Self::export(repo, root, fence.instance.as_str(), plan, parts, None).await
    }
    // Authenticate B and H independently. Only changed preimages are needed
    // to recompute D, and none of those bytes enter the compiler input.
    async fn verify_delta(
        repo: &Path,
        plan: &EditPlan,
        grant: &clade_engine::project::processor::CheckGrant,
        pairs: &[(&str, GitOid)],
        compiled: &Files,
        expected: &str,
    ) -> Result<()> {
        let snapshot = plan.snapshot.as_ref().ok_or("baseline_required")?;
        let format = plan.format();
        let base = plan.base.value.as_str();
        let commit = git(repo, &["cat-file", "commit", base]).await?;
        if format.object("commit", &commit) != plan.base
            || hash(&commit) != snapshot.commit_sha256
            || !commit.starts_with(format!("tree {}\n", plan.base_tree.value.as_str()).as_bytes())
        {
            return Err("baseline_mismatch");
        }
        let raw = git(repo, &["ls-tree", "-r", "-z", base]).await?;
        let mut roots = Vec::new();
        let mut changed = pairs
            .iter()
            .map(|(p, k)| (*p, k))
            .collect::<BTreeMap<_, _>>();
        let mut before = Vec::new();
        for entry in raw.split(|&b| b == 0).filter(|e| !e.is_empty()) {
            let (meta, path) = std::str::from_utf8(entry)
                .map_err(|_| "invalid_tree")?
                .split_once('\t')
                .ok_or("invalid_tree")?;
            let key = GitOid {
                algorithm: format,
                value: meta
                    .strip_prefix("100644 blob ")
                    .ok_or("invalid_mode")?
                    .to_string()
                    .try_into()?,
            };
            if !key.valid() {
                return Err("invalid_tree");
            }
            if *changed.get(path).ok_or("diff_mismatch")? == &key {
                changed.remove(path);
            } else {
                if !compiled.contains_key(path)
                    || !plan
                        .writes
                        .iter()
                        .any(|w| w.path == path && w.ops.contains(&FileOp::Modify))
                {
                    return Err("path_denied");
                }
                let bytes = git(repo, &["cat-file", "blob", key.value.as_str()]).await?;
                if bytes.len() > FILE_MAX || format.object("blob", &bytes) != key {
                    return Err("baseline_mismatch");
                }
                before.push(File {
                    path: path.into(),
                    text: String::from_utf8(bytes).map_err(|_| "invalid_file")?,
                });
            }
            roots.push((path, key));
        }
        if tree_objects(&roots, format, true)?.0 != plan.base_tree {
            return Err("baseline_mismatch");
        }
        let mut after = vec![];
        for path in changed.keys().copied() {
            let op = if before.iter().any(|f| f.path == path) {
                FileOp::Modify
            } else {
                FileOp::Add
            };
            if !covers(&plan.allowed_reads, path)
                || !plan
                    .writes
                    .iter()
                    .any(|w| w.path == path && w.ops.contains(&op))
            {
                return Err("path_denied");
            }
            after.push(File {
                path: path.into(),
                text: compiled.get(path).ok_or("diff_mismatch")?.clone(),
            });
        }
        plan.validate(&after.iter().map(Upload::from).collect::<Vec<_>>())?;
        let (actual, _) = clade_engine::project::candidate::difference_digest(
            plan,
            &before,
            &after,
            snapshot.repo_id.as_str(),
            &grant.tree,
        )?;
        if actual != expected {
            return Err("diff_mismatch");
        }
        if grant
            .assertions
            .iter()
            .any(|(p, h)| compiled.get(p).is_none_or(|t| hash(t.as_bytes()) != *h))
        {
            return Err("assertion_mismatch");
        }
        Ok(())
    }
    pub(super) async fn export(
        repo: &Path,
        root: &Path,
        id: &str,
        plan: &EditPlan,
        parts: &[Part],
        target: Option<&clade_engine::project::processor::CheckGrant>,
    ) -> Result<Self> {
        check(root, true)?;
        check(repo, true)?;
        let repo = repo.canonicalize().map_err(|_| "invalid_repo")?;
        let root = root.canonicalize().map_err(|_| "invalid_root")?;
        if uuid::Uuid::parse_str(id)
            .map_err(|_| "invalid_instance")?
            .to_string()
            != id
            || root.starts_with(&repo)
            || repo.starts_with(&root)
            || !plan.base.valid()
            || !plan.base_tree.valid()
        {
            return Err("invalid_checkout");
        }
        let format = plan.format();
        if let Some(r) = &plan.snapshot
            && (r.schema != 2
                || r.base != plan.base
                || r.base_tree != plan.base_tree
                || git(&repo, &["rev-parse", "--show-object-format"]).await?
                    != format!("{}\n", format.name()).as_bytes())
        {
            return Err("baseline_mismatch");
        }
        let (commit_id, tree_id) =
            target.map_or((&plan.base, &plan.base_tree), |g| (&g.head, &g.tree));
        if !commit_id.valid()
            || !tree_id.valid()
            || commit_id.algorithm != format
            || tree_id.algorithm != format
        {
            return Err("invalid_checkout");
        }
        let base = commit_id.value.as_str();
        let commit = git(&repo, &["cat-file", "commit", base]).await?;
        if format.object("commit", &commit) != *commit_id
            || plan.snapshot.as_ref().is_some_and(|r| {
                target.map_or(&r.commit_sha256[..], |g| g.commit_sha256.as_str()) != hash(&commit)
            })
            || !commit.starts_with(format!("tree {}\n", tree_id.value.as_str()).as_bytes())
        {
            return Err("baseline_mismatch");
        }
        if target.is_some() {
            let raw = std::str::from_utf8(&commit).map_err(|_| "invalid_commit")?;
            let parents = raw
                .split_once("\n\n")
                .ok_or("invalid_commit")?
                .0
                .lines()
                .filter_map(|l| l.strip_prefix("parent "))
                .collect::<Vec<_>>();
            if parents != [plan.base.value.as_str()] {
                return Err("base_mismatch");
            }
        }
        let tree = git(&repo, &["ls-tree", "-r", "-z", base]).await?;
        let mut pairs = vec![];
        let mut original = Files::new();
        for entry in tree.split(|&b| b == 0).filter(|e| !e.is_empty()) {
            let (meta, path) = std::str::from_utf8(entry)
                .map_err(|_| "invalid_tree")?
                .split_once('\t')
                .ok_or("invalid_tree")?;
            let blob = meta.strip_prefix("100644 blob ").ok_or("invalid_mode")?;
            let key = GitOid {
                algorithm: format,
                value: blob.to_owned().try_into()?,
            };
            if let Some(suite) = &plan.toolchain.processors {
                if suite.compile.iter().any(|p| p == path) {
                    if !portable(path) || !key.valid() {
                        return Err("invalid_checkout");
                    }
                    let bytes = git(&repo, &["cat-file", "blob", key.value.as_str()]).await?;
                    if bytes.len() > FILE_MAX
                        || bytes.contains(&0)
                        || format.object("blob", &bytes) != key
                    {
                        return Err("baseline_mismatch");
                    }
                    original.insert(
                        path.into(),
                        String::from_utf8(bytes).map_err(|_| "invalid_file")?,
                    );
                }
            } else if portable(path) && covers(&plan.allowed_reads, path) {
                let file = parts
                    .iter()
                    .find(|p| p.reference["source"] == "baseline" && p.reference["path"] == path)
                    .ok_or("missing_file")?;
                if format.object("blob", file.text.as_bytes()) != key
                    || file.reference["sha256"] != hash(file.text.as_bytes())
                {
                    return Err("baseline_mismatch");
                }
                original.insert(path.to_owned(), file.text.clone());
            }
            pairs.push((path, key));
        }
        if tree_objects(&pairs, format, plan.snapshot.is_some())?.0 != *tree_id
            || !plan.controlled()
                && original.len()
                    != parts
                        .iter()
                        .filter(|p| p.reference["source"] == "baseline")
                        .count()
        {
            return Err("baseline_mismatch");
        }
        check_paths(
            pairs.iter().map(|(p, _)| *p).chain(
                plan.writes
                    .iter()
                    .filter(|w| !original.contains_key(&w.path))
                    .map(|w| w.path.as_str()),
            ),
            plan.snapshot.is_some(),
        )?;
        if plan.controlled()
            && plan.toolchain.lock_inputs.iter().any(|l| {
                original
                    .get(&l.path)
                    .is_none_or(|t| hash(t.as_bytes()) != l.sha256)
            })
        {
            return Err("baseline_mismatch");
        }
        if let Some(grant) = target
            && let Some(d) = &grant.diff
        {
            Self::verify_delta(&repo, plan, grant, &pairs, &original, d).await?;
        }
        let dir = root.join(id);
        fs::create_dir(&dir).map_err(|_| "tree_exists")?;
        for (path, text) in &original {
            write(&dir, path, text, true)?;
        }
        let tree = Self {
            dir,
            expected: original.clone(),
            original,
        };
        tree.collect()?;
        Ok(tree)
    }
    pub fn edit(&mut self, plan: &EditPlan, edits: &Edits) -> Result<()> {
        if edits.test.as_str() != plan.test_id() {
            return Err("test_denied");
        }
        plan.validate(&edits.edits.iter().map(Upload::from).collect::<Vec<_>>())?;
        self.collect()?;
        for file in &edits.edits {
            let old = self.original.get(&file.path);
            let op = if old.is_some() {
                FileOp::Modify
            } else {
                FileOp::Add
            };
            if plan
                .toolchain
                .processors
                .as_ref()
                .is_some_and(|s| !s.compile.contains(&file.path))
                || file.text.contains('\0')
                || self.expected.get(&file.path) == Some(&file.text)
                || !plan
                    .writes
                    .iter()
                    .any(|w| w.path == file.path && w.ops.contains(&op))
                || !covers(&plan.allowed_reads, &file.path)
                || plan
                    .toolchain
                    .lock_inputs
                    .iter()
                    .any(|l| l.path == file.path)
            {
                return Err("path_denied");
            }
        }
        for file in &edits.edits {
            write(
                &self.dir,
                &file.path,
                &file.text,
                !self.expected.contains_key(&file.path),
            )?;
            self.expected.insert(file.path.clone(), file.text.clone());
        }
        self.collect()?;
        Ok(())
    }
    pub(super) fn add_black_box(&mut self, source: &str) -> Result<()> {
        let path = "tests/a6_hidden.rs";
        if self.expected.contains_key(path)
            || source.is_empty()
            || source.len() > FILE_MAX
            || source.contains('\0')
        {
            return Err("invalid_suite");
        }
        self.collect()?;
        write(&self.dir, path, source, true)?;
        self.expected.insert(path.into(), source.into());
        self.collect()?;
        Ok(())
    }
    pub fn manifest(&self) -> Result<String> {
        self.collect()?;
        let files = self
            .expected
            .iter()
            .map(|(path, text)| Upload {
                path: path.clone(),
                bytes: text.len(),
                sha256: hash(text.as_bytes()),
            })
            .collect::<Vec<_>>();
        clade_engine::project::processor::manifest(&files)
    }
    pub(super) fn issued_files(&self, frame: &Value) -> Result<Vec<File>> {
        let mut sources = Vec::new();
        for r in frame["issued"].as_array().ok_or("invalid_request")? {
            let p = r["path"].as_str().ok_or("invalid_request")?;
            if let Some(text) = self.original.get(p) {
                sources.push(File {
                    path: p.into(),
                    text: text.clone(),
                });
            }
        }
        Ok(sources)
    }
    pub fn collect(&self) -> Result<Vec<File>> {
        let mut out = Files::new();
        scan(&self.dir, &self.dir, &self.expected, &mut out)?;
        if out != self.expected {
            return Err("unexpected_changes");
        }
        Ok(out
            .into_iter()
            .filter(|(p, t)| self.original.get(p) != Some(t))
            .map(|(path, text)| File { path, text })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extra_hidden_missing_and_replaced_files_are_rejected() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("x");
        write(root.path(), "x", "abc", true).unwrap();
        let mut t = Snapshot {
            dir: root.path().into(),
            original: Files::new(),
            expected: Files::from([("x".into(), "abc".into())]),
        };
        assert_eq!(t.collect().unwrap().len(), 1);
        let links = tempfile::tempdir_in(root.path().parent().unwrap()).unwrap();
        let linked = links.path().join("other");
        fs::hard_link(&path, &linked).unwrap();
        assert!(t.collect().is_err());
        fs::remove_file(linked).unwrap();
        fs::write(root.path().join(".ignored"), "x").unwrap();
        assert!(t.collect().is_err());
        fs::remove_file(root.path().join(".ignored")).unwrap();
        fs::write(&path, [0, 1]).unwrap();
        assert!(t.collect().is_err());
        fs::remove_file(&path).unwrap();
        assert!(t.collect().is_err());
        t.expected.clear();
        #[cfg(windows)]
        {
            let outside = tempfile::tempdir().unwrap();
            let ok = std::process::Command::new("node")
                .args([
                    "-e",
                    "require('node:fs').symlinkSync(process.argv[1],process.argv[2],'junction')",
                ])
                .arg(outside.path())
                .arg(&path)
                .status()
                .unwrap();
            assert!(ok.success());
            assert!(check(&path, true).is_err());
            fs::remove_dir(&path).unwrap();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            write(root.path(), "x", "abc", true).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(check(&path, false).is_err());
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            fs::hard_link(&path, root.path().join("y")).unwrap();
            assert!(check(&path, false).is_err());
            fs::remove_file(&path).unwrap();
            std::os::unix::fs::symlink(root.path(), &path).unwrap();
            assert!(check(&path, true).is_err());
        }
    }
}
