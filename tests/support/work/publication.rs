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
        ("merge_permits", 0),
        ("permit_issues", 1),
        ("delivery_intents", 0),
        ("as_built", 0),
    ] {
        assert_eq!(lab.count(name), n, "{name}");
    }
    for name in [
        "publication_intents",
        "publication_receipts",
        "permit_issues",
        "permit_events",
        "proposals",
        "proposal_evidence",
    ] {
        assert!(
            lab.db
                .execute(&format!("DELETE FROM clade.{name}"), &[])
                .is_err()
        );
    }
    assert_eq!(lab.db.query_one("SELECT count(*)+(SELECT count(*) FROM clade.permit_issues) FROM clade.work_grants WHERE effect IN ('publish_ref','create_pr','merge')",&[]).unwrap().get::<_,i64>(0),3);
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
    assert_eq!(lab.count("permit_issues"), 0);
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
        assert_eq!(lab.count("permit_issues"), 0);
        assert_eq!(lab.count("proposal_evidence"), 0);
        assert!(lab.db.query_one("SELECT bool_and(applied_ms>=floor(extract(epoch FROM sent_at)*1000)::bigint AND applied_ms<=floor(extract(epoch FROM recorded)*1000)::bigint) FROM clade.publication_intents JOIN clade.publication_receipts USING(workspace,intent)",&[]).unwrap().get::<_,bool>(0));
    }
}

