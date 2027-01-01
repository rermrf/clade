//! Run only via tests/postgres/check.ps1 -M2, with disposable Compose services.
#![cfg(feature = "simulation")]
mod support;
use serde_json::{Value, json};
use support::*;

fn write(c: Cli, id: &str, cmd: Value) -> Value {
    c.apply(json!({"request_id":id,"command":cmd}))
}
fn note(c: Cli, id: &str, body: &str) -> Value {
    write(
        c,
        id,
        json!({"op":"page","id":id,"class":"note","body":body}),
    )
}
fn doc(id: &str, rev: u64) -> Value {
    json!({"id":id,"revision":rev})
}
fn replace(c: Cli, id: &str, base: u64, body: &str) -> Value {
    write(
        c,
        &format!("change-{id}-{base}"),
        json!({"op":"replace","id":id,"base_rev":base,"body":body,"confirm_rewrite":true}),
    )
}
fn search(term: &str, mode: &str) -> Value {
    json!({"op":"search","term":term,"mode":mode})
}

#[test]
#[ignore = "requires Docker Compose: check.ps1 -M2"]
fn local_lance_search_staleness_and_revocation() {
    let c = Cli::new("search");
    c.setup();
    let other = Cli::new("neighbor");
    note(other, "secret", "# CSV\nnot visible");
    note(
        c,
        "N",
        "# CSV 导出\nexportFilteredTasks never forward private notes",
    );
    let mut query = search("exportFilteredTasks", "hybrid");
    query["context"] = json!({"repository":"tasks","path":"src/tasks/export.rs"});
    assert_eq!(c.query(query.clone())["degraded"], "index_stale");
    let first = c.call(&["reindex", "build-1"], None);
    assert!(first["blocks"].is_number(), "{first}");
    assert_eq!(c.call(&["reindex", "build-1"], None), first);
    assert_eq!(c.work("build-1")["error"], "request_id_conflict");
    let result = c.query(query.clone());
    assert_eq!(result["backend"], "lance", "{result}");
    assert!(result["degraded"].is_null(), "{result}");
    assert_eq!(result["rules"][0]["document"], doc("DES-35", 1));
    assert_eq!(result["hits"][0]["document"], doc("N", 1));
    assert!(!result.to_string().contains("secret"));
    let offline = c.call_with(
        &["query", "-"],
        Some(query.clone()),
        &[("CLADE_LANCE_CONTAINER", "off")],
    );
    assert_eq!(offline["degraded"], "index_unavailable");
    assert_eq!(offline["hits"][0]["document"], doc("N", 1));
    let text = c.call_with(
        &["query", "-"],
        Some(query.clone()),
        &[("CLADE_EMBEDDINGS", "off")],
    );
    assert_eq!(text["degraded"], "embedding_unavailable");
    assert_eq!(text["rules"], result["rules"]);
    assert_eq!(text["hits"][0]["document"], doc("N", 1));
    assert_eq!(other.query(query.clone())["hits"], json!([]));
    assert_eq!(
        replace(c, "N", 1, "# New\nversion two")["document"],
        doc("N", 2)
    );
    let stale = c.query(query.clone());
    assert_eq!(stale["degraded"], "index_stale");
    assert_eq!(stale["hits"], json!([]));
    assert_eq!(stale["rules"], result["rules"]);
    assert!(
        c.call(&["reindex", "build-2"], None)["generation"].as_i64() > first["generation"].as_i64()
    );
    let fresh = c.query(search("version", "text"));
    assert_eq!(fresh["hits"][0]["document"], doc("N", 2));
    let mut db = connect("postgres");
    db.execute(
        "UPDATE clade.workspaces SET owner_name='elsewhere' WHERE workspace='search'",
        &[],
    )
    .unwrap();
    for denied in [
        c.query(query),
        c.query(json!({"op":"export","document":doc("N",1)})),
        c.call(&["reindex", "build-2"], None),
        c.query(json!({"op":"comments","id":"N","after":0})),
        c.query(json!({"op":"outline","document":doc("N",1)})),
    ] {
        assert_eq!(
            denied,
            json!({"schema":"clade.m1.v1","error":"unauthorized"})
        );
    }
}

