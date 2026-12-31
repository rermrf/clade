//! Immutable Lance generations. PostgreSQL owns the ordinal map, heads,
//! permissions and displayed text; the untrusted index only proposes ranks.
use crate::{
    Context, Error, Result, Store, decode, lance, lock_workspace,
    model::{Content, PathContext, SearchMode},
    ranking::{self, MODEL, Postings},
    refuse,
};
use clade_engine::sections::Outline;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Serialize, Deserialize)]
struct Block {
    doc: String,
    rev: i64,
    sid: String,
    part: usize,
    start: usize,
    end: usize,
}

pub(crate) struct Build {
    generation: i64,
    table: String,
    blocks: Vec<Block>,
    model: Postings,
    collected: Vec<String>,
    cleanup_pending: usize,
}

fn unavailable() -> Error {
    Error::Refused(json!({"error":"index_unavailable"}))
}
fn embedding_enabled() -> bool {
    matches!(
        std::env::var("CLADE_EMBEDDINGS").as_deref(),
        Err(std::env::VarError::NotPresent) | Ok("local")
    )
}

// Split on scalar boundaries, preferring whole lines. The heading prefix is
// part of the 1200-scalar budget, not part of the quoted original range.
fn chunks(
    text: &str,
    section: &clade_engine::sections::Section,
    prefix: &str,
) -> Vec<(usize, usize, Vec<String>)> {
    let mut start = section.body;
    let mut out = vec![];
    let count = 1200 - prefix.chars().count().min(256);
    loop {
        let rest = &text[start..section.end];
        let end = if let Some((max, _)) = rest.char_indices().nth(count) {
            let split = rest[..max]
                .rfind('\n')
                .filter(|p| *p >= max / 2)
                .map_or(max, |p| p + 1);
            start + split
        } else {
            section.end
        };
        let terms = ranking::tokens(&format!("{prefix} {}", &text[start..end]));
        if !terms.is_empty() {
            out.push((start, end, terms));
        }
        if end == section.end {
            break;
        }
        start = end;
    }
    out
}

/// No excerpt hydration for an execution device. The optional index can only
/// reorder the already disclosed references. Recheck the generation after I/O.
pub(crate) struct Nominations {
    table: Option<String>,
    ranks: Option<Vec<(usize, f64)>>,
}
impl Nominations {
    pub(crate) fn interrupted() -> Self {
        Self {
            table: None,
            ranks: None,
        }
    }
    pub(crate) fn query(
        table: Option<String>,
        paths: &[String],
        deadline: std::time::Instant,
    ) -> Self {
        let ranks = table.as_ref().and_then(|t| {
            let terms = ranking::tokens(&paths.join(" "));
            let text = terms.into_iter().take(32).collect::<Vec<_>>().join(" ");
            let v =
                lance::request_until(json!({"table":t,"text":text,"vector":null}), Some(deadline))?;
            if v["failed"] != "" {
                return None;
            }
            Some(ranking::rank(
                serde_json::from_value(v).ok()?,
                SearchMode::Text,
                true,
            ))
        });
        Self { table, ranks }
    }
}
impl Context<'_, '_> {
    pub(crate) fn section_index(&mut self) -> Result<Option<String>> {
        Ok(self.tx.query_opt("SELECT active FROM clade.catalog WHERE workspace=$1 AND indexed=generation AND model=$2 AND active IS NOT NULL", &[&self.workspace.as_str(),&MODEL])?.map(|r|r.get(0)))
    }
    pub(crate) fn section_hits(
        &mut self,
        selection: Nominations,
        allowed: &[Value],
    ) -> Result<Value> {
        let catalog = self.tx.query_opt(
            "SELECT generation,active,blocks FROM clade.catalog WHERE workspace=$1",
            &[&self.workspace.as_str()],
        )?;
        let generation = catalog.as_ref().map_or(0, |r| r.get::<_, i64>(0));
        let mut hits = vec![];
        let mut degradation = vec![];
        if selection.table.is_none() || selection.table != self.section_index()? {
            degradation.push("index_stale");
        } else if let Some(ranks) = selection.ranks {
            let blocks: Vec<Block> = decode(catalog.ok_or(Error::CorruptData)?.get(2))?;
            for (ordinal, _) in ranks {
                let Some(b) = blocks.get(ordinal) else {
                    continue;
                };
                if let Some(item) = allowed.iter().find(|v| {
                    v["source"]["document"]["id"] == b.doc
                        && v["source"]["document"]["revision"] == b.rev
                        && v["source"]["sid"] == b.sid
                }) && !hits.contains(&item["source"])
                {
                    hits.push(item["source"].clone());
                    if hits.len() == 5 {
                        break;
                    }
                }
            }
        } else {
            degradation.push("index_unavailable");
        }
        if !degradation.is_empty() {
            hits.extend(allowed.iter().take(5).map(|r| r["source"].clone()));
        }
        Ok(
            json!({"kind":"nominated","hits":hits,"generation":generation,"model":MODEL,"degradation":degradation}),
        )
    }
}

