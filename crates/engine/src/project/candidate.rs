//! Legacy small trees and explicitly versioned native Git snapshots.
use super::baseline::{BaselineRef, preserved};
use super::{
    Budgets, Component, FileOp, GitAlgorithm, GitOid, Toolchain, WriteRule, digest_version,
};
use crate::{
    EventId,
    delivery::sha256,
    fixed::{covers, valid_path},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

type Result<T> = std::result::Result<T, &'static str>;
pub const EDITOR: &str = "structured-edit-v1";
pub const TEST: &str = "node-test-v1";
pub const CHUNK: usize = 49152;
pub const FILE_MAX: usize = 1 << 20;
pub const TOTAL_MAX: usize = 8 << 20;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct File {
    pub path: String,
    pub text: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Baseline {
    pub commit: String,
    pub files: Vec<File>,
    pub model_image: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditPlan {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<BaselineRef>,
    pub base: GitOid,
    pub base_tree: GitOid,
    pub allowed_reads: Vec<String>,
    pub writes: Vec<WriteRule>,
    pub toolchain: Toolchain,
    pub model_image: String,
    pub budget: Budgets,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edits {
    pub edits: Vec<File>,
    pub test: EventId,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Upload {
    pub path: String,
    pub bytes: usize,
    pub sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Execution {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation: Option<Box<super::processor::Observation>>,
    pub consumed: String,
    pub files: Vec<Upload>,
    pub test: EventId,
    pub exit: u8,
    pub wire_sha256: String,
    pub response_sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chunk {
    pub path: String,
    pub index: u32,
    pub sha256: String,
    pub hex: String,
}

pub fn hash(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(s, "{byte:02x}").expect("string write");
    }
    s
}
fn raw_oid(s: &str) -> Result<Vec<u8>> {
    if !s.len().is_multiple_of(2)
        || !s
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err("invalid_hex");
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| "invalid_hex"))
        .collect()
}
impl Chunk {
    pub fn decode(&self, file: &Upload) -> Result<Vec<u8>> {
        let start = (self.index as usize)
            .checked_mul(CHUNK)
            .ok_or("invalid_part")?;
        if self.path != file.path
            || start >= file.bytes
            || self.hex.len() != 2 * (file.bytes - start).min(CHUNK)
        {
            return Err("invalid_part");
        }
        let data = raw_oid(&self.hex)?;
        if hash(&data) != self.sha256 {
            return Err("part_mismatch");
        }
        Ok(data)
    }
}
impl From<&File> for Upload {
    fn from(f: &File) -> Self {
        Self {
            path: f.path.clone(),
            bytes: f.text.len(),
            sha256: hash(f.text.as_bytes()),
        }
    }
}

pub fn component(id: &'static str) -> Component {
    Component {
        id: id.to_owned().try_into().expect("fixed tool id"),

        version: 1,
        digest: hash(id.as_bytes()),
    }
}
pub fn portable(path: &str) -> bool {
    valid_path(path)
        && path.is_ascii()
        && path.split('/').all(|p| {
            let stem = p
                .split('.')
                .next()
                .unwrap_or_default()
                .trim_end()
                .to_ascii_lowercase();
            !p.starts_with('.')
                && !p.contains('~')
                && !matches!(
                    stem.as_str(),
                    "con" | "prn" | "aux" | "nul" | "conin$" | "conout$"
                )
                && !(stem.len() == 4
                    && (stem.starts_with("com") || stem.starts_with("lpt"))
                    && stem.as_bytes()[3].is_ascii_digit())
        })
}
// Check every prefix, including file/directory conflicts and case aliases.
pub fn paths<'a>(items: impl IntoIterator<Item = &'a str>) -> Result<()> {
    check_paths(items, false)
}
pub fn check_paths<'a>(items: impl IntoIterator<Item = &'a str>, preserve: bool) -> Result<()> {
    let mut dirs = BTreeMap::new();
    let mut files = BTreeSet::new();
    for path in items {
        if !(portable(path) || preserve && preserved(path)) {
            return Err("unsafe_path");
        }
        for (i, _) in path.match_indices('/') {
            let dir = &path[..i];
            let key = dir.to_ascii_lowercase();
            if files.contains(&key) || dirs.insert(key, dir).is_some_and(|v| v != dir) {
                return Err("path_collision");
            }
        }
        let key = path.to_ascii_lowercase();
        if dirs.contains_key(&key) || !files.insert(key) {
            return Err("path_collision");
        }
    }
    Ok(())
}
pub fn oid(kind: &str, data: &[u8]) -> GitOid {
    GitAlgorithm::Sha256.object(kind, data)
}
impl GitAlgorithm {
    pub fn object(self, kind: &str, data: &[u8]) -> GitOid {
        let header = format!("{kind} {}\0", data.len());
        let value = match self {
            Self::Sha1 => hex(&sha1::Sha1::new()
                .chain_update(&header)
                .chain_update(data)
                .finalize()),
            Self::Sha256 => hex(&Sha256::new()
                .chain_update(&header)
                .chain_update(data)
                .finalize()),
        };
        GitOid {
            algorithm: self,
            value: value.try_into().expect("hex oid"),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Sha1 => "sha1",
            Self::Sha256 => "sha256",
        }
    }
}
#[derive(Default)]
struct Tree<'a> {
    blobs: BTreeMap<&'a str, GitOid>,
    dirs: BTreeMap<&'a str, Tree<'a>>,
}
impl Tree<'_> {
    fn id(&self, format: GitAlgorithm, objects: &mut Vec<(GitOid, Vec<u8>)>) -> Result<GitOid> {
        // Git compares a directory as if its final component ended in '/'.
        let mut items = BTreeMap::new();
        for (name, blob) in &self.blobs {
            items.insert(name.to_string(), ("100644", blob.clone()));
        }
        for (name, dir) in &self.dirs {
            items.insert(format!("{name}/"), ("40000", dir.id(format, objects)?));
        }
        let mut bytes = vec![];
        for (key, (mode, id)) in items {
            bytes.extend(format!("{mode} {}\0", key.trim_end_matches('/')).as_bytes());
            bytes.extend(raw_oid(id.value.as_str())?);
        }
        let id = format.object("tree", &bytes);
        objects.push((id.clone(), bytes));
        Ok(id)
    }
}
pub fn tree(files: &[File]) -> Result<GitOid> {
    file_tree(files, GitAlgorithm::Sha256, false)
}
pub fn file_tree(files: &[File], format: GitAlgorithm, native: bool) -> Result<GitOid> {
    if files.is_empty() || files.len() > 1024 || !files.windows(2).all(|p| p[0].path < p[1].path) {
        return Err("invalid_tree");
    }
    let mut pairs = Vec::new();
    for f in files {
        if f.text.len() > FILE_MAX || f.text.contains('\0') {
            return Err("invalid_file");
        }
        pairs.push((f.path.as_str(), format.object("blob", f.text.as_bytes())));
    }
    Ok(tree_objects(&pairs, format, native)?.0)
}
pub fn tree_from_blobs(pairs: &[(&str, GitOid)]) -> Result<GitOid> {
    Ok(tree_objects(pairs, GitAlgorithm::Sha256, false)?.0)
}
pub type TreeObjects = Vec<(GitOid, Vec<u8>)>;
pub fn tree_objects(
    pairs: &[(&str, GitOid)],
    format: GitAlgorithm,
    native: bool,
) -> Result<(GitOid, TreeObjects)> {
    check_paths(pairs.iter().map(|(p, _)| *p), native)?;
    let mut root = Tree::default();
    for (path, blob) in pairs {
        if !blob.valid() || blob.algorithm != format {
            return Err("invalid_blob");
        }
        let mut dir = &mut root;
        let mut parts = path.split('/');
        let name = parts.next_back().ok_or("unsafe_path")?;
        for key in parts {
            dir = dir.dirs.entry(key).or_default();
        }
        dir.blobs.insert(name, blob.clone());
    }
    let mut objects = vec![];
    let id = root.id(format, &mut objects)?;
    Ok((id, objects))
}
impl EditPlan {
    pub fn test_id(&self) -> &str {
        self.toolchain
            .processors
            .as_ref()
            .map_or(TEST, |p| p.test.id.as_str())
    }
    pub fn controlled(&self) -> bool {
        self.toolchain.processors.is_some()
    }
    pub fn version(&self) -> u8 {
        if self.snapshot.is_some() { 2 } else { 1 }
    }
    pub fn format(&self) -> GitAlgorithm {
        self.snapshot
            .as_ref()
            .map_or(GitAlgorithm::Sha256, |r| r.format)
    }
    pub fn target(&self, files: &[File]) -> Result<GitOid> {
        file_tree(files, self.format(), self.snapshot.is_some())
    }
    pub fn verify(&self, s: &Baseline) -> Result<()> {
        if let Some(r) = &self.snapshot {
            if self.base != r.base || self.base_tree != r.base_tree {
                return Err("baseline_mismatch");
            }
            if self
                .allowed_reads
                .iter()
                .any(|rule| !portable(rule.strip_suffix("/**").unwrap_or(rule)))
            {
                return Err("path_denied");
            }
            if s.files.len()
                + self
                    .writes
                    .iter()
                    .filter(|w| !s.files.iter().any(|f| f.path == w.path))
                    .count()
                > 1024
            {
                return Err("invalid_tree");
            }
            r.verify(s)?;
        }
        if s.model_image != self.model_image
            || !sha256(&s.model_image)
            || !sha256(&self.toolchain.image_digest)
            || (!self.controlled() && self.toolchain.tools != [component(TEST), component(EDITOR)])
            || self.base != self.format().object("commit", s.commit.as_bytes())
            || !s
                .commit
                .starts_with(&format!("tree {}\n", self.base_tree.value.as_str()))
            || self.base_tree != self.target(&s.files)?
        {
            return Err("baseline_mismatch");
        }
        if let Some(processors) = &self.toolchain.processors {
            if self.snapshot.is_none() {
                return Err("baseline_required");
            }
            processors.check_plan(self, s)?;
        }
        for lock in &self.toolchain.lock_inputs {
            if !s
                .files
                .iter()
                .any(|f| f.path == lock.path && hash(f.text.as_bytes()) == lock.sha256)
            {
                return Err("baseline_mismatch");
            }
        }
        check_paths(
            s.files.iter().map(|f| f.path.as_str()).chain(
                self.writes
                    .iter()
                    .filter(|w| !s.files.iter().any(|f| f.path == w.path))
                    .map(|w| w.path.as_str()),
            ),
            self.snapshot.is_some(),
        )?;
        for w in &self.writes {
            if !portable(&w.path) {
                return Err("path_denied");
            }
            let op = if s.files.iter().any(|f| f.path == w.path) {
                FileOp::Modify
            } else {
                FileOp::Add
            };
            if !w.ops.contains(&op)
                || !covers(&self.allowed_reads, &w.path)
                || self.toolchain.lock_inputs.iter().any(|f| f.path == w.path)
            {
                return Err("path_denied");
            }
        }
        Ok(())
    }
    pub fn validate(&self, files: &[Upload]) -> Result<()> {
        if files.is_empty()
            || files.len() > 32.min(self.budget.files as usize)
            || !files.windows(2).all(|p| p[0].path < p[1].path)
        {
            return Err("invalid_manifest");
        }
        let mut total = 0;
        for f in files {
            if !portable(&f.path) || !self.writes.iter().any(|w| w.path == f.path) {
                return Err("path_denied");
            }
            if !(1..=FILE_MAX).contains(&f.bytes) || !sha256(&f.sha256) {
                return Err("invalid_file");
            }
            total += f.bytes;
        }
        if total > TOTAL_MAX.min(self.budget.bytes as usize) {
            return Err("candidate_overflow");
        }
        Ok(())
    }
    pub fn apply(&self, base: &Baseline, edits: &Edits) -> Result<Vec<File>> {
        self.verify(base)?;
        if edits.test.as_str() != self.test_id() {
            return Err("test_denied");
        }
        self.validate(&edits.edits.iter().map(Upload::from).collect::<Vec<_>>())?;
        let mut files = base.files.clone();
        for edit in &edits.edits {
            if edit.text.contains('\0') {
                return Err("invalid_file");
            }
            if let Some(old) = files.iter_mut().find(|f| f.path == edit.path) {
                if old.text == edit.text {
                    return Err("unchanged_file");
                }
                old.text.clone_from(&edit.text);
            } else {
                files.push(edit.clone());
            }
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        self.target(&files)?;
        Ok(files)
    }
}

fn metadata(format: GitAlgorithm, file: &File) -> Value {
    json!({"blob_oid":format.object("blob",file.text.as_bytes()),"sha256":hash(file.text.as_bytes()),"bytes":file.text.len(),"mode":"100644"})
}
/// T includes the entire baseline. D excludes storage locators and attempt IDs.
pub fn difference(
    plan: &EditPlan,
    base: &Baseline,
    edits: &Edits,
    repo: &str,
) -> Result<(GitOid, String, Vec<Value>)> {
    let target = plan.target(&plan.apply(base, edits)?)?;
    let (diff, entries) = difference_digest(plan, &base.files, &edits.edits, repo, &target)?;
    Ok((target, diff, entries))
}

/// The caller authenticates both full tree roots and supplies the ordered
/// changed projection. Storage keys and execution attempts are never hashed.
pub fn difference_digest(
    plan: &EditPlan,
    before: &[File],
    after: &[File],
    repo: &str,
    target: &GitOid,
) -> Result<(String, Vec<Value>)> {
    let entries = after
        .iter()
        .map(|f| {
            let mut e =
                json!({"path":f.path,"op":"add","mode":"100644","after":metadata(plan.format(),f)});
            if let Some(old) = before.iter().find(|v| v.path == f.path) {
                e["op"] = json!("modify");
                e["before"] = metadata(plan.format(), old);
            }
            e
        })
        .collect::<Vec<_>>();
    let diff = digest_version(
        "diff",
        &json!({"repo_id":repo,"base":plan.base,"base_tree":plan.base_tree,"candidate_tree":target,"entries":entries}),
        plan.version(),
    )?;
    Ok((diff, entries))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn additions_need_no_unrelated_read_and_no_shell() {
        use crate::project::{LockInput, Toolchain};
        let files = vec![File {
            path: "lock".into(),
            text: "unrelated".into(),
        }];
        let base_tree = tree(&files).unwrap();
        let commit = format!("tree {}\n\nbase\n", base_tree.value.as_str());
        let base = oid("commit", commit.as_bytes());
        let model_image = hash(b"model");
        let snapshot = Baseline {
            commit,
            files,
            model_image: model_image.clone(),
        };
        let plan = EditPlan {
            snapshot: None,
            base,
            base_tree,
            model_image,
            allowed_reads: vec!["src/**".into()],
            writes: ["src/a", "src/b"]
                .map(|p| WriteRule {
                    path: p.into(),
                    ops: vec![FileOp::Add],
                })
                .to_vec(),
            toolchain: Toolchain {
                processors: None,
                image_digest: hash(b"test"),
                tools: vec![component(TEST), component(EDITOR)],
                lock_inputs: vec![LockInput {
                    path: "lock".into(),
                    sha256: hash(b"unrelated"),
                }],
            },
            budget: Budgets {
                seconds: 60,
                attempts: 2,
                files: 2,
                bytes: 32,
            },
        };
        assert!(!covers(&plan.allowed_reads, "lock"));
        let mut edits = Edits {
            edits: ["src/a", "src/b"]
                .map(|p| File {
                    path: p.into(),
                    text: "new".into(),
                })
                .to_vec(),
            test: TEST.to_owned().try_into().unwrap(),
        };
        let (_, _, entries) = difference(&plan, &snapshot, &edits, "repo").unwrap();
        assert_eq!(entries.len(), 2);
        assert!(
            entries
                .iter()
                .all(|e| e["op"] == "add" && e.get("before").is_none())
        );
        edits.edits[0].text.push('\0');
        assert_eq!(plan.apply(&snapshot, &edits), Err("invalid_file"));
        edits.test = "shell".to_owned().try_into().unwrap();
        assert_eq!(plan.apply(&snapshot, &edits), Err("test_denied"));

        let mut native = plan;
        let (r, _) = BaselineRef::create(
            "ws".to_owned().try_into().unwrap(),
            "repo".to_owned().try_into().unwrap(),
            "trusted".to_owned().try_into().unwrap(),
            native.base.clone(),
            &snapshot,
            hash(b"policy"),
        )
        .unwrap();
        native.snapshot = Some(r);
        assert_eq!(native.verify(&snapshot), Ok(()));
        native.allowed_reads.push("src/.private".into());
        assert_eq!(native.verify(&snapshot), Err("path_denied"));
        native.allowed_reads.pop();
        let mut full = snapshot;
        full.files.extend((0..1023).map(|n| File {
            path: format!("z{n:04}"),
            text: "ok".into(),
        }));
        native.base_tree = tree(&full.files).unwrap();
        full.commit = format!("tree {}\n\nfull\n", native.base_tree.value.as_str());
        native.base = oid("commit", full.commit.as_bytes());
        native.snapshot = Some(
            BaselineRef::create(
                "ws".to_owned().try_into().unwrap(),
                "repo".to_owned().try_into().unwrap(),
                "trusted".to_owned().try_into().unwrap(),
                native.base.clone(),
                &full,
                hash(b"policy"),
            )
            .unwrap()
            .0,
        );
        assert_eq!(native.verify(&full), Err("invalid_tree"));
    }
    #[test]
    fn portable_tree_and_part_bounds() {
        for path in [
            ".git/config",
            "src/.hidden",
            "aux.txt",
            "a/../b",
            "é",
            "a.exe:aux",
            "dir/Name~1",
        ] {
            assert!(!portable(path));
        }
        for pair in [["a", "a/b"], ["ReadMe", "README"], ["src/a", "Src/b"]] {
            assert_eq!(paths(pair), Err("path_collision"));
        }
        let file = Upload::from(&File {
            path: "a".into(),
            text: "书".repeat(CHUNK),
        });
        let mut part = Chunk {
            path: "a".into(),
            index: 1,
            sha256: hash(&vec![2; CHUNK]),
            hex: hex(&vec![2; CHUNK]),
        };
        assert!(part.decode(&file).is_ok());
        part.index = 3;
        assert!(part.decode(&file).is_err());
        part.index = 0;
        part.hex.truncate(2);
        assert!(part.decode(&file).is_err());
    }
}
