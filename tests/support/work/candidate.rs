use super::*;
use clade_engine::project::candidate::{EDITOR, File, TEST, component, oid, tree};

const WRITES: [&str; 2] = ["src/catalog/search.cjs", "src/catalog/search.test.cjs"];
pub(super) fn configure(c: &mut Value) {
    c["write_rules"][0]["path"] = json!(WRITES[0]);
    c["write_rules"][1]["path"] = json!(WRITES[1]);
    c["toolchain"]["tools"] = json!([component(TEST), component(EDITOR)]);
    c["toolchain"]["image_digest"] = json!(std::env::var("CLADE_TEST_IMAGE").unwrap());
    c["budgets"]["seconds"] = json!(120);
    c["budgets"]["bytes"] = json!(131072);
}

pub(super) fn sealed_lab(name: &'static str) -> (Lab, Vec<File>) {
    let mut lab = Lab::new(name);
    let mut authority = parse(AUTH);
    let mut reader = parse(include_str!("../../../fixtures/m5-5/reader.json"));
    reader["capability"] = parse(include_str!("../../../fixtures/m5-5/editor-cap.json"));
    reader["optional"] = json!([]);
    authority["reader"] = reader;
    let files: Vec<File> = serde_json::from_value(json!([
        {"path":"go.sum","text":"go.sum"},
        {"path":"private.md","text":"UNREAD-CONTENT"},
        {"path":WRITES[0],"text":"module.exports = () => false;\n"}
    ]))
    .unwrap();
    let root = tree(&files).unwrap();
    let commit = format!(
        "tree {}\nauthor Fixture <fixture@example.invalid> 1000000000 +0000\ncommitter Fixture <fixture@example.invalid> 1000000000 +0000\n\nbase\n",
        root.value.as_str()
    );
    let base = oid("commit", commit.as_bytes());
    authority["tree"] = json!(root);
    authority["base"] = json!(base);
    authority["editor"] = json!({"files":files,"commit":commit,"model_image":std::env::var("CLADE_MODEL_IMAGE").unwrap()});
    lab.proposal["base"] = json!(base);
    lab.proposal["paths"] = json!(WRITES);
    let mut bad = authority.clone();
    bad["editor"]["files"][1]["text"] = json!("wrong");
    lab.authority(&bad);
    lab.apply(
        "work.propose",
        "bad-base",
        0,
        &lab.proposal,
        Some("baseline_mismatch"),
    );
    if matches!(name, "work_renew" | "work_elapsed") {
        authority["ttl_seconds"] = json!(24);
    }
    lab.authority(&authority);
    lab.propose("first", 0);
    (lab, files)
}

#[test]
#[ignore = "isolated Docker, Chrome, PostgreSQL: check.ps1 -M3"]
fn editor_seals_one_reconstructible_tree() {
    let (mut lab, files) = sealed_lab("work_editor");
    lab.browser();
    for table in [
        "jobs",
        "delivery_intents",
        "delivery_dispatches",
        "as_built",
    ] {
        assert_eq!(lab.count(table), 0);
    }
    let dual = std::env::var("CLADE_M4_HANDOFF").as_deref() == Ok("yes");
    assert_eq!(lab.count("change_sets"), if dual { 3 } else { 2 });
    for table in ["candidate_parts", "change_sets"] {
        assert!(
            lab.db
                .execute(&format!("DELETE FROM clade.{table}"), &[])
                .is_err()
        );
    }
    assert!(lab.db.query_one("SELECT NOT EXISTS(SELECT 1 FROM clade.context_requests WHERE result::text ~ 'module.exports|UNREAD-CONTENT|submit-me|turn/start') AND NOT EXISTS(SELECT 1 FROM clade.audit WHERE event->>'protocol'='clade.device.v2' AND (event::text || result::text) ~ 'module.exports|UNREAD-CONTENT|submit-me|turn/start')",&[]).unwrap().get::<_,bool>(0));
    // Only a synthetic, cancelled attempt is aged past the retention window.
    let stale=lab.db.query_one("SELECT digest,epoch FROM clade.work_attempts WHERE status IN ('cancelled','withdrawn') AND epoch>0 AND EXISTS (SELECT 1 FROM clade.candidate_parts p WHERE p.digest=work_attempts.digest AND p.epoch=work_attempts.epoch) LIMIT 1",&[]).unwrap();
    let digest: String = stale.get(0);
    let epoch: i64 = stale.get(1);
    let args: &[&(dyn postgres::types::ToSql + Sync)] = &[&digest, &epoch];
    lab.db
        .execute(
            "UPDATE clade.work_attempts SET deadline=0,expires=1 WHERE digest=$1 AND epoch=$2",
            args,
        )
        .unwrap();
    let removed: i64 = lab
        .db
        .query_one("SELECT clade.collect_parts('library',$1,$2)", args)
        .unwrap()
        .get(0);
    assert!(removed > 0);
    assert_eq!(
        lab.db
            .query_one("SELECT clade.collect_parts('library',$1,$2)", args)
            .unwrap()
            .get::<_, i64>(0),
        0
    );
    assert!(lab.db.execute("DELETE FROM clade.candidate_parts p USING clade.change_sets s WHERE s.digest=p.digest AND s.epoch=p.epoch",&[]).is_err());
    // Reconstruct every sealed object after the device's scratch and Git
    // copies disappeared. Compare the actual byte strings, not only IDs.
    for row in lab
        .db
        .query(
            "SELECT digest,epoch,record FROM clade.change_sets ORDER BY sealed_at",
            &[],
        )
        .unwrap()
    {
        let record: Value = row.get(2);
        let mut snapshot = files.clone();
        for entry in record["body"]["entries"].as_array().unwrap() {
            let path = entry["path"].as_str().unwrap();
            let bytes:Vec<u8>=lab.db.query_one("SELECT string_agg(content,''::bytea ORDER BY part) FROM clade.candidate_parts WHERE digest=$1 AND epoch=$2 AND path=$3",&[&row.get::<_,String>(0),&row.get::<_,i64>(1),&path]).unwrap().get(0);
            assert_eq!(json!(oid("blob", &bytes)), entry["after"]["blob_oid"]);
            assert_eq!(
                clade_engine::project::candidate::hash(&bytes),
                entry["after"]["sha256"]
            );
            snapshot.retain(|f| f.path != path);
            snapshot.push(File {
                path: path.into(),
                text: String::from_utf8(bytes).unwrap(),
            });
        }
        snapshot.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(
            json!(tree(&snapshot).unwrap()),
            record["body"]["candidate_tree"]
        );
    }
    println!(
        "PASS: offline immutable bytes, complete snapshots, no device body in journal or delivery side effects"
    );
}