pub(super) fn permit_checkpoint(lab: &mut Lab, key: &str) {
    if key == "permit-unsigned" {
        lab.db.batch_execute("CREATE OR REPLACE FUNCTION clade.now_ms() RETURNS bigint VOLATILE LANGUAGE sql AS $$ SELECT floor(extract(epoch FROM clock_timestamp())*1000)::bigint+901000 $$;
        ALTER TABLE clade.work_reviews ALTER COLUMN recorded SET DEFAULT to_timestamp(clade.now_ms()/1000.0)").unwrap();
        return;
    }
    if let Some(intent) = key.strip_prefix("permit-restored ") {
        let row=lab.db.query_one("SELECT w.bundle->'merge_slot',i.generation FROM clade.permit_status i JOIN clade.work_orders w ON w.digest=i.approval AND w.workspace=i.workspace WHERE i.intent=$1",&[&intent]).unwrap();
        let slot: serde_json::Value = row.get(0);
        let k = &slot["key"];
        assert_eq!(
            clade_engine::project::service::hosted::merge_intent(
                k["repository_id"].as_i64().unwrap(),
                k["number"].as_i64().unwrap(),
                serde_json::from_value(k["head"].clone()).unwrap(),
                row.get::<_, i64>(1).try_into().unwrap()
            )
            .unwrap(),
            intent
        );
        let mut replica = database("work_restored");
        assert!(replica.query_one("SELECT frozen AND state='possibly_sent' AND intent=$1 FROM clade.permit_status WHERE generation=4",&[&intent]).unwrap().get::<_,bool>(0));
        assert!(lab.db.query_one("SELECT state='possibly_sent' AND intent=$1 FROM clade.permit_status WHERE generation=4",&[&intent]).unwrap().get::<_,bool>(0));
        // Exercise the physical owner and PR fences while the fourth intent
        // is pending. A foreign-key failure alone would not prove exclusion.
        lab.db
            .batch_execute("INSERT INTO clade.workspaces(workspace) VALUES('another')")
            .unwrap();
        for sql in [
            "INSERT INTO clade.publication_bindings VALUES ('another','alias',701,'{}')",
            "INSERT INTO clade.proposal_links VALUES ('library',repeat('9',64),701,42)",
        ] {
            assert_eq!(
                lab.db.batch_execute(sql).unwrap_err().code(),
                Some(&postgres::error::SqlState::UNIQUE_VIOLATION)
            );
        }
        assert_eq!(
            lab.db
                .batch_execute("INSERT INTO clade.delivery_policy VALUES ('another','{}',701)")
                .unwrap_err()
                .as_db_error()
                .unwrap()
                .message(),
            "repository already assigned"
        );
        return;
    }
    if key == "permit-backup" {
        let mut copy = native::restored_copy(lab);
        let frozen = copy.invoke(&["baseline", "-"], Some(json!({"op":"freeze"})), None);
        copy.invoke(&["baseline","-"],Some(json!({"op":"resume","generation":frozen["generation"],"reconciliation":"e".repeat(64)})),Some("possibly_sent"));
        assert_eq!(copy.count("merge_quarantine"), 1);
        let pending = copy.invoke(&["query", "-"], Some(json!({"op":"pending"})), None);
        assert_eq!(pending["merge_quarantine"], "restored_copy");
        assert_eq!(copy.count("permit_issues"), 4);
        assert!(copy.db.query_one("SELECT count(*)=2 AND bool_and(frozen AND state='possibly_sent' AND intent<>digest) FROM clade.permit_status WHERE generation IN (3,4)",&[]).unwrap().get::<_,bool>(0));
        return;
    }
    if key == "permit-boundary" {
        lab.db.batch_execute("CREATE OR REPLACE FUNCTION clade.now_ms() RETURNS bigint VOLATILE LANGUAGE sql AS $$ SELECT expires_ms FROM clade.permit_issues WHERE generation=1 $$").unwrap();
        return;
    }
    assert_eq!(key, "permit-expire");
    assert!(lab.db.query_one("SELECT expires_ms=floor(extract(epoch FROM recorded)*1000)::bigint+900000 AND expires_ms=clade.now_ms() FROM clade.permit_issues i JOIN clade.work_reviews r ON r.digest=i.approval AND r.seq=i.seq WHERE generation=1",&[]).unwrap().get::<_,bool>(0));
    lab.db.batch_execute("CREATE FUNCTION public.original() RETURNS jsonb LANGUAGE sql AS $$ SELECT jsonb_build_array(to_jsonb(i),to_jsonb(w),(SELECT jsonb_agg(row_to_json(r) ORDER BY r.seq) FROM clade.work_reviews r WHERE r.digest=i.approval)) FROM clade.permit_issues i JOIN clade.work_orders w ON w.digest=i.approval WHERE generation=1 $$;
    CREATE TABLE public.before_expiry AS SELECT public.original() AS original;
    CREATE OR REPLACE FUNCTION clade.now_ms() RETURNS bigint VOLATILE LANGUAGE sql AS $$ SELECT floor(extract(epoch FROM clock_timestamp())*1000)::bigint+1802000 $$").unwrap();
}

#[cfg(feature = "delivery-lab")]
#[test]
#[ignore = "isolated decision clock: check.ps1 -Offline -M3 -PermitRecovery"]
fn permit_recovery() {
    let (mut lab, _) = candidate::sealed_lab("work_permits");
    interrupt(&mut lab);
    lab.browser();
    assert!(
        lab.db
            .query_one(
                "SELECT original=public.original() FROM public.before_expiry",
                &[]
            )
            .unwrap()
            .get::<_, bool>(0)
    );
    assert_eq!(lab.count("permit_issues"), 4);
    let mut copy = database("work_restored");
    // Both signed reports address their exact original requests. Another
    // success is a retained conflict, not a rollback or a second terminal.
    let observations = copy
        .query(
            "SELECT p.generation,e.kind,e.detail#>>'{body,outcome}' FROM clade.permit_events e
         JOIN clade.permit_status p ON p.digest=e.permit
         JOIN clade.permit_events m ON m.intent=p.intent
         WHERE p.generation IN (3,4) AND e.detail#>'{body,request}'=m.detail
         AND e.detail ? 'mac' ORDER BY e.version",
            &[],
        )
        .unwrap();
    assert_eq!(observations.len(), 3);
    for (row, expected) in observations.iter().zip([
        (4, "observed", "404"),
        (4, "confirmed", "confirmed"),
        (3, "conflict", "confirmed"),
    ]) {
        assert_eq!(
            (
                row.get::<_, i64>(0),
                row.get::<_, &str>(1),
                row.get::<_, &str>(2)
            ),
            expected
        );
    }
    for (kind, n) in [
        ("issued", 4),
        ("marked", 2),
        ("expired", 1),
        ("not_applied", 1),
        ("confirmed", 1),
        ("conflict", 4),
    ] {
        assert_eq!(
            lab.db
                .query_one(
                    "SELECT count(*) FROM clade.permit_events WHERE kind=$1",
                    &[&kind]
                )
                .unwrap()
                .get::<_, i64>(0),
            n,
            "{kind}"
        );
    }
    assert_eq!(lab.count("merge_permits"), 0);
    assert!(
        lab.db
            .query_one(
                "SELECT NOT EXISTS(SELECT FROM clade.publication_intents WHERE action='merge')
         AND NOT EXISTS(SELECT FROM clade.delivery_intents WHERE action='merge')",
                &[],
            )
            .unwrap()
            .get::<_, bool>(0)
    );
}
