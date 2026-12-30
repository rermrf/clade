//! Dry-run mapping and all-or-nothing import of historical Markdown notes.
use crate::{
    Context, Error, Result, SourceFile, Store, knowledge::hash, lock_workspace, model::Content,
    refuse,
};
use clade_engine::{
    DocumentId,
    fixed::valid_path,
    sections::{self, Kind},
};
use serde_json::{Value, json};
use std::num::NonZeroU64;

fn mapping(ws: &str, files: &[SourceFile]) -> Result<(Vec<DocumentId>, Value)> {
    if files.is_empty()
        || files.len() > 64
        || files.windows(2).any(|x| x[0].path >= x[1].path)
        || files.iter().map(|f| f.body.len()).sum::<usize>() > 1024 * 1024
    {
        return refuse("invalid_batch");
    }
    let mut ids = Vec::new();
    let mut manifest = Vec::new();
    for f in files {
        if !valid_path(&f.path) || !f.path.ends_with(".md") {
            return refuse("invalid_path");
        }
        let layout = sections::derive(&f.body, None, None)
            .map_err(|e| Error::Refused(json!({"error":e,"path":f.path})))?;
        let id: DocumentId = format!("MD-{}", &hash(f.path.as_bytes())[..24])
            .try_into()
            .map_err(|_| Error::CorruptData)?;
        manifest.push(json!({"path":f.path,"id":id,"sha256":hash(f.body.as_bytes()),"sections":layout.sections.len()}));
        ids.push(id);
    }
    let digest = hash(json!(["import-v1", ws, manifest]).to_string().as_bytes());
    Ok((
        ids,
        json!({"workspace":ws,"files":manifest,"digest":digest}),
    ))
}

impl Store {
    pub fn preview(&mut self, files: &[SourceFile]) -> Result<Value> {
        let mut tx = Self::transaction(&mut self.client)?;
        let ws = self.workspace.as_str();
        lock_workspace(&mut tx, ws, self.simulation)?;
        if crate::has_holds(&mut tx, ws)? {
            return Err(Error::Unauthorized);
        }
        let (ids, mut report) = mapping(ws, files)?;
        let mut conflicts = vec![];
        for id in ids {
            if tx
                .query_opt(
                    "SELECT 1 FROM clade.documents WHERE workspace=$1 AND doc=$2",
                    &[&ws, &id.as_str()],
                )?
                .is_some()
            {
                conflicts.push(id);
            }
        }
        report["conflicts"] = json!(conflicts);
        tx.commit()?;
        Ok(report)
    }
}

impl Context<'_, '_> {
    pub fn import(&mut self, files: Vec<SourceFile>, digest: String) -> Result<Value> {
        let (ids, manifest) = mapping(self.workspace.as_str(), &files)?;
        if manifest["digest"] != digest {
            return refuse("preview_changed");
        }
        for (id, file) in ids.into_iter().zip(files) {
            self.compare(&id, 0)?;
            self.append(
                id,
                0,
                NonZeroU64::MIN,
                Content::Page {
                    class: Kind::Note,
                    repository: None,
                    origin: Some(file.path),
                    body: file.body,
                },
            )?;
        }
        Ok(manifest)
    }
}
