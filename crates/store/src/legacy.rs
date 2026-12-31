//! Frozen M1–M5 adapters. Keep signed JSON and the simulation outbox unchanged.
use clade_engine::{
    CommitId, RunId, SourceId,
    fixed::{Binding, Run},
    legacy::{MergeContract, Preview, Receipt, Scope},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::num::NonZeroU64;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub body: String,
    pub paths: Vec<String>,
    pub scope: Scope,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Task {
    Review {
        binding: Binding,
    },
    Execute {
        run: RunId,
    },
    Submit {
        run: RunId,
        head: CommitId,
        owner: SourceId,
        attempt: clade_engine::AttemptId,
        epoch: NonZeroU64,
        binding: Binding,
    },
    Verify {
        run: RunId,
        head: CommitId,
        csv: String,
    },
    Dispatch {
        run: RunId,
    },
    Lost {
        run: RunId,
    },
    Check {
        run: RunId,
    },
}

pub(crate) const SCOPE_FIELD: &str = "/draft/scope";

pub(crate) fn contract(
    run: Run,
    head: CommitId,
    full_name: String,
    repository_id: i64,
    file_sha256: String,
    card: String,
    draft: Draft,
) -> MergeContract {
    let m = run.log.manifest;
    MergeContract {
        repository: m.repository,
        full_name,
        repository_id,
        number: m.pr.get(),
        base: run.base,
        head,
        path: run.path,
        file_sha256,
        card,
        scope: draft.scope,
    }
}

// This is a historical inference, not a new observation. Never change the
// representation: old deployment signatures cover the whole appendix.
pub(crate) fn inferred_actual(c: &MergeContract) -> Value {
    json!({"scope":c.scope,"columns":["title","status"],"private_notes":false})
}

// Authorization checks use the typed receipt, never UI text.
pub(crate) fn validated_receipt(c: &MergeContract, appendix: &Value) -> Option<Receipt> {
    let preview: Preview = serde_json::from_value(appendix["preview"].clone()).ok()?;
    let receipt: Receipt = serde_json::from_value(appendix["acceptance"].clone()).ok()?;
    preview.validate(c, appendix["commit"].as_str()?).ok()?;
    let op = &receipt.operation;
    if appendix["contract"] != json!(c)
        || appendix["actual"] != inferred_actual(c)
        || appendix["stage"] != json!(op.intent)
        || op.action != "stage"
        || op.environment != "preview"
        || op.evidence != crate::knowledge::hash(appendix["preview"].to_string().as_bytes())
        || op.artifact != preview.artifact
        || op.commit != preview.commit
        || appendix["artifact"] != op.artifact
    {
        return None;
    }
    receipt.validate(op).ok()?;
    Some(receipt)
}

pub(crate) fn release_display(c: &MergeContract, appendix: &Value) -> Option<Value> {
    let receipt = validated_receipt(c, appendix)?;
    let label = match c.scope {
        Scope::CurrentPage => "当前页",
        Scope::AllFiltered => "全部命中",
    };
    Some(
        json!({"inferred":format!("{label} · 仅标题和状态，不含私人备注"),
        "checks":format!("{} · 冒烟={}，A1={}，A2={}",receipt.suite,receipt.smoke_exit,receipt.a1_exit,receipt.a2_exit)}),
    )
}

pub(crate) fn design_label(content: &Value) -> crate::Result<String> {
    let draft: Draft = crate::decode(content["draft"].clone())?;
    Ok(match draft.scope {
        Scope::CurrentPage => "current_page",
        Scope::AllFiltered => "all_filtered",
    }
    .to_owned())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    #[test]
    fn only_matching_legacy_facts_can_be_projected() {
        use super::{inferred_actual, release_display};
        use clade_engine::legacy::MergeContract;
        for (scope, label) in [("current_page", "当前页"), ("all_filtered", "全部命中")] {
            let contract: MergeContract = serde_json::from_value(json!({
                "repository":"tasks","repository_id":17,"full_name":"lab/tasks","number":3,
                "base":"a".repeat(40),"head":"b".repeat(40),"card":"c".repeat(64),
                "path":"file.json","file_sha256":"d".repeat(64),"scope":scope
            }))
            .unwrap();
            let preview = json!({"commit":"e".repeat(40),"artifact":"f".repeat(64),
                "file_sha256":contract.file_sha256,"scope":scope,"suite":"csv-v1","exit":0,
                "changes":["update"],"log":"build"});
            let operation = json!({"intent":"step","action":"stage","environment":"preview",
                "previous":null,"artifact":preview["artifact"],"commit":preview["commit"],
                "evidence":crate::knowledge::hash(preview.to_string().as_bytes()),"expires_ms":200});
            let original = json!({"contract":contract,"actual":inferred_actual(&contract),
                "preview":preview,"stage":"step","artifact":preview["artifact"],"commit":preview["commit"],
                "acceptance":{"operation":operation,"suite":"csv-v1","installed_sha256":preview["artifact"],
                "applied_ms":100,"smoke_exit":0,"a1_exit":0,"a2_exit":0,"log":"test"}});
            let display = release_display(&contract, &original).unwrap();
            assert!(display["inferred"].as_str().unwrap().starts_with(label));
            for (path, value) in [
                ("/preview/suite", json!("unknown")),
                (
                    "/preview/scope",
                    json!(if scope == "current_page" {
                        "all_filtered"
                    } else {
                        "current_page"
                    }),
                ),
                ("/acceptance/suite", json!("unknown")),
                ("/acceptance/a2_exit", json!(1)),
                ("/acceptance", Value::Null),
                ("/acceptance/operation/evidence", json!("0".repeat(64))),
                ("/actual/private_notes", json!(true)),
            ] {
                let mut changed = original.clone();
                *changed.pointer_mut(path).unwrap() = value;
                assert_eq!(release_display(&contract, &changed), None, "{path}");
            }
        }
    }

    #[test]
    fn legacy_design_wire_shape_is_not_a_project_default() {
        let raw = include_str!("../../../fixtures/m1/design.json");
        let request: crate::Request = serde_json::from_str(raw).unwrap();
        let mut data: Value = serde_json::from_str(raw).unwrap();
        assert_eq!(json!(request), data);
        assert_eq!(data["command"]["draft"]["scope"], "current_page");
        data["command"]["draft"]
            .as_object_mut()
            .unwrap()
            .remove("scope");
        assert!(serde_json::from_value::<crate::Request>(data).is_err());
        let task = json!({"kind":"verify","run":"csv-all","head":"h2","csv":"title,status\n"});
        let decoded: crate::Task = serde_json::from_value(task.clone()).unwrap();
        assert_eq!(json!(decoded), task);
    }
}