#[test]
#[ignore = "requires Docker Compose: check.ps1 -M2"]
fn upgrade_backfills_m1_without_editing_history() {
    connect("postgres")
        .batch_execute("CREATE DATABASE m1_legacy")
        .unwrap();
    let mut db = connect("m1_legacy");
    db.batch_execute(include_str!("../crates/store/migrations/001.sql"))
        .unwrap();
    db.batch_execute("BEGIN; INSERT INTO clade.installation VALUES(true,1,false); INSERT INTO clade.workspaces(workspace) VALUES('old');INSERT INTO clade.documents(workspace,doc,head,generation) VALUES('old','D',2,1);").unwrap();
    for (r, text) in [(1i64, "## 🦀\r\n起点"), (2, "## 🦀\r\n第二版")] {
        let snapshot = json!({"kind":"design","idea":doc("I",1),"repository":"repo","draft":{"scope":"current_page","paths":["src/**"],"body":text}});
        db.execute("INSERT INTO clade.revisions(workspace,doc,rev,parent,snapshot) VALUES('old','D',$1,$2,$3)",&[&r,&(r>1).then_some(r-1),&snapshot]).unwrap();
    }
    db.batch_execute("COMMIT").unwrap();
    let c = Cli {
        workspace: "old",
        profile: "production",
        db: "m1_legacy",
    };
    // Force DDL failure mid-upgrade. The old rows and original schema survive.
    db.batch_execute("CREATE TABLE clade.catalog (sentinel integer)")
        .unwrap();
    assert_eq!(c.call(&["migrate"], None)["error"], "database_error");
    let intact = db
        .query_one(
            "SELECT to_regclass('clade.outlines') IS NULL, count(*) FROM clade.revisions",
            &[],
        )
        .unwrap();
    assert!(intact.get::<_, bool>(0));
    assert_eq!(intact.get::<_, i64>(1), 2);
    db.batch_execute("ALTER TABLE clade.catalog RENAME TO injected_sentinel")
        .unwrap();
    let installed = c.call(&["migrate"], None);
    assert_eq!(installed["knowledge_version"], 2);
    let storage: i32 = db
        .query_one(
            "SELECT version FROM clade.installation WHERE singleton",
            &[],
        )
        .unwrap()
        .get(0);
    assert_eq!(storage, 13); // Only current online readers may use this database.
    assert_eq!(installed["storage_version"], 13);
    assert!(
        db.execute("UPDATE clade.installation SET version=1", &[])
            .is_err()
    );
    assert_eq!(installed["simulation"], false, "{installed}");
    assert_eq!(c.call(&["migrate"], None), installed);
    assert_eq!(
        c.query(json!({"op":"export","document":doc("D",1)}))["body"],
        "## 🦀\r\n起点"
    );
    let lineage = c.query(json!({"op":"lineage","document":doc("D",2)}));
    assert_eq!(lineage["parent"], 1);
    assert_eq!(lineage["mapping"]["sections"][1]["via"], "path");
}

