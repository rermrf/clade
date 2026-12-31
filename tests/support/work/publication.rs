use super::*;
pub(super) fn configure(reg: &mut Value, vector: &mut Value) {
    let mut handlers = vec![];
    for stage in ["candidate", "pr"] {
        let mut component = parse(AUTH)["verify"]["handler"].clone();
        component["stage"] = json!(stage);
        component["parameter_schema"] = json!("fixed");
        component["params"] = json!([]);
        handlers.push(component);
    }
    handlers.push(reg["body"]["allowed"]["handlers"][0].clone());
    let check = clade_engine::project::candidate::component("exact-title");
    let rule = json!({"check":check,"inputs":["title"],"expected":{"kind":"exit","value":0},"matcher_ref":"equal_v1","result_schema_ref":"exit_v1","verifier_policy_ref":"protected","log_policy":"retained","timeout_ms":15000});
    let stages = json!(["candidate", "pr", "stage"]);
    reg["body"]["checks"] = json!([{"stages":stages,"rule":rule}]);
    for c in [&mut reg["body"]["allowed"], &mut vector["profile"]["body"]] {
        c["handlers"] = json!(handlers);
        c["required_checks"] = json!(["exact-title"]);
    }
    let spec = &mut vector["acceptance"]["body"];
    let mut item = rule;
    item["id"] = json!("exact");
    item["task"] = json!("search");
    item["source"] = spec["design"]["doc"].clone();
    item["required"] = json!(true);
    item["stages"] = stages;
    spec["criteria"] = json!([item]);
    spec["platform_gates"] = json!(["exact-title"]);
}
pub(super) fn interrupt(lab: &mut Lab) {
    lab.db.batch_execute("CREATE SEQUENCE public.lose_first;CREATE FUNCTION public.interrupt_first() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF nextval('public.lose_first')=1 THEN RAISE EXCEPTION 'interrupt'; END IF; RETURN NEW; END $$; CREATE TRIGGER interrupt_first BEFORE INSERT ON clade.publication_receipts FOR EACH ROW EXECUTE FUNCTION public.interrupt_first()").unwrap();
}
#[test]
#[ignore = "disposable publication services and WebAuthn: check.ps1 -M3"]
fn sealed_to_merge_permit() {
    let (mut lab, _) = candidate::sealed_lab("work_publish");
    interrupt(&mut lab);
    lab.browser();
    for (name, n) in [
        ("publication_intents", 10),
        ("publication_receipts", 10),
        ("proposals", 5),
        ("proposal_evidence", 4),
        ("merge_permits", 1),
        ("delivery_intents", 0),
        ("as_built", 0),
    ] {
        assert_eq!(lab.count(name), n, "{name}");
    }
    for name in [
        "publication_intents",
        "publication_receipts",
        "merge_permits",
        "proposals",
        "proposal_evidence",
    ] {
        assert!(
            lab.db
                .execute(&format!("DELETE FROM clade.{name}"), &[])
                .is_err()
        );
    }
    assert_eq!(lab.db.query_one("SELECT count(*) FROM clade.work_grants WHERE effect IN ('publish_ref','create_pr','merge')",&[]).unwrap().get::<_,i64>(0),3);
}

#[test]
#[ignore = "disposable publication services and WebAuthn: check.ps1 -M3"]
fn limited_renewal_never_reactivates_device() {
    let (mut lab, _) = candidate::sealed_lab("work_renew");
    interrupt(&mut lab);
    lab.browser();
    assert_eq!(lab.count("publication_intents"), 2);
    assert_eq!(lab.count("publication_receipts"), 2);
    assert_eq!(lab.count("work_attempts"), 2);
    assert_eq!(lab.count("merge_permits"), 0);
}

#[test]
#[ignore = "disposable publication services and WebAuthn: check.ps1 -M3"]
fn review_loss_and_withdrawn_ci_are_only_reconciled() {
    for name in ["work_elapsed", "work_reconcile"] {
        let (mut lab, _) = candidate::sealed_lab(name);
        lab.browser();
        let expected = if name == "work_elapsed" { 3 } else { 6 };
        assert_eq!(lab.count("publication_intents"), expected);
        assert_eq!(lab.count("publication_receipts"), expected);
        assert_eq!(lab.count("merge_permits"), 0);
        assert_eq!(lab.count("proposal_evidence"), 0);
        assert!(lab.db.query_one("SELECT bool_and(applied_ms>=floor(extract(epoch FROM sent_at)*1000)::bigint AND applied_ms<=floor(extract(epoch FROM recorded)*1000)::bigint) FROM clade.publication_intents JOIN clade.publication_receipts USING(workspace,intent)",&[]).unwrap().get::<_,bool>(0));
    }
}