impl Store {
    // Phase one: read a consistent workspace snapshot. Any intervening append
    // advances the catalog, invalidating phase two even if text was restored.
    pub(crate) fn prepare_index(&mut self, id: &str) -> Result<Option<Build>> {
        let ws = self.workspace.as_str();
        let mut tx = Self::transaction(&mut self.client)?;
        lock_workspace(&mut tx, ws, self.simulation)?;
        if tx
            .query_opt(
                "SELECT 1 FROM clade.inbox WHERE workspace=$1 AND request_id=$2",
                &[&ws, &id],
            )?
            .is_some()
        {
            return Ok(None);
        }
        let Some(meta) = tx.query_opt(
            "SELECT generation, 'm2_' || replace(gen_random_uuid()::text,'-','')
             FROM clade.catalog WHERE workspace=$1",
            &[&ws],
        )?
        else {
            return refuse("empty_index");
        };
        let generation = meta.get(0);
        let table: String = meta.get(1);
        // Reject a large snapshot before loading its text and occurrences.
        let size = tx.query_one(
            "SELECT count(*),sum(jsonb_array_length(outline->'sections'))
             FROM clade.visible_documents JOIN clade.outlines USING(workspace,doc)
             WHERE workspace=$1 AND head=rev",
            &[&ws],
        )?;
        if size.get::<_, i64>(0) > 512 || size.get::<_, Option<i64>>(1).unwrap_or(0) > 8704 {
            return refuse("index_budget");
        }
        // Only this workspace's obsolete tables qualify. Mark them ineligible
        // for activation before any removal, including interrupted builds.
        let obsolete = tx
            .query(
                "UPDATE clade.index_builds b SET disposable=true, swept_at=clock_timestamp()
             WHERE workspace=$1 AND name IN (
                SELECT name FROM clade.index_builds JOIN clade.catalog USING(workspace)
                WHERE workspace=$1 AND active IS DISTINCT FROM name
                  AND (published OR started < clock_timestamp()-interval '10 minutes')
                  AND (swept_at IS NULL OR swept_at < clock_timestamp()-interval '10 minutes')
                ORDER BY swept_at NULLS FIRST, started LIMIT 8) RETURNING name",
                &[&ws],
            )?
            .into_iter()
            .map(|r| r.get::<_, String>(0))
            .collect::<Vec<_>>();
        tx.execute(
            "INSERT INTO clade.index_builds(workspace,name) VALUES($1,$2)",
            &[&ws, &table],
        )?;
        let docs = tx.query(
            "SELECT doc, head, snapshot, outline FROM clade.visible_documents
             JOIN clade.revisions USING(workspace,doc) JOIN clade.outlines USING(workspace,doc,rev)
             WHERE workspace=$1 AND head=rev ORDER BY doc COLLATE \"C\"",
            &[&ws],
        )?;
        tx.commit()?;
        let mut blocks = Vec::new();
        let mut corpus = Vec::new();
        let mut bytes = 0;
        for row in docs {
            let doc: String = row.get(0);
            let rev = row.get(1);
            let c: Content = decode(row.get(2))?;
            let layout: Outline = decode(row.get(3))?;
            let text = c.body();
            for section in &layout.sections {
                if section.level == 0 && text[..section.end].trim().is_empty() {
                    continue;
                }
                let path = layout.path(section).join(" ");
                let prefix = format!("{doc} {path}")
                    .chars()
                    .take(256)
                    .collect::<String>();
                for (part, (start, end, terms)) in
                    chunks(text, section, &prefix).into_iter().enumerate()
                {
                    bytes += terms.iter().map(String::len).sum::<usize>();
                    if blocks.len() >= 8192 || bytes > 8 * 1024 * 1024 {
                        return refuse("index_budget");
                    }
                    blocks.push(Block {
                        doc: doc.clone(),
                        rev,
                        sid: section.sid.clone(),
                        part,
                        start,
                        end,
                    });
                    corpus.push(terms);
                }
            }
        }
        if blocks.is_empty() {
            return refuse("empty_index");
        }
        if !embedding_enabled() {
            return refuse("embedding_unavailable");
        }
        let model = ranking::learn(&corpus);
        let rows = corpus.iter().enumerate().map(|(ordinal,terms)| json!({
            "ordinal":ordinal, "terms":terms.join(" "), "vector":ranking::embed(terms,&model)
        })).collect::<Vec<_>>();
        let reply = lance::request(json!({"table":table,"rows":rows,"prune":obsolete}))
            .ok_or_else(unavailable)?;
        let collected: Vec<String> = decode(reply["collected"].clone())?;
        if collected.len() > obsolete.len() || collected.iter().any(|x| !obsolete.contains(x)) {
            return Err(unavailable());
        }
        if reply["count"] != blocks.len() {
            return Err(unavailable());
        }
        Ok(Some(Build {
            generation,
            table,
            blocks,
            cleanup_pending: obsolete.len() - collected.len(),
            collected,
            model,
        }))
    }

