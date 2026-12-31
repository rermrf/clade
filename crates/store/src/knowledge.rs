//! Revision projections are committed with the document, not derived at read time.
use crate::{Context, Error, Mutation, Result, decode, model::Content, refuse, sql_number};
use clade_engine::{
    DocumentId, DocumentRef, Revision,
    sections::{self, Outline},
};
use postgres::Transaction;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::num::NonZeroU64;

pub(crate) fn hash(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(64);
    for b in Sha256::digest(bytes) {
        let _ = write!(result, "{b:02x}");
    }
    result
}
fn invalid(code: &str) -> Error {
    Error::Refused(json!({"error":code}))
}

pub fn migrate(tx: &mut Transaction<'_>) -> Result<()> {
    tx.batch_execute(include_str!("../migrations/002.sql"))?;
    // Bound the memory used by backfill, including old M1 installations.
    let mut cursor = None::<(String, String, i64)>;
    loop {
        let (ws, doc, rev) = cursor.take().unwrap_or_default();
        let rows = tx.query(
            "SELECT workspace,doc,rev,snapshot FROM clade.revisions
                 WHERE (workspace,doc,rev)>($1,$2,$3) ORDER BY workspace,doc,rev LIMIT 64",
            &[&ws, &doc, &rev],
        )?;
        if rows.is_empty() {
            break;
        }
        for r in rows {
            let (ws, id, rev) = (r.get::<_, String>(0), r.get::<_, String>(1), r.get(2));
            record(tx, &ws, &id, rev, &decode(r.get(3))?, None, None)?;
            cursor = Some((ws, id, rev));
        }
    }
    // Old writers must fail closed rather than create a head without an outline.
    tx.batch_execute(
            "ALTER TABLE clade.revisions ADD CONSTRAINT needs_outline
             FOREIGN KEY(workspace,doc,rev) REFERENCES clade.outlines DEFERRABLE INITIALLY DEFERRED"
        )?;
    Ok(())
}

fn load(tx: &mut Transaction<'_>, ws: &str, doc: &str, rev: i64) -> Result<(Content, Outline)> {
    let row = tx.query_opt(
        "SELECT snapshot,outline FROM clade.revisions JOIN clade.outlines USING(workspace,doc,rev)
         WHERE workspace=$1 AND doc=$2 AND rev=$3",
        &[&ws,&doc,&rev],
    )?.ok_or_else(||invalid("not_found"))?;
    Ok((decode(row.get(0))?, decode(row.get(1))?))
}

