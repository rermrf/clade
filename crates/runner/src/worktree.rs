use super::Result;
use clade_engine::{
    device::{Grant, oid},
    fixed::valid_path,
};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::process::Command;

pub(crate) struct Tree {
    pub dir: PathBuf,
    pub file: PathBuf,
    pub before: String,
}

fn trusted_path(path: &Path) -> Result<String> {
    let s = path.to_str().ok_or("invalid_path")?;
    let s = s.strip_prefix(r"\\?\").unwrap_or(s);
    if s.contains([',', '\r', '\n', '"']) || s.starts_with(r"\\") {
        return Err("invalid_path");
    }
    Ok(s.into())
}

pub(crate) fn mount(path: &Path) -> Result<String> {
    trusted_path(path)
}

pub(crate) async fn git(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let mut git = Command::new("git");
    git.current_dir(repo)
        .env_clear()
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "--no-replace-objects",
            "--no-optional-locks",
            "--literal-pathspecs",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "protocol.allow=never",
        ])
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    for var in ["PATH", "SystemRoot", "WINDIR", "TEMP", "TMP"] {
        if let Some(val) = std::env::var_os(var) {
            git.env(var, val);
        }
    }
    let output = tokio::time::timeout(Duration::from_secs(20), git.output())
        .await
        .map_err(|_| "git_timeout")?
        .map_err(|_| "git_unavailable")?;
    if !output.status.success() || output.stdout.len() > 4 * 1024 * 1024 {
        return Err("git_failed");
    }
    Ok(output.stdout)
}

fn file_hash(path: &Path) -> Result<String> {
    use std::fmt::Write;
    use std::io::Read;
    let meta = path.symlink_metadata().map_err(|_| "missing_file")?;
    if !meta.is_file() || meta.len() > 1024 * 1024 {
        return Err("invalid_file");
    }
    let mut data = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(1024 * 1024 + 1).read_to_end(&mut data))
        .map_err(|_| "invalid_file")?;
    if data.len() > 1024 * 1024 || data.contains(&0) || std::str::from_utf8(&data).is_err() {
        return Err("invalid_file");
    }
    let mut digest = String::with_capacity(64);
    for b in Sha256::digest(&data) {
        let _ = write!(digest, "{b:02x}");
    }
    Ok(digest)
}

impl Tree {
    pub async fn prepare(repo: &Path, root: &Path, g: &Grant) -> Result<Self> {
        let repo = repo.canonicalize().map_err(|_| "invalid_repo")?;
        let root = root.canonicalize().map_err(|_| "invalid_root")?;
        let id = g.fence.instance.as_str();
        if uuid::Uuid::parse_str(id)
            .map_err(|_| "invalid_instance")?
            .to_string()
            != id
            || root.starts_with(&repo)
            || repo.starts_with(&root)
            || !valid_path(&g.path)
            || g.path.split('/').any(|p| p.eq_ignore_ascii_case(".git"))
        {
            return Err("invalid_path");
        }
        let (head, base) = (g.head.as_str(), g.base.as_str());
        if !oid(head) || !oid(base) {
            return Err("invalid_oid");
        }
        git(&repo, &["merge-base", "--is-ancestor", base, head]).await?;
        let entry = git(&repo, &["ls-tree", "-z", head, "--", &g.path]).await?;
        if !entry.starts_with(b"100644 blob ")
            || entry.splitn(2, |b| *b == b'\t').nth(1) != Some(format!("{}\0", g.path).as_bytes())
        {
            return Err("invalid_file");
        }
        let dir = root.join(id);
        if dir.try_exists().map_err(|_| "invalid_root")? {
            return Err("tree_exists");
        }
        let path = trusted_path(&dir)?;
        git(&repo, &["worktree", "add", "--detach", "--", &path, head]).await?;
        if dir.canonicalize().map_err(|_| "invalid_root")? != dir {
            return Err("invalid_root");
        }
        let file = dir.join(&g.path);
        let tree = Self {
            before: file_hash(&file)?,
            dir,
            file,
        };
        if tree.verify(g).await? != tree.before || !tree.clean().await? {
            return Err("dirty_tree");
        }
        Ok(tree)
    }

    pub async fn verify(&self, g: &Grant) -> Result<String> {
        let mut path = self.dir.clone();
        for part in g.path.split('/') {
            path.push(part);
            let meta = path.symlink_metadata().map_err(|_| "missing_file")?;
            if meta.is_symlink() {
                return Err("invalid_path");
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if meta.file_attributes() & 0x400 != 0 {
                    return Err("invalid_path");
                }
            }
        }
        let file = self.file.canonicalize().map_err(|_| "invalid_file")?;
        if !file.starts_with(&self.dir) || file != self.file {
            return Err("invalid_path");
        }
        let checked = git(&self.dir, &["rev-parse", "--verify", "HEAD"]).await?;
        if checked != format!("{}\n", g.head.as_str()).as_bytes() {
            return Err("head_changed");
        }
        let changes = git(
            &self.dir,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--ignored",
                "--untracked-files=all",
            ],
        )
        .await?;
        if !changes.is_empty() && changes != format!(" M {}\0", g.path).as_bytes() {
            return Err("unexpected_changes");
        }
        file_hash(&file)
    }

    async fn clean(&self) -> Result<bool> {
        Ok(git(
            &self.dir,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--ignored",
                "--untracked-files=all",
            ],
        )
        .await?
        .is_empty())
    }

    pub async fn release(&self, repo: &Path, g: &Grant) -> Result<bool> {
        if self.verify(g).await? != self.before || !self.clean().await? {
            return Ok(false);
        }
        let path = trusted_path(&self.dir)?;
        let list = git(repo, &["worktree", "list", "--porcelain", "-z"]).await?;
        let key = format!("worktree {}", path.replace('\\', "/"));
        if !list.split(|b| *b == 0).any(|field| field == key.as_bytes()) {
            return Err("unknown_tree");
        }
        git(repo, &["worktree", "remove", "--", &path]).await?;
        Ok(true)
    }
}
