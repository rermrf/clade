//! Independent observations are additional to the registered processor.
//! They never mint or transfer an execution grant.
use super::*;
use std::{fs, io::Read, path::PathBuf};

pub(super) fn check(
    reg: &Record<Registry>,
    subject: &Value,
    observation: &Value,
    stage: &str,
) -> Result<()> {
    let Some(package) = &reg.body.inspection_package else {
        return Ok(());
    };
    let iteration = reg
        .body
        .iterations
        .as_ref()
        .and_then(|pair| {
            pair.iter().position(|set| {
                subject["paths"] == json!(set.iter().map(|w| &w.path).collect::<Vec<_>>())
            })
        })
        .ok_or_else(|| invalid("path_binding_mismatch"))?
        + 1;
    let mut expected = json!({"schema":"clade.inspection.v1","stage":stage,"iteration":iteration,
          "package":package,"reference":subject.get("source").unwrap_or(&subject["reference"]),
          "head":subject["head"],"tree":subject["tree"],"diff":subject["diff"],"artifact":observation["artifact"],
          "observations":observation["observations"],"redaction":observation["redaction"],"verdict":"pass"});
    if !matches!(stage, "candidate" | "pr") {
        let op = &subject["operation"];
        require(
            op["action"] == stage
                && op["target_id"].is_string()
                && op["intent"] == subject["intent"]
                && op["artifact"] == observation["artifact"],
            "invalid_inspection",
        )?;
        expected["target"] = op["target_id"].clone();
        expected["readback"] =
            json!({"intent":op["intent"],"delivery":op["delivery_id"],"sha256":op["artifact"]});
    }
    require(
        reg.origin == clade_engine::project::Origin::Live
            && observation["artifact"].as_str().is_some_and(sha256)
            && observation["observations"].as_str().is_some_and(sha256)
            && observation["redaction"].as_str().is_some_and(sha256)
            && observation["redaction"] != observation["observations"]
            && observation == &expected,
        "invalid_inspection",
    )
}

// The approval page exists only after the immutable release card was created.
// This detached proof cannot be part of its own subject hash. Check before
// signing and recheck on send, never on a query-only recovery path.
pub(in crate::project::work) fn display(card: &review::Card) -> Result<()> {
    let request = &card.bundle["shipment"];
    let Some(package) = request["registry"]["body"].get("inspection_package") else {
        return Ok(());
    };
    let root = PathBuf::from(
        std::env::var_os("CLADE_INSPECTION_ROOT").ok_or_else(|| invalid("missing_inspection"))?,
    );
    require(
        root.is_absolute() && sha256(&card.hash) && card.bundle["origin"] == "live",
        "missing_inspection",
    )?;
    let file = root.join(format!("{}.json", card.hash));
    let missing = |_| invalid("missing_inspection");
    let meta = file.symlink_metadata().map_err(missing)?;
    require(meta.is_file() && meta.len() <= 8192, "missing_inspection")?;
    let mut raw = Vec::new();
    fs::File::open(file)
        .map_err(missing)?
        .take(8193)
        .read_to_end(&mut raw)
        .map_err(missing)?;
    let proof: Value = serde_json::from_slice(&raw).map_err(|_| invalid("invalid_inspection"))?;
    require(
        raw.len() <= 8192 && raw == proof.to_string().as_bytes(),
        "invalid_inspection",
    )?;
    let public = text(&card.bundle["scope"]["model_permit"]["delivery"]["authority"]["verifier"])?;
    proof::verify_independent(public, &proof, false)?;
    display_subject(&proof, package, &card.hash, request)
}

fn display_subject(proof: &Value, package: &Value, card: &str, r: &Value) -> Result<()> {
    let appendix = &r["operation"]["source_appendix_ref"];
    require(
        [&proof["page"], &proof["readback"], appendix, package]
            .iter()
            .all(|v| v.as_str().is_some_and(sha256))
            && proof["page"] != proof["readback"]
            && matches!(r["action"].as_str(), Some("promote" | "rollback"))
            && proof
                == &json!({"schema":"clade.inspection.display.v1","card":card,"package":package,
          "action":r["action"],"intent":r["intent"],"appendix":appendix,"artifact":r["operation"]["artifact"],
          "page":proof["page"],"readback":proof["readback"],"verdict":"pass","signature":proof["signature"]}),
        "invalid_inspection",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inspection_identity_rejects_missing_mixed_or_retargeted_fields() {
        // Unsigned shape vectors only. No receipt, grant, or database write.
        let raw: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/m5-5/contracts/vectors.json"
        )))
        .unwrap();
        let mut reg: Record<Registry> = decode(raw["vectors"][0]["registry"].clone()).unwrap();
        let r = json!({"paths":["a"],"head":"h","tree":"t","diff":"d","source":"first",
            "reference":"second","intent":"i","operation":{"action":"rollback","target_id":"slot",
            "intent":"i","delivery_id":"first","artifact":hash(b"p")}});
        check(&reg, &r, &Value::Null, "rollback").unwrap();
        reg.body.inspection_package = Some(hash(b"package"));
        reg.body.iterations = Some(
            decode(json!([[{"path":"a","ops":["add"]}],
            [{"path":"b","ops":["modify"]}]]))
            .unwrap(),
        );
        let note = json!({"schema":"clade.inspection.v1","stage":"rollback","iteration":1,
            "package":hash(b"package"),"reference":"first","head":"h","tree":"t","diff":"d",
            "artifact":hash(b"p"),"observations":hash(b"case"),"redaction":hash(b"check"),"verdict":"pass",
            "target":"slot","readback":{"intent":"i","delivery":"first","sha256":hash(b"p")}});
        assert!(check(&reg, &r, &note, "rollback").is_err());
        reg.origin = clade_engine::project::Origin::Live;
        check(&reg, &r, &note, "rollback").unwrap();
        for (path, value) in [
            ("/iteration", json!(2)),
            ("/stage", json!("stage")),
            ("/reference", json!("second")),
            ("/readback/delivery", json!("second")),
            ("/readback/intent", json!("old")),
            ("/target", json!("another")),
            ("/artifact", json!(hash(b"a"))),
            ("/redaction", json!(hash(b"case"))),
            ("/package", json!(hash(b"other"))),
        ] {
            let mut other = note.clone();
            *other.pointer_mut(path).unwrap() = value;
            assert!(check(&reg, &r, &other, "rollback").is_err(), "{path}");
        }
        for key in note.as_object().unwrap().keys() {
            let mut missing = note.clone();
            missing.as_object_mut().unwrap().remove(key);
            assert!(check(&reg, &r, &missing, "rollback").is_err(), "{key}");
        }
    }

    #[test]
    fn missing_readback_or_a_different_card_never_matches() {
        let d = json!("a".repeat(64));
        let mut p = json!({"schema":"clade.inspection.display.v1","card":"card","package":d,"action":"promote",
            "intent":"i","appendix":d,"artifact":"a","page":"b".repeat(64),"readback":"c".repeat(64),"verdict":"pass","signature":null});
        let mut r = json!({"intent":"i","action":"promote","operation":{"source_appendix_ref":d,"artifact":"a"}});
        // Compare structure only. No signing key or authentic evidence.
        display_subject(&p, &d, "card", &r).unwrap();
        assert!(display_subject(&p, &d, "other", &r).is_err());
        r["action"] = json!("rollback");
        assert!(display_subject(&p, &d, "card", &r).is_err());
        r["action"] = json!("promote");
        p.as_object_mut().unwrap().remove("readback");
        assert!(display_subject(&p, &d, "card", &r).is_err());
    }
}