#[test]
#[ignore = "requires Docker Compose: check.ps1 -M2"]
fn comments_are_original_even_when_duplicate_headings_swap() {
    let c = Cli::new("comments");
    let md = "# Parent\r\n中文 anchor\r\n## B\nA\n## B\nZ";
    assert_eq!(note(c, "P", md)["document"], doc("P", 1));
    for (id, sid, offset, quote) in [
        ("one", "s1", 7, "anchor"),
        ("two", "s2", 0, "A"),
        ("bad", "s1", 1, "中文"),
    ] {
        let result = write(
            c,
            id,
            json!({"op":"comment","document":doc("P",1),"sid":sid,"offset":offset,"quote":quote,"message":"review"}),
        );
        if id == "bad" {
            assert_eq!(result["error"], "invalid_anchor");
        } else {
            assert!(result["comment"].is_number(), "{result}");
        }
    }
    let change = |id: &str, body: &str| {
        write(
            c,
            id,
            json!({"op":"patch_section","id":"P","base_rev":1,"sid":"s1","body":body}),
        )
    };
    assert_eq!(change("bad-fence", "```\n")["error"], "structure_changed");
    let results = race(
        || change("race1", "now 中文 anchor\r\n"),
        || change("race2", "not 中文 anchor\r\n"),
    );
    assert_eq!(
        results
            .iter()
            .filter(|r| r["document"] == doc("P", 2))
            .count(),
        1
    );
    assert_eq!(
        results
            .iter()
            .filter(|r| r["error"] == "revision_conflict")
            .count(),
        1
    );
    let comments = || c.query(json!({"op":"comments","id":"P","after":0}))["comments"].clone();
    assert_eq!(comments()[0]["current"]["offset"], 11);
    assert_eq!(
        replace(c, "P", 2, "# Parent\nnow anchor anchor\n## B\nZ\n## B\nA")["document"],
        doc("P", 3)
    );
    let list = comments();
    assert_eq!(list[0]["current"]["status"], "needs_location");
    assert_eq!(list[1]["current"]["status"], "needs_location");
    assert_eq!(list[1]["original"]["quote"], "A");
    assert_eq!(
        c.query(json!({"op":"read","document":doc("P",1),"sid":"s2"}))["body"],
        "A\n"
    );
    assert_eq!(
        write(
            c,
            "restore",
            json!({"op":"restore","id":"P","base_rev":3,"revision":1})
        )["document"],
        doc("P", 4)
    );
    assert_eq!(
        c.query(json!({"op":"lineage","document":doc("P",4)}))["restored_from"],
        1
    );
    assert_eq!(
        c.query(json!({"op":"export","document":doc("P",4)}))["body"],
        md
    );
    assert_eq!(comments()[1]["current"]["status"], "needs_location");
}

#[test]
#[ignore = "requires Docker Compose: check.ps1 -M2"]
fn validate_all_writes_and_respect_frozen_design() {
    let c = Cli::new("contracts");
    c.setup();
    let patch = |id: &str, sid: &str, body: &str| json!({"op":"patch_section","id":id,"base_rev":1,"sid":sid,"body":body});
    assert_eq!(
        write(c, "frozen", patch("DES-35", "s0", "other"))["error"],
        "frozen"
    );
    let create = |id: &str, text: &str| {
        write(
            c,
            id,
            json!({"op":"page","id":"RFC","class":"rfc","body":text}),
        )
    };
    assert_eq!(
        create("bad", "# 非目标\nnone")["error"],
        "missing_required_section"
    );
    let valid = "# 非目标\nnone\n# 替代方案\nother\n# 风险\ntimeout";
    assert_eq!(create("valid", valid)["document"], doc("RFC", 1));
    assert_eq!(
        write(c, "blank", patch("RFC", "s3", ""))["error"],
        "invalid_required_section"
    );
    assert_eq!(
        write(
            c,
            "all",
            json!({"op":"replace","id":"RFC","base_rev":1,"body":"deleted","confirm_rewrite":false})
        )["error"],
        "rewrite_confirmation_required"
    );
    assert_eq!(
        replace(c, "RFC", 1, "deleted")["error"],
        "missing_required_section"
    );
    assert_eq!(
        c.query(json!({"op":"show","document":doc("RFC",1)}))["head"],
        1
    );
}

struct Batch(std::path::PathBuf);
impl Batch {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let root = std::env::temp_dir().join(format!("clade-m2-{}-{name}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let batch = Self(root);
        for (path, text) in files {
            std::fs::write(batch.0.join(path), text).unwrap();
        }
        batch
    }
    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }
}
impl Drop for Batch {
    fn drop(&mut self) {
        for path in std::fs::read_dir(&self.0).unwrap() {
            std::fs::remove_file(path.unwrap().path()).unwrap();
        }
        std::fs::remove_dir(&self.0).unwrap();
    }
}