    pub(crate) fn search(
        &mut self,
        term: String,
        mode: SearchMode,
        context: Option<PathContext>,
    ) -> Result<Value> {
        let terms = ranking::tokens(&term);
        if term.len() > 256 || terms.is_empty() {
            return refuse("invalid_query");
        }
        let ws = self.workspace.as_str();
        let mut tx = Self::transaction(&mut self.client)?;
        lock_workspace(&mut tx, ws, self.simulation)?;
        let meta = tx.query_opt(
            "SELECT generation,indexed,active,model,postings FROM clade.catalog WHERE workspace=$1",
            &[&ws],
        )?;
        tx.commit()?;
        let mut degraded = None;
        let mut selected = None;
        let mut ranking = vec![];
        if let Some(m) = meta
            && m.get::<_, Option<i64>>(1) == Some(m.get(0))
            && m.get::<_, Option<String>>(3).as_deref() == Some(MODEL)
        {
            let table: String = m.get(2);
            let model: Postings = decode(m.get(4))?;
            let vector = if mode == SearchMode::Text {
                None
            } else if embedding_enabled() {
                Some(ranking::embed(&terms, &model))
            } else {
                degraded = Some("embedding_unavailable");
                None
            };
            let text = (mode != SearchMode::Vector || vector.is_none()).then(|| terms.join(" "));
            if let Some(res) = lance::request(json!({"table":table,"text":text,"vector":vector}))
                && let Some(failed) = res["failed"].as_str().map(str::to_owned)
                && let Ok(lists) = serde_json::from_value(res)
            {
                match failed.as_str() {
                    "vector" => degraded = Some("vector_unavailable"),
                    "text" => degraded = Some("text_unavailable"),
                    "" => {}
                    _ => return Err(unavailable()),
                }
                let short = term.chars().count() <= 8
                    || term.contains('_')
                    || term.chars().any(char::is_uppercase);
                ranking = ranking::rank(lists, mode, short);
                selected = Some(table);
            } else {
                degraded = Some("index_unavailable");
            }
        } else {
            degraded = Some("index_stale");
        }
        // Never keep a database transaction open during SDK I/O. Reacquire
        // authority before reading any excerpt, including the fallback path.
        let mut tx = Self::transaction(&mut self.client)?;
        lock_workspace(&mut tx, ws, self.simulation)?;
        let mut ctx = Context {
            tx: &mut tx,
            workspace: &self.workspace,
            request: "",
        };
        let rules = if let Some(p) = context {
            ctx.rules(&p.repository, &p.path)?
        } else {
            vec![]
        };
        let results = if let Some(table) = selected {
            let matches = ctx.hydrate(&table, ranking, &rules)?;
            if matches.is_none() {
                degraded = Some("index_stale");
            }
            matches
        } else {
            None
        };
        let backend = if results.is_some() {
            "lance"
        } else {
            "postgres"
        };
        let hits = match results {
            Some(v) => v,
            None => ctx.fallback(&term)?,
        };
        tx.commit()?;
        Ok(
            json!({"backend":backend,"mode":mode,"degraded":degraded,"rules":rules,"hits":hits,"model":MODEL}),
        )
    }
}