pub fn record(
    tx: &mut Transaction<'_>,
    ws: &str,
    doc: &str,
    rev: i64,
    content: &Content,
    explicit: Option<&str>,
    restored: Option<i64>,
) -> Result<()> {
    let prior = if rev > 1 {
        Some(load(tx, ws, doc, rev - 1)?)
    } else {
        None
    };
    let text = content.body();
    let outline = sections::derive(text, prior.as_ref().map(|(c, o)| (c.body(), o)), explicit)
        .map_err(invalid)?;
    if let Content::Page { class, .. } = content {
        sections::validate(*class, &outline, text).map_err(invalid)?;
    }
    tx.execute(
        "INSERT INTO clade.outlines(workspace,doc,rev,outline,digest,restored_from)
         VALUES($1,$2,$3,$4,$5,$6)",
        &[
            &ws,
            &doc,
            &rev,
            &json!(outline),
            &hash(text.as_bytes()),
            &restored,
        ],
    )?;
    if let Some((old, layout)) = prior {
        let rows = tx.query(
            "SELECT seq,anchor,location FROM clade.comments c
             JOIN clade.comment_locations l USING(workspace,doc,seq)
             WHERE workspace=$1 AND doc=$2 AND l.rev=$3",
            &[&ws, &doc, &(rev - 1)],
        )?;
        for r in rows {
            let anchor: Anchor = decode(r.get(1))?;
            let previous: Placement = decode(r.get(2))?;
            let moved = anchor.relocate(previous, old.body(), &layout, text, &outline)?;
            save_location(tx, ws, doc, r.get(0), rev, moved)?;
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct Anchor {
    sid: String,
    offset: usize,
    quote: String,
    message: String,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Placement {
    Located { offset: usize },
    NeedsLocation,
    Deleted,
}

impl Anchor {
    fn relocate(
        &self,
        from: Placement,
        old: &str,
        previous: &Outline,
        text: &str,
        next: &Outline,
    ) -> Result<Placement> {
        let Placement::Located { offset } = from else {
            return Ok(from);
        };
        let Ok(to) = next.find(&self.sid) else {
            return Ok(Placement::NeedsLocation);
        };
        let before = previous.find(&self.sid).map_err(|_| Error::CorruptData)?;
        let a = &old[before.body..before.end];
        let b = &text[to.body..to.end];
        if a == b {
            return Ok(from);
        }
        // Check overlapping occurrences too ("aa" occurs twice in "aaa").
        let unique = |s: &str| {
            s.find(&self.quote)
                .filter(|&i| s.rfind(&self.quote) == Some(i))
        };
        if !b.contains(&self.quote) {
            return Ok(Placement::Deleted);
        }
        if unique(a) == Some(offset)
            && let Some(new) = unique(b)
            && same_context(a, offset, b, new, self.quote.len())
        {
            return Ok(Placement::Located { offset: new });
        }
        Ok(Placement::NeedsLocation)
    }
}

// A token moving from "A: ON" to "B: ON" is not the same statement. Require
// the immediate clause on both sides, allowing insertions outside that clause.
fn same_context(before: &str, at: usize, after: &str, next: usize, len: usize) -> bool {
    // Slice the complete lines (bounded by the 64 KiB document limit). A fixed
    // window could silently cut through an identifier and match its suffix.
    fn adjacent(text: &str, index: usize, len: usize) -> (&str, &str) {
        let left = text[..index]
            .rsplit(['\r', '\n'])
            .next()
            .unwrap_or_default();
        let right = text[index + len..]
            .split(['\r', '\n'])
            .next()
            .unwrap_or_default();
        (left, right)
    }
    let (a, b) = adjacent(before, at, len);
    let (x, y) = adjacent(after, next, len);
    let left_matches = x == a
        || (!a.trim().is_empty()
            && x.strip_suffix(a)
                .is_some_and(|extra| extra.ends_with(char::is_whitespace)));
    let right_matches = y == b
        || (!b.trim().is_empty()
            && y.strip_prefix(b)
                .is_some_and(|extra| extra.starts_with(char::is_whitespace)));
    (!a.trim().is_empty() || !b.trim().is_empty()) && left_matches && right_matches
}

fn save_location(
    tx: &mut Transaction<'_>,
    ws: &str,
    doc: &str,
    seq: i64,
    rev: i64,
    loc: Placement,
) -> Result<()> {
    tx.execute("INSERT INTO clade.comment_locations(workspace,doc,seq,rev,location) VALUES($1,$2,$3,$4,$5)",&[&ws,&doc,&seq,&rev,&json!(loc)])?;
    Ok(())
}

fn large_rewrite(a: &str, b: &str) -> bool {
    let common = a.bytes().zip(b.bytes()).take_while(|(a, b)| a == b).count();
    let suffix = a.as_bytes()[common..]
        .iter()
        .rev()
        .zip(b.as_bytes()[common..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (a.len().max(b.len()) - common - suffix) * 10 > a.len() * 6
}

impl Context<'_, '_> {
    pub(crate) fn version(&mut self, doc: &DocumentRef) -> Result<(Content, Outline)> {
        if self
            .tx
            .query_opt(
                "SELECT 1 FROM clade.visible_documents WHERE workspace=$1 AND doc=$2",
                &[&self.workspace.as_str(), &doc.id.as_str()],
            )?
            .is_none()
        {
            return refuse("not_found");
        }
        load(
            self.tx,
            self.workspace.as_str(),
            doc.id.as_str(),
            sql_number(doc.revision.0.get())?,
        )
    }
    pub fn edit(&mut self, command: Mutation) -> Result<Value> {
        let document = match command {
            Mutation::Import { files, digest } => return self.import(files, digest),
            Mutation::Page {
                id,
                class,
                body,
                repository,
            } => {
                self.compare(&id, 0)?;
                self.append(
                    id,
                    0,
                    NonZeroU64::MIN,
                    Content::Page {
                        class,
                        repository,
                        origin: None,
                        body,
                    },
                )?
            }
            Mutation::Comment {
                document,
                sid,
                offset,
                quote,
                message,
            } => {
                self.current(&document)?;
                let (content, layout) = self.version(&document)?;
                let s = layout.find(&sid).map_err(invalid)?;
                if quote.trim().is_empty()
                    || quote.len() > 1024
                    || message.trim().is_empty()
                    || message.len() > 4096
                    || !content.body()[s.body..s.end]
                        .get(offset..)
                        .is_some_and(|v| v.starts_with(&quote))
                {
                    return refuse("invalid_anchor");
                }
                let ws = self.workspace.as_str();
                let doc = document.id.as_str();
                let rev = sql_number(document.revision.0.get())?;
                let anchor = Anchor {
                    sid,
                    offset,
                    quote,
                    message,
                };
                let seq: i64 = self
                    .tx
                    .query_one(
                        "INSERT INTO clade.comments(workspace,doc,rev,anchor)
                     VALUES($1,$2,$3,$4) RETURNING seq",
                        &[&ws, &doc, &rev, &json!(anchor)],
                    )?
                    .get(0);
                save_location(self.tx, ws, doc, seq, rev, Placement::Located { offset })?;
                return Ok(json!({"comment":seq,"document":document}));
            }
            Mutation::Replace {
                id,
                base_rev,
                body,
                confirm_rewrite,
            } => {
                let mut h = self
                    .compare(&id, base_rev.get())?
                    .ok_or(Error::CorruptData)?;
                let Content::Page { body: old, .. } = &mut h.content else {
                    return refuse("wrong_document_kind");
                };
                if !confirm_rewrite && large_rewrite(old, &body) {
                    return refuse("rewrite_confirmation_required");
                }
                *old = body;
                self.append(id, base_rev.get(), h.generation, h.content)?
            }
            Mutation::PatchSection {
                id,
                base_rev,
                sid,
                body,
                confirm_rewrite,
            } => {
                let mut h = self
                    .compare(&id, base_rev.get())?
                    .ok_or(Error::CorruptData)?;
                if h.effective == Some(sql_number(base_rev.get())?) {
                    return refuse("frozen");
                }
                let (_, outline) = self.version(&h.reference)?;
                let section = outline.find(&sid).map_err(invalid)?;
                let text = match &mut h.content {
                    Content::Page { body, .. } => body,
                    Content::Design { draft, .. } => &mut draft.body,
                    _ => return refuse("wrong_document_kind"),
                };
                let before = text.clone();
                if section.level > 0
                    && section.body == text.len()
                    && !body.is_empty()
                    && !text.ends_with(['\r', '\n'])
                {
                    text.push_str(if text.contains("\r\n") { "\r\n" } else { "\n" });
                    text.push_str(&body);
                } else {
                    text.replace_range(section.body..section.end, &body);
                }
                if confirm_rewrite != Some(true) && large_rewrite(&before, text) {
                    return refuse("rewrite_confirmation_required");
                }
                self.append_with(
                    id,
                    base_rev.get(),
                    h.generation,
                    h.content,
                    Some(&sid),
                    None,
                )?
            }
            Mutation::Restore {
                id,
                base_rev,
                revision,
            } => {
                let h = self
                    .compare(&id, base_rev.get())?
                    .ok_or(Error::CorruptData)?;
                if h.effective == Some(sql_number(base_rev.get())?) {
                    return refuse("frozen");
                }
                if revision >= base_rev {
                    return refuse("invalid_revision");
                }
                if !matches!(h.content, Content::Page { .. } | Content::Design { .. }) {
                    return refuse("wrong_document_kind");
                }
                let (old, _) = self.version(&DocumentRef {
                    id: id.clone(),
                    revision: Revision(revision),
                })?;
                self.append_with(
                    id,
                    base_rev.get(),
                    h.generation,
                    old,
                    None,
                    Some(sql_number(revision.get())?),
                )?
            }
            _ => return Err(Error::CorruptData),
        };
        Ok(json!({"document":document}))
    }
    pub fn read(&mut self, document: DocumentRef, sid: Option<String>) -> Result<Value> {
        let (content, outline) = self.version(&document)?;
        let text = content.body();
        match sid {
            None => {
                Ok(json!({"document":document,"outline":outline,"sha256":hash(text.as_bytes())}))
            }
            Some(id) => {
                let s = outline.find(&id).map_err(invalid)?;
                Ok(json!({
                    "document":document,"section":s,"path":outline.path(s),
                    "heading":&text[s.start..s.body],"body":&text[s.body..s.end],
                    "subtree":&text[s.start..s.subtree_end]
                }))
            }
        }
    }
    pub fn export(&mut self, document: DocumentRef) -> Result<Value> {
        let (content, _) = self.version(&document)?;
        Ok(
            json!({"document":document,"body":content.body(),"sha256":hash(content.body().as_bytes())}),
        )
    }
    pub fn comments(&mut self, id: DocumentId, after: u64) -> Result<Value> {
        let h = self.head(&id)?.ok_or_else(|| invalid("not_found"))?;
        let rows = self.tx.query(
            "SELECT seq, c.rev, anchor, author, location FROM clade.comments c
             JOIN clade.comment_locations l USING(workspace,doc,seq)
             WHERE workspace=$1 AND doc=$2 AND seq>$3 AND l.rev=$4 ORDER BY seq LIMIT 50",
            &[
                &self.workspace.as_str(),
                &id.as_str(),
                &sql_number(after)?,
                &sql_number(h.reference.revision.0.get())?,
            ],
        )?;
        let comments: Vec<_> = rows
            .iter()
            .map(|r| {
                json!({
                    "seq":r.get::<_,i64>(0),"revision":r.get::<_,i64>(1),
                    "original":r.get::<_,Value>(2),"author":r.get::<_,String>(3),
                    "current":r.get::<_,Value>(4)
                })
            })
            .collect();
        Ok(json!({"head":h.reference,"comments":comments}))
    }
    pub fn lineage(&mut self, doc: DocumentRef) -> Result<Value> {
        let (content, outline) = self.version(&doc)?;
        let row=self.tx.query_one(
            "SELECT parent,restored_from,rules,digest FROM clade.outlines
             JOIN clade.revisions USING(workspace,doc,rev) WHERE workspace=$1 AND doc=$2 AND rev=$3",
            &[&self.workspace.as_str(),&doc.id.as_str(),&sql_number(doc.revision.0.get())?],
        )?;
        let source = match content {
            Content::ProjectIdeaV1 {
                origin, repository, ..
            } => json!({"origin":origin,"repository":repository}),
            Content::Idea {
                origin,
                distinct_from,
                ..
            } => json!({"origin":origin,"distinct_from":distinct_from}),
            Content::Page {
                origin,
                class,
                repository,
                ..
            } => json!({"origin":origin,"class":class,"repository":repository}),
            Content::ProjectDesignV1 {
                idea, repository, ..
            }
            | Content::Design {
                idea, repository, ..
            } => json!({"idea":idea,"repository":repository}),
            Content::ProjectPlanV1 {
                design,
                generation,
                acceptance: Some(binding),
                ..
            } => json!({"design":design,"generation":generation,"acceptance":binding}),
            Content::ProjectPlanV1 {
                design, generation, ..
            }
            | Content::Plan {
                design, generation, ..
            } => json!({"design":design,"generation":generation}),
        };
        Ok(json!({
            "document":doc,"parent":row.get::<_,Option<i64>>(0),
            "restored_from":row.get::<_,Option<i64>>(1),"rules":row.get::<_,i32>(2),
            "sha256":row.get::<_,String>(3),"source":source,"mapping":outline
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn context_requires_evidence_and_a_word_boundary() {
        let key = "abcdefghijklmnopqrstuv";
        let old = format!("{key}: ON\nB{key}: OFF\n");
        let new = format!("{key}: OFF\nB{key}: ON\n");
        assert!(!same_context(
            &old,
            old.find("ON").unwrap(),
            &new,
            new.find("ON").unwrap(),
            2
        ));
        assert!(!same_context("A: ON\nBA: OFF", 3, "A: OFF\nBA: ON", 11, 2));
        assert!(!same_context("Alpha\nON", 6, "Beta\nON", 5, 2));
        assert!(same_context("中文 anchor", 7, "now 中文 anchor", 11, 6));
    }
}