#[test]
#[ignore = "requires Docker Compose: check.ps1 -M2"]
fn import_preview_binds_bytes_and_rolls_back_all_conflicts() {
    let c = Cli::new("imports");
    let md = "# 已完成\r\n已批准 🦀";
    let batch = Batch::new(
        "import",
        &[
            ("plan.md", md),
            ("spec.md", "# Notes"),
            ("test.txt", "other"),
        ],
    );
    let preview = || c.call(&["import", batch.path()], None);
    let a = preview();
    let files = a["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    let id = files[0]["id"].as_str().unwrap();
    let export = || c.query(json!({"op":"export","document":doc(id,1)}));
    assert_eq!(export()["error"], "not_found");
    let commit = |request: &str| {
        c.call(
            &[
                "import",
                batch.path(),
                request,
                a["digest"].as_str().unwrap(),
            ],
            None,
        )
    };
    std::fs::write(batch.0.join("plan.md"), "replacement").unwrap();
    assert_eq!(commit("changed")["error"], "preview_changed");
    assert_eq!(c.work("poll")["idle"], true);
    assert_eq!(commit("poll")["error"], "request_id_conflict");
    let audit = c.query(json!({"op":"audit","after":0}));
    assert!(!audit.to_string().contains("replacement"));
    let saved = connect("postgres")
        .query_one(
            "SELECT payload FROM clade.inbox WHERE workspace='imports' AND request_id='changed'",
            &[],
        )
        .unwrap();
    assert!(saved.get::<_, Value>(0).get("files").is_none());
    std::fs::write(batch.0.join("plan.md"), md).unwrap();
    let submitted = commit("accept");
    assert_eq!(submitted["files"], a["files"]);
    assert_eq!(commit("accept"), submitted);
    assert_eq!(export()["body"], md);
    assert_eq!(preview()["conflicts"].as_array().unwrap().len(), 2);
    assert_eq!(c.work("idle")["idle"], true);
    assert_eq!(
        c.query(json!({"op":"show","document":doc(id,1)}))["effective"],
        Value::Null
    );
    std::fs::write(batch.0.join("a.md"), "add first").unwrap();
    let b = preview();
    let result = c.call(
        &[
            "import",
            batch.path(),
            "conflict",
            b["digest"].as_str().unwrap(),
        ],
        None,
    );
    assert_eq!(result["error"], "revision_conflict");
    assert_eq!(
        c.query(json!({"op":"export","document":doc(b["files"][0]["id"].as_str().unwrap(),1)}))["error"],
        "not_found"
    );
}

#[test]
#[ignore = "requires Docker Compose: check.ps1 -M2"]
fn measured_import_rebuild_and_three_way_retrieval() {
    use std::{collections::BTreeMap, time::Instant};
    let c = Cli::new("evaluation");
    let files = [
        (
            "knowledge.md",
            include_str!("../docs/changes/clade/knowledge.md"),
        ),
        (
            "research.md",
            include_str!("../docs/changes/clade/research.md"),
        ),
        (
            "evidence.md",
            include_str!("../docs/changes/clade/evidence.md"),
        ),
        (
            "workflow.md",
            include_str!("../docs/changes/clade/workflow.md"),
        ),
        (
            "execution.md",
            include_str!("../docs/changes/clade/execution.md"),
        ),
        ("agents.md", include_str!("../AGENTS.md")),
        ("m0.md", include_str!("../fixtures/m0/README.md")),
        ("m1.md", include_str!("../fixtures/m1/README.md")),
        (
            "impl.md",
            include_str!("../.agents/skills/project-impl/SKILL.md"),
        ),
        ("rfc.md", include_str!("../docs/Clade-Rust-RFC.md")),
    ];
    let batch = Batch::new("evaluation", &files);
    let preview = c.call(&["import", batch.path()], None);
    let manifest = c.call(
        &[
            "import",
            batch.path(),
            "confirmed",
            preview["digest"].as_str().unwrap(),
        ],
        None,
    );
    let ids: BTreeMap<_, _> = manifest["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["path"].as_str().unwrap(), f["id"].as_str().unwrap()))
        .collect();
    // Create both an obsolete revision and a more recent exact reference.
    let current = ids["knowledge.md"];
    assert_eq!(
        replace(c, current, 1, &format!("{}\n", files[0].1))["document"],
        doc(current, 2)
    );
    let build = |id: &str| {
        let started = Instant::now();
        let out = c.call(&["reindex", id], None);
        println!("{id} {}ms {out}", started.elapsed().as_millis());
        assert!(out["blocks"].as_u64().unwrap() > 10);
        out
    };
    let before = build("first");
    let q = search("export_filtered_tasks", "hybrid");
    let reference = c.query(q.clone());
    assert_eq!(reference["backend"], "lance", "{reference}");

    let table = before["table"].as_str().unwrap();
    sdk(
        table,
        "require('@lancedb/lancedb').connect('/index').then(db=>db.dropTable(process.argv[1]))",
    );
    assert_eq!(c.query(q.clone())["degraded"], "index_unavailable");
    assert_eq!(
        c.query(json!({"op":"export","document":doc(current,1)}))["body"],
        files[0].1
    );
    let after = build("rebuilt");
    assert_ne!(before["table"], after["table"]);
    assert_eq!(before["blocks"], after["blocks"]);
    assert_eq!(c.query(q), reference);
    let queries: Vec<[String; 3]> =
        serde_json::from_str(include_str!("../fixtures/m2/queries.json")).unwrap();
    println!(
        "corpus={} bytes={} queries={}",
        preview["digest"],
        files.iter().map(|(_, v)| v.len()).sum::<usize>(),
        queries.len()
    );
    for mode in ["text", "vector", "hybrid"] {
        let mut times = vec![];
        let mut hits = BTreeMap::new();
        let mut length = 0;
        let mut refs = 0;
        for _ in 0..3 {
            for [group, term, target] in &queries {
                let start = Instant::now();
                let result = c.query(search(term, mode));
                times.push(start.elapsed().as_millis());
                assert_eq!(result["backend"], "lance", "{result}");
                assert!(result["degraded"].is_null());
                let matches = result["hits"].as_array().unwrap();
                assert!(matches.len() <= 5);
                let mut found = false;
                for h in matches {
                    let d = &h["document"];
                    let id = d["id"].as_str().unwrap();
                    refs += 1;
                    assert!(ids.values().any(|v| *v == id));
                    assert_eq!(d["revision"], if id == current { 2 } else { 1 });
                    found |= id == ids[target.as_str()];
                    length += h["excerpt"].as_str().unwrap().chars().count()
                        + h["path"].as_str().unwrap().chars().count();
                }
                *hits.entry(group).or_insert(0usize) += usize::from(found);
            }
        }
        times.sort_unstable();
        let n = times.len();
        println!(
            "{mode}: {hits:?} refs={refs} p50={}ms p95={}ms context_chars={:.1}",
            times[n.div_ceil(2) - 1],
            times[(n * 95).div_ceil(100) - 1],
            length as f64 / n as f64
        );
        assert!(hits.values().all(|v| *v > 0));
    }
}

#[test]
#[ignore = "requires Docker Compose: check.ps1 -M2"]
fn edited_switch_cannot_move_comment_to_unrelated_clause() {
    let c = Cli::new("quote");
    note(c, "P", "# Flags\nA: ON\nB: OFF\n");
    let result = write(
        c,
        "review",
        json!({"op":"comment","document":doc("P",1),"sid":"s1","offset":3,"quote":"ON","message":"A?"}),
    );
    assert!(result["comment"].is_number());
    let patch =
        json!({"op":"patch_section","id":"P","base_rev":1,"sid":"s1","body":"A: OFF\nB: ON\n"});
    assert_eq!(write(c, "edit", patch)["document"], doc("P", 2));
    let comments = c.query(json!({"op":"comments","id":"P","after":0}));
    assert_eq!(
        comments["comments"][0]["current"]["status"],
        "needs_location"
    );
}

#[test]
#[ignore = "requires Docker Compose: check.ps1 -M2"]
fn implicit_rewrite_and_empty_heading() {
    let c = Cli::new("rewrite");
    note(c, "P", "aaaaaaaaaa");
    let mut patch =
        json!({"op":"patch_section","id":"P","base_rev":1,"sid":"s0","body":"bbbbbbbbbb"});
    assert_eq!(
        write(c, "blocked", patch.clone())["error"],
        "rewrite_confirmation_required"
    );
    patch["confirm_rewrite"] = json!(true);
    assert_eq!(write(c, "allowed", patch)["document"], doc("P", 2));
    for (id, md, eol) in [("X", "# A", "\n"), ("Y", "Title\r\n===", "\r\n")] {
        note(c, id, md);
        let changed = write(
            c,
            &format!("patch-{id}"),
            json!({"op":"patch_section","id":id,"base_rev":1,"sid":"s1","body":"content","confirm_rewrite":true}),
        );
        assert_eq!(changed["document"], doc(id, 2), "{changed}");
        assert_eq!(
            c.query(json!({"op":"export","document":doc(id,2)}))["body"],
            format!("{md}{eol}content")
        );
    }
}

#[test]
#[ignore = "requires Docker Compose: check.ps1 -M2"]
fn rejected_rebuild_is_audited_and_idempotent() {
    let c = Cli::new("empty");
    let empty = c.call(&["reindex", "empty-build"], None);
    assert_eq!(empty["error"], "empty_index");
    note(c, "P", "not empty");
    assert_eq!(c.call(&["reindex", "empty-build"], None), empty);
    assert_eq!(c.work("empty-build")["error"], "request_id_conflict");
    let audit = c.query(json!({"op":"audit","after":0}));
    assert_eq!(audit["events"][0]["result"]["error"], "empty_index");
}

#[test]
#[ignore = "requires Docker Compose: check.ps1 -M2"]
fn repository_revocation_masks_old_index_and_history_in_one_workspace_only() {
    let left = Cli::new("left");
    let right = Cli::new("right");
    for (c, mark) in [(left, "red-tenant-only"), (right, "blue-tenant-only")] {
        c.setup();
        for (id, repo) in [("secret", "tasks"), ("public", "docs")] {
            let created = write(
                c,
                id,
                json!({"op":"page","id":id,"class":"note","repository":repo,"body":format!("# Shared\n{mark} {id} content")}),
            );
            assert_eq!(created["document"], doc(id, 1));
        }
        let indexed = c.call(&["reindex", "first"], None);
        assert!(indexed["table"].is_string(), "{indexed}");
    }
    let lookup = |c: Cli| c.query(search("content", "text"));
    for (c, excluded) in [(left, "blue-tenant-only"), (right, "red-tenant-only")] {
        let found = lookup(c);
        assert_eq!(found["backend"], "lance");
        assert_eq!(found["hits"].as_array().unwrap().len(), 2);
        let expected = if c.workspace == "left" {
            "red-tenant-only"
        } else {
            "blue-tenant-only"
        };
        for hit in found["hits"].as_array().unwrap() {
            assert!(
                hit["excerpt"].as_str().unwrap().starts_with(expected),
                "{hit}"
            );
        }
        assert!(!found.to_string().contains(excluded), "{found}");
    }
    let mut db = connect("postgres");
    db.execute(
        "INSERT INTO clade.repository_holds VALUES('left','tasks')",
        &[],
    )
    .unwrap();
    let fallback = lookup(left);
    assert_eq!(fallback["degraded"], "index_stale");
    assert_eq!(fallback["hits"][0]["document"], doc("public", 1));
    assert!(!fallback.to_string().contains("secret"));
    for id in ["secret", "DES-35", "PLAN-9"] {
        for op in ["outline", "show", "export", "lineage"] {
            assert_eq!(
                left.query(json!({"op":op,"document":doc(id,1)}))["error"],
                "not_found"
            );
        }
        assert_eq!(
            left.query(json!({"op":"comments","id":id,"after":0}))["error"],
            "not_found"
        );
    }
    assert_eq!(
        left.call(&["reindex", "first"], None)["error"],
        "unauthorized"
    );
    assert_eq!(
        left.query(json!({"op":"audit","after":0}))["error"],
        "unauthorized"
    );
    assert_eq!(left.apply(parse(DESIGN))["error"], "unauthorized");
    assert_eq!(
        left.query(json!({"op":"context","repository":"tasks","path":"src/tasks/foo"}))["error"],
        "unauthorized"
    );
    assert!(left.call(&["reindex", "limited"], None)["blocks"].is_number());
    let permitted = lookup(left);
    assert_eq!(permitted["backend"], "lance");
    assert_eq!(permitted["hits"].as_array().unwrap().len(), 1);
    assert_eq!(permitted["hits"][0]["document"], doc("public", 1));
    assert_eq!(lookup(right)["hits"].as_array().unwrap().len(), 2);
    db.execute(
        "DELETE FROM clade.repository_holds WHERE workspace='left'",
        &[],
    )
    .unwrap();
    assert_eq!(lookup(left)["hits"].as_array().unwrap().len(), 2);
}

#[test]
#[ignore = "requires Docker Compose: check.ps1 -M2"]
fn failed_vector_keeps_fts_and_rebuild_retires_old_tables() {
    let c = Cli::new("degraded");
    note(c, "P", "exportFilteredTasks");
    let first = c.call(&["reindex", "one"], None);
    let table = first["table"].as_str().unwrap();

    // Keep the actual token postings but remove the vector column in this test generation.
    sdk(
        table,
        "const l=require('@lancedb/lancedb');l.connect('/index').then(async db=>{const t=await db.openTable(process.argv[1]);await t.dropColumns(['vector']);})",
    );
    let result = c.query(search("export filtered", "hybrid"));
    assert_eq!(result["degraded"], "vector_unavailable", "{result}");
    assert_eq!(result["backend"], "lance");
    assert_eq!(result["hits"][0]["document"], doc("P", 1));
    let failed = c.call_with(
        &["reindex", "orphan"],
        None,
        &[("CLADE_LANCE_CONTAINER", "off")],
    );
    assert_eq!(failed["error"], "index_unavailable");
    let mut db = connect("postgres");
    db.execute("UPDATE clade.index_builds SET started=clock_timestamp()-interval '11 minutes' WHERE workspace='degraded' AND NOT published",&[]).unwrap();
    let second = c.call(&["reindex", "two"], None);
    assert_eq!(second["collected"], 1, "{second}");
    let tombstone: String = db
        .query_one(
            "SELECT name FROM clade.index_builds WHERE workspace='degraded' AND disposable",
            &[],
        )
        .unwrap()
        .get(0);
    // Simulate an abandoned producer finally writing AFTER an absent-table sweep.
    sdk(
        &tombstone,
        "require('@lancedb/lancedb').connect('/index').then(db=>db.createTable(process.argv[1],[{late:1}]))",
    );
    db.execute("UPDATE clade.index_builds SET swept_at=clock_timestamp()-interval '11 minutes' WHERE workspace='degraded' AND disposable",&[]).unwrap();
    let third = c.call(&["reindex", "three"], None);
    assert_eq!(third["collected"], 2, "{third}");
    sdk(
        &tombstone,
        "require('@lancedb/lancedb').connect('/index').then(async db=>{if((await db.tableNames()).includes(process.argv[1]))process.exitCode=1;})",
    );
    sdk(
        table,
        "require('@lancedb/lancedb').connect('/index').then(async db=>{if((await db.tableNames()).includes(process.argv[1]))process.exitCode=1;})",
    );
    assert_eq!(c.query(search("export", "hybrid"))["backend"], "lance");
}

fn sdk(table: &str, script: &str) {
    let endpoint = std::env::var("CLADE_DOCKER_ENDPOINT").unwrap();
    assert!(endpoint.starts_with("npipe:////./pipe/") || endpoint.starts_with("unix:///"));
    let id = std::env::var("CLADE_LANCE_CONTAINER").unwrap();
    assert!(
        std::process::Command::new("docker")
            .args([
                "--host", &endpoint, "exec", &id, "timeout", "45", "node", "-e", script, table
            ])
            .status()
            .unwrap()
            .success()
    );
}

#[test]
#[ignore = "requires Docker Compose: check.ps1 -M2"]
fn empty_after_hold_has_stable_refusal_and_does_not_contact_remote_docker() {
    let c = Cli::new("all_held");
    let created = write(
        c,
        "p",
        json!({"op":"page","id":"N","class":"note","repository":"repo","body":"private"}),
    );
    assert_eq!(created["document"], doc("N", 1));
    let denied = c.call_with(
        &["reindex", "unsafe-endpoint"],
        None,
        &[("CLADE_DOCKER_ENDPOINT", "tcp://invalid.invalid:1")],
    );
    assert_eq!(denied["error"], "index_unavailable");
    connect("postgres")
        .execute(
            "INSERT INTO clade.repository_holds VALUES('all_held','repo')",
            &[],
        )
        .unwrap();
    let refused = c.call(&["reindex", "limited"], None);
    assert_eq!(refused["error"], "empty_index");
    assert_eq!(c.call(&["reindex", "limited"], None), refused);
    assert_eq!(
        c.call(&["reindex", "unsafe-endpoint"], None)["error"],
        "unauthorized"
    );
}