impl Context<'_, '_> {
    fn hydrate(
        &mut self,
        table: &str,
        ranking: Vec<(usize, f64)>,
        rules: &[crate::documents::Rule],
    ) -> Result<Option<Vec<Value>>> {
        let ws = self.workspace.as_str();
        let Some(row) = self.tx.query_opt(
            "SELECT blocks FROM clade.catalog
             WHERE workspace=$1 AND active=$2 AND indexed=generation AND model=$3",
            &[&ws, &table, &MODEL],
        )?
        else {
            return Ok(None);
        };
        let map: Vec<Block> = decode(row.get(0))?;
        let mut seen = BTreeSet::new();
        let mut hits = vec![];
        for (ordinal, score) in ranking {
            let Some(block) = map.get(ordinal) else {
                continue;
            };
            if !seen.insert(&block.doc) {
                continue;
            }
            let Some(row) = self.tx.query_opt(
                "SELECT snapshot,outline,effective FROM clade.visible_documents
                 JOIN clade.revisions USING(workspace,doc)
                 JOIN clade.outlines USING(workspace,doc,rev)
                 WHERE workspace=$1 AND doc=$2 AND head=rev AND rev=$3",
                &[&ws, &block.doc, &block.rev],
            )?
            else {
                continue;
            };
            let content: Content = decode(row.get(0))?;
            let layout: Outline = decode(row.get(1))?;
            let section = layout.find(&block.sid).map_err(|_| Error::CorruptData)?;
            if block.start < section.body || block.end > section.end {
                return Err(Error::CorruptData);
            }
            let excerpt = content
                .body()
                .get(block.start..block.end)
                .ok_or(Error::CorruptData)?;
            let effective = row.get::<_, Option<i64>>(2) == Some(block.rev);
            let related = rules
                .iter()
                .any(|rule| !rule.suspended && rule.document.id.as_str() == block.doc);
            let boost = if related {
                1.15
            } else if effective {
                1.05
            } else {
                1.0
            };
            let path = layout.path(section).join(" / ");
            hits.push((
                score * boost,
                json!({
                    "document":{"id":block.doc,"revision":block.rev},
                    "sid":block.sid,"part":block.part,"start":block.start,"end":block.end,
                    "path":path.chars().take(256).collect::<String>(),"effective":effective,
                    "excerpt":excerpt.chars().take(320).collect::<String>(),
                    "truncated":excerpt.chars().count()>320 || path.chars().count()>256
                }),
            ));
            if hits.len() >= 20 {
                break;
            }
        }
        hits.sort_by(|a, b| b.0.total_cmp(&a.0));
        Ok(Some(hits.into_iter().take(5).map(|(_, v)| v).collect()))
    }

    pub(crate) fn activate(&mut self, build: Build) -> Result<Value> {
        let ws = self.workspace.as_str();
        if self.tx.execute(
            "UPDATE clade.index_builds SET published=true WHERE workspace=$1 AND name=$2 AND NOT disposable",
            &[&ws,&build.table],
        )?!=1{return refuse("index_stale");}
        self.tx.execute(
            // Keep a small tombstone for unpublished writers. Such a writer
            // can still create a physical table after the first sweep. The
            // fence prevents activation and subsequent sweeps revisit it.
            "DELETE FROM clade.index_builds WHERE workspace=$1 AND disposable AND published AND name=ANY($2)",
            &[&ws, &build.collected],
        )?;
        let changed = self.tx.execute(
            "UPDATE clade.catalog SET indexed=generation,active=$3,model=$4,blocks=$5,postings=$6
             WHERE workspace=$1 AND generation=$2",
            &[
                &self.workspace.as_str(),
                &build.generation,
                &build.table,
                &MODEL,
                &json!(build.blocks),
                &json!(build.model),
            ],
        )?;
        if changed != 1 {
            return refuse("index_stale");
        }
        Ok(
            json!({"generation":build.generation,"table":build.table,"model":MODEL,"blocks":build.blocks.len(),"collected":build.collected.len(),"cleanup_pending":build.cleanup_pending}),
        )
    }

    fn fallback(&mut self, term: &str) -> Result<Vec<Value>> {
        let rows = self.tx.query(
            "SELECT doc,head,snapshot,outline FROM clade.visible_documents
             JOIN clade.revisions USING(workspace,doc) JOIN clade.outlines USING(workspace,doc,rev)
             WHERE workspace=$1 AND head=rev AND
                (strpos(lower(coalesce(snapshot->>'body',snapshot#>>'{draft,body}')),lower($2))>0
                 OR strpos(lower(doc),lower($2))>0) ORDER BY doc LIMIT 5",
            &[&self.workspace.as_str(), &term],
        )?;
        let mut results = vec![];
        for r in rows {
            let c: Content = decode(r.get(2))?;
            let layout: Outline = decode(r.get(3))?;
            let lower = term.to_lowercase();
            let s = layout
                .sections
                .iter()
                .find(|s| c.body()[s.start..s.end].to_lowercase().contains(&lower))
                .or_else(|| layout.sections.first())
                .ok_or(Error::CorruptData)?;
            let excerpt = c.body()[s.start..s.end]
                .chars()
                .take(320)
                .collect::<String>();
            results.push(json!({"document":{"id":r.get::<_,String>(0),"revision":r.get::<_,i64>(1)},"sid":s.sid,"excerpt":excerpt,"truncated":excerpt.len()<s.end-s.start}));
        }
        Ok(results)
    }
}
