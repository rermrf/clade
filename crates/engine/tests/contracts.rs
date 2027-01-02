//! Pure contract vectors. Only this test provides an attestation oracle.
use clade_engine::{
    EventId,
    fixed::Binding,
    legacy::{Receipt, SUITE},
    project::*,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct Vector {
    name: String,
    registry: Record<Registry>,
    profile: Record<ProjectProfile>,
    acceptance: Record<AcceptanceSpec>,
    #[serde(rename = "ref")]
    reference: Reference,
}
fn raw() -> Value {
    serde_json::from_str(include_str!(
        "../../../fixtures/m5-5/contracts/vectors.json"
    ))
    .unwrap()
}
#[test]
#[ignore = "requires pinned offline compilers and a non-privileged local Docker engine"]
fn installed_contrast_projects() {
    use std::process::Command;
    let result = Command::new("node")
        .arg("../../fixtures/m5-5/delivery/matrix.cjs")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let actual: Value = serde_json::from_slice(&result.stdout).unwrap();
    for v in vectors() {
        let report = &actual[&v.name];
        let mut record = v.statement();
        let s = &mut record.body.statement;
        assert_eq!(
            report["results"].as_object().unwrap().len(),
            s.results.len()
        );
        s.inputs.subject_facts = digest("installed", report).unwrap();
        s.inputs.materials = vec![report["artifact"].as_str().unwrap().to_owned()];
        for item in &mut s.results {
            item.actual =
                serde_json::from_value(report["results"][item.criterion_id.as_str()].clone())
                    .unwrap();
        }
        let expected = s.inputs.clone();
        let excluded = [id("author")];
        let gate = v.gate(&expected, &excluded);
        gate.verify(&record, &Witness::for_record(&record)).unwrap();
        record.body.statement.results.pop();
        assert_eq!(
            gate.verify(&record, &Witness::for_record(&record)),
            Err("missing_result")
        );
        println!("PASS {} {}", v.name, report);
    }
}

fn vectors() -> Vec<Vector> {
    serde_json::from_value(raw()["vectors"].take()).unwrap()
}
fn id(name: &str) -> EventId {
    name.to_owned().try_into().unwrap()
}

#[test]
fn node_and_rust_canonical_bytes_and_every_reference_agree() {
    let gold = raw();
    assert_eq!(
        canonical("golden", &gold["special"]).unwrap(),
        gold["canonical"].as_str().unwrap().as_bytes()
    );
    assert_eq!(digest("golden", &gold["special"]).unwrap(), gold["digest"]);
    for n in [
        json!(1.0),
        json!(-0.0),
        json!(null),
        json!(SAFE_INTEGER + 1),
    ] {
        assert!(canonical("golden", &n).is_err());
    }
    for v in vectors() {
        assert_eq!(v.registry.reference().unwrap(), v.profile.body.policy_ref);
        assert_eq!(v.profile.reference().unwrap(), v.acceptance.body.profile);
        assert_eq!(v.acceptance.reference().unwrap(), v.reference);
        v.acceptance.validate_spec(&v.profile, &v.registry).unwrap();
    }
}

#[test]
fn reject_dangling_cyclic_uncovered_or_unregistered_conditions() {
    let v = &vectors()[2];
    let check = |s: &Record<AcceptanceSpec>| s.validate_spec(&v.profile, &v.registry);
    let mut s = v.acceptance.clone();
    let mut extra = s.body.tasks[0].clone();
    extra.id = id("z");
    s.body.tasks.push(extra);
    assert_eq!(check(&s), Err("missing_check"));
    s.body.criteria[1].task = id("z");
    s.body.tasks[0].depends_on = vec![id("z")];
    assert_eq!(check(&s), Ok(())); // forward dependency, not a cycle
    s.body.tasks[1].depends_on = vec![id("search")];
    assert_eq!(check(&s), Err("invalid_dependency"));
    s.body.tasks[1].depends_on = vec![id("absent")];
    assert_eq!(check(&s), Err("invalid_dependency"));
    for edit in 0..10 {
        let mut s = v.acceptance.clone();
        let b = &mut s.body;
        match edit {
            0 => b.tasks.clear(),
            1 => b.criteria.clear(),
            2 => b.criteria.push(b.criteria[1].clone()),
            3 => b.criteria[0].required = false,
            4 => b.criteria[0].rule.expected = Observation::Members(vec![]),
            5 => b.criteria[0].rule.verifier_policy_ref = id("author"),
            6 => b.criteria[0].rule.check.id = id("unregistered"),
            7 => b.tasks[0].source.revision.0 = 2.try_into().unwrap(),
            8 => b.platform_gates.clear(),
            _ => b.criteria[0].rule.timeout_ms += 1,
        }
        assert!(check(&s).is_err(), "case {edit}");
    }
}

struct Witness {
    digest: String,
}
impl Witness {
    fn for_record(e: &Record<EvidenceSet>) -> Self {
        Self {
            digest: e.statement_digest().unwrap(),
        }
    }
}
impl Verifier for Witness {
    fn authentic(&self, issuer: &Issuer, ref_id: &EventId, hash: &str) -> bool {
        issuer.principal.as_str() == "isolated-checker"
            && ref_id.as_str() == "attested"
            && self.digest == hash
    }
    fn log_matches(&self, key: &EventId, hash: &str) -> bool {
        key.as_str() == "run-log" && hash == "9".repeat(64)
    }
}
impl Vector {
    fn statement(&self) -> Record<EvidenceSet> {
        let spec = &self.acceptance.body;
        let subject = Subject {
            order: "work".to_owned().try_into().unwrap(),
            binding: Binding {
                design: spec.design.doc.clone(),
                generation: 1.try_into().unwrap(),
                plan: serde_json::from_value(json!({"id":"P","revision":2})).unwrap(),
            },
            profile: spec.profile.clone(),
            spec: self.reference.clone(),
            policy_rev: 1,
            policy_digest: self.profile.body.policy_ref.digest.clone(),
            access_epoch: 0,
            base: GitOid {
                algorithm: GitAlgorithm::Sha1,
                value: "a".repeat(40).try_into().unwrap(),
            },
            repo_id: self.registry.repo_id.clone(),
            plan_digest: "1".repeat(64),
        };
        let inputs = Inputs {
            subject,
            stage: Stage::Staging,
            change_ref: "2".repeat(64),
            subject_facts: "3".repeat(64),
            environment: Some(id("preview")),
            invocation_id: id("run-1"),
            attempt: 1.try_into().unwrap(),
            git_materials: None,
            materials: vec!["4".repeat(64)],
            previous_evidence: vec!["5".repeat(64)],
        };
        let issuer = Issuer {
            principal: id("isolated-checker"),
            registry_rev: 1,
            verifier_digest: self.registry.body.verifier_digest.clone(),
        };
        let results = spec
            .criteria
            .iter()
            .map(|c| CheckResult {
                criterion_id: c.id.clone(),
                check_ref: c.rule.check.clone(),
                result_schema_ref: c.rule.result_schema_ref.clone(),
                actual: c.rule.expected.clone(),
                exit: Some(0),
                verdict: Verdict::Pass,
                log_ref: id("run-log"),
                log_sha256: "9".repeat(64),
                elapsed_ms: 500,
            })
            .collect();
        Record {
            kind: Kind::Evidence,
            schema: 1,
            workspace: self.registry.workspace.clone(),
            repo_id: self.registry.repo_id.clone(),
            id: inputs.invocation_id.clone(),
            rev: 1,
            origin: Origin::Fixture,
            body: EvidenceSet {
                attestation_ref: id("attested"),
                statement: Statement {
                    inputs,
                    issuer,
                    started_ms: 1000,
                    finished_ms: 3000,
                    valid_until_ms: 5000,
                    results,
                },
            },
        }
    }
    fn gate<'a>(&'a self, expected: &'a Inputs, excluded: &'a [EventId]) -> Verification<'a> {
        Verification {
            registry: &self.registry,
            profile: &self.profile,
            spec: &self.acceptance,
            expected,
            excluded_principals: excluded,
            now_ms: 4000,
            deadline_ms: 5000,
        }
    }
}

#[test]
fn trusted_results_must_be_exact_complete_fresh_and_independently_recomputed() {
    for v in &vectors()[2..] {
        let orig = v.statement();
        let exclude = [id("author"), id("device")];
        let mut gate = v.gate(&orig.body.statement.inputs, &exclude);
        let witness = Witness::for_record(&orig);
        let roundtrip: Record<EvidenceSet> =
            serde_json::from_slice(&serde_json::to_vec(&orig).unwrap()).unwrap();
        assert_eq!(roundtrip, orig);
        assert_eq!(gate.verify(&orig, &witness), Ok(()));
        assert!(
            gate.verify(
                &orig,
                &Witness {
                    digest: "forged".into()
                }
            )
            .is_err()
        );
        for edit in 0..17 {
            let mut e = orig.clone();
            let s = &mut e.body.statement;
            match edit {
                0 => {
                    s.results.remove(0);
                }
                1 => s.results.insert(0, s.results[0].clone()),
                2 => s.results[0].verdict = Verdict::Timeout,
                3 => s.results[0].verdict = Verdict::Skipped,
                4 => s.results[0].actual = Observation::Exit(0),
                5 => s.results[0].elapsed_ms = 1001,
                6 => s.inputs.change_ref = "f".repeat(64),
                7 => s.issuer.principal = id("author"),
                8 => s.results[0].log_sha256 = "8".repeat(64),
                9 => s.results[0].check_ref.version += 1,
                10 => s.inputs.stage = Stage::Build,
                11 => s.results[0].criterion_id = id("absent"),
                12 => s.inputs.subject.access_epoch += 1,
                13 => s.results[0].exit = Some(2),
                14 => e.origin = Origin::Live,
                15 => s.inputs.subject_facts = "7".repeat(64),
                _ => e.body.attestation_ref = id("unknown"),
            }
            // Even a fresh test attestation cannot override the frozen input or matcher.
            assert!(
                gate.verify(&e, &Witness::for_record(&e)).is_err(),
                "{} {edit}",
                v.name
            );
        }
        let denied = [id("isolated-checker")];
        gate.excluded_principals = &denied;
        assert_eq!(gate.verify(&orig, &witness), Err("untrusted_issuer"));
        gate.excluded_principals = &exclude;
        gate.now_ms = 5000;
        assert_eq!(gate.verify(&orig, &witness), Err("evidence_expired"));
    }
}

#[test]
fn csv_both_ranges_compare_legacy_and_generic_gates_without_dispatch() {
    for v in &vectors()[..2] {
        let scope = &v.acceptance.body.criteria[0].rule.inputs[0];
        let operation=serde_json::from_value(json!({"intent":"i","environment":"preview","action":"stage","previous":null,"artifact":"7".repeat(64),"commit":"e".repeat(40),"evidence":"6".repeat(64),"expires_ms":5000})).unwrap();
        let ok:Receipt=serde_json::from_value(json!({"operation":operation,"installed_sha256":"7".repeat(64),"applied_ms":3000,"smoke_exit":0,"a1_exit":0,"a2_exit":0,"suite":SUITE,"log":"run-log"})).unwrap();
        let mut baseline = v.statement();
        let facts = |r: &Receipt| {
            // The old wire requires a null on first deployment. Preserve those
            // exact bytes as a string, rather than silently dropping the field.
            let original = serde_json::to_string(&r.operation).unwrap();
            digest("stage",&json!({"operation_v1":original,"installed":r.installed_sha256,"suite":r.suite,"range":scope})).unwrap()
        };
        baseline.body.statement.inputs.subject_facts = facts(&ok);
        let exclude = [id("author")];
        let gate = v.gate(&baseline.body.statement.inputs, &exclude);
        for edit in 0..8 {
            let mut r = ok.clone();
            match edit {
                0 => (),
                1 => r.a1_exit = 1,
                2 => r.a2_exit = 1,
                3 => r.smoke_exit = 1,
                4 => r.suite = "other".into(),
                5 => r.applied_ms = 5000,
                6 => r.installed_sha256 = "0".repeat(64),
                _ => r.operation.environment = "other".into(),
            }
            let mut shadow = baseline.clone();
            let s = &mut shadow.body.statement;
            s.inputs.subject_facts = facts(&r);
            s.finished_ms = r.applied_ms;
            for (result, exit) in s
                .results
                .iter_mut()
                .zip([r.a1_exit, r.a2_exit, r.smoke_exit])
            {
                result.actual = Observation::Exit(exit);
                result.log_ref = r.log.clone();
            }
            let actual = gate.verify(&shadow, &Witness::for_record(&shadow)).is_ok();
            assert_eq!(actual, r.validate(&operation).is_ok(), "{}:{edit}", v.name);
            assert_eq!(actual, edit == 0);
        }
    }
}

#[test]
fn root_constrains_locks_and_reads_even_in_registry() {
    let mut r = vectors().remove(2).registry;
    r.body.allowed.project_root = "src/catalog".into();
    assert!(r.validate_registry().is_err(), "lock outside root");
    r.body.allowed.toolchain.lock_inputs[0].path = "src/catalog/go.sum".into();
    r.validate_registry().unwrap();
    r.body.allowed.read_rules = vec!["src/**".into()];
    assert!(r.validate_registry().is_err(), "parent read");
}

#[test]
fn required_timeout_must_fit_selected_budget() {
    let mut v = vectors().remove(2);
    v.registry.body.checks[0].rule.timeout_ms = 60000;
    v.profile.body.policy_ref = v.registry.reference().unwrap();
    v.registry.validate_profile(&v.profile.body).unwrap();
    v.profile.body.selected.budgets.seconds = 59;
    assert!(v.registry.validate_profile(&v.profile.body).is_err());
}

#[test]
fn task_and_criterion_cannot_declare_same_id() {
    let mut v = vectors().remove(2);
    v.acceptance.body.criteria[0].id = id("search");
    assert!(v.acceptance.validate_spec(&v.profile, &v.registry).is_err());
}

#[test]
fn malformed_or_timed_out_optional_diagnostics_are_not_valid_results() {
    let mut v = vectors().remove(2);
    let mut optional = v.acceptance.body.criteria[1].clone();
    optional.id = id("trace");
    optional.required = false;
    v.acceptance.body.criteria.push(optional);
    v.reference = v.acceptance.reference().unwrap();
    let orig = v.statement();
    let exclude = [id("author")];
    let gate = v.gate(&orig.body.statement.inputs, &exclude);
    let valid = |e: &Record<EvidenceSet>| gate.verify(e, &Witness::for_record(e)).is_ok();
    let mut absent = orig.clone();
    absent.body.statement.results.pop();
    assert!(valid(&absent));
    for verdict in [Verdict::Skipped, Verdict::Timeout, Verdict::Fail] {
        let mut e = orig.clone();
        let extra = &mut e.body.statement.results[2];
        extra.verdict = verdict;
        if extra.verdict == Verdict::Fail {
            extra.actual = Observation::Text("bad shape".into());
        }
        assert!(!valid(&e));
    }
    let mut e = orig.clone();
    let extra = &mut e.body.statement.results[2];
    extra.verdict = Verdict::Fail;
    extra.actual = Observation::Count(401);
    assert!(valid(&e));
}

#[test]
fn evidence_decode_rejects_noncanonical_inputs_before_authentication() {
    let data = json!(vectors()[2].statement());
    for path in ["/body/results/0/exit", "/body/environment"] {
        let mut invalid = data.clone();
        *invalid.pointer_mut(path).unwrap() = Value::Null;
        assert!(serde_json::from_value::<Record<EvidenceSet>>(invalid).is_err());
    }
    let mut invalid = data.clone();
    invalid["body"]["subject"]["binding"]["extra"] = json!(false);
    assert!(serde_json::from_value::<Record<EvidenceSet>>(invalid).is_err());
    let doubled = data.to_string().replace(
        "\"elapsed_ms\":500",
        "\"elapsed_ms\":500,\"elapsed_ms\":500",
    );
    assert!(serde_json::from_str::<Record<EvidenceSet>>(&doubled).is_err());
}

#[test]
fn node_and_rust_sign_and_seal_the_same_evidence_bytes() {
    let gold: Value = serde_json::from_str(include_str!(
        "../../../fixtures/m5-5/contracts/evidence.json"
    ))
    .unwrap();
    let mut e = vectors()[3].statement();
    assert_eq!(
        e.statement_bytes().unwrap(),
        gold["signed"].as_str().unwrap().as_bytes()
    );
    assert_eq!(
        canonical("evidence", &e).unwrap(),
        gold["sealed"].as_str().unwrap().as_bytes()
    );
    assert_eq!(e.statement_digest().unwrap(), gold["statement_digest"]);
    assert_eq!(e.reference().unwrap().digest, gold["record_digest"]);
    e.body.attestation_ref = id("changed");
    assert_eq!(e.statement_digest().unwrap(), gold["statement_digest"]);
    assert_ne!(e.reference().unwrap().digest, gold["record_digest"]);
}

#[test]
fn csv_preview_scope_comes_from_observation_not_the_acceptance_rule() {
    use clade_engine::legacy::{MergeContract, Preview, Scope};
    let samples = [
        include_str!("../../../fixtures/m1/design.json"),
        include_str!("../../../fixtures/m1/amend.json"),
    ];
    for (index, v) in vectors()[..2].iter_mut().enumerate() {
        // Build/preview has no deployment environment. Freeze a separate chain
        // from the staging vectors; changing a phase changes all references.
        let mut build = v.profile.body.selected.handlers[0].clone();
        build.stage = Stage::Build;
        build.component.id = id("build");
        build.component.digest = "8".repeat(64);
        for cap in [&mut v.registry.body.allowed, &mut v.profile.body.selected] {
            cap.handlers = vec![build.clone()];
            cap.environments.clear();
        }
        for r in &mut v.registry.body.checks {
            r.stages = vec![Stage::Build];
        }
        for c in &mut v.acceptance.body.criteria {
            c.stages = vec![Stage::Build];
        }
        v.profile.body.policy_ref = v.registry.reference().unwrap();
        v.acceptance.body.profile = v.profile.reference().unwrap();
        v.reference = v.acceptance.reference().unwrap();
        let input: Value = serde_json::from_str(samples[index]).unwrap();
        let contract:MergeContract=serde_json::from_value(json!({
            "repository":"tasks","full_name":"lab/tasks","repository_id":17,"number":12,
            "base":"a".repeat(40),"head":"b".repeat(40),"path":"sample.json","file_sha256":"c".repeat(64),
            "card":"d".repeat(64),"scope":input["command"]["draft"]["scope"]})).unwrap();
        let range = &v.acceptance.body.criteria[0].rule.inputs[0];
        let commit = "e".repeat(40);
        let mut expected = v.statement();
        expected.body.statement.inputs.stage = Stage::Build;
        expected.body.statement.inputs.environment = None;
        expected.body.statement.inputs.subject_facts = digest(
            "preview",
            &json!({"file":contract.file_sha256,"commit":commit,"suite":"csv-v1","range":range}),
        )
        .unwrap();
        let excluded = [id("device")];
        let gate = v.gate(&expected.body.statement.inputs, &excluded);
        for observed in [Scope::CurrentPage, Scope::AllFiltered] {
            let preview = Preview {
                scope: observed,
                suite: SUITE.into(),
                commit: commit.clone(),
                artifact: "f".repeat(64),
                file_sha256: contract.file_sha256.clone(),
                exit: 0,
                changes: vec!["update".into()],
                log: id("build"),
            };
            let mut incoming = expected.clone();
            incoming.body.statement.inputs.subject_facts=digest("preview",&json!({"file":preview.file_sha256,"commit":preview.commit,"suite":preview.suite,"range":preview.scope})).unwrap();
            let shadow = gate
                .verify(&incoming, &Witness::for_record(&incoming))
                .is_ok();
            assert_eq!(shadow, preview.validate(&contract, &commit).is_ok());
            assert_eq!(shadow, preview.scope == contract.scope);
        }
    }
}

#[test]
fn all_enabled_stages_must_have_a_feasible_registered_check() {
    let mut v = vectors().remove(2);
    let mut build = v.registry.body.allowed.handlers[0].clone();
    build.stage = Stage::Build;
    build.component.id = id("compile");
    v.registry.body.allowed.handlers.insert(0, build.clone());
    v.profile.body.selected.handlers.insert(0, build);
    let mut rule = v.registry.body.checks[0].clone();
    rule.rule.check.id = id("build");
    rule.rule.timeout_ms = 60_001;
    rule.stages = vec![Stage::Build];
    v.registry.body.checks.insert(0, rule);
    v.profile.body.policy_ref = v.registry.reference().unwrap();
    v.registry.validate_registry().unwrap();
    assert!(v.registry.validate_profile(&v.profile.body).is_err());
    v.profile.body.selected.budgets.seconds = 61;
    v.registry.validate_profile(&v.profile.body).unwrap();
}

#[test]
fn evidence_record_does_not_accept_alternative_envelopes() {
    let original = json!(vectors()[2].statement());
    let mut other = original.clone();
    other["origin"] = json!({"fixture":null});
    assert!(serde_json::from_value::<Record<EvidenceSet>>(other).is_err());
    let seq = [
        "kind",
        "schema",
        "workspace",
        "repo_id",
        "id",
        "rev",
        "origin",
        "body",
    ]
    .map(|key| original[key].clone());
    assert!(serde_json::from_value::<Record<EvidenceSet>>(json!(seq)).is_err());
}

#[test]
fn git_identity_checks_algorithm_even_when_expected_matches_input() {
    let v = &vectors()[2];
    let mut e = v.statement();
    e.body.statement.inputs.subject.base.algorithm = GitAlgorithm::Sha256;
    let exclude = [id("author")];
    let verify = |e: &Record<EvidenceSet>| {
        v.gate(&e.body.statement.inputs, &exclude)
            .verify(e, &Witness::for_record(e))
    };
    assert_eq!(verify(&e), Err("evidence_mismatch"));
    e.body.statement.inputs.subject.base.value = "a".repeat(64).try_into().unwrap();
    assert_eq!(verify(&e), Ok(()));
}

#[test]
fn native_evidence_binds_version_roles_and_git_format() {
    for (stage, format, width) in [
        (Stage::Candidate, GitAlgorithm::Sha1, 40),
        (Stage::Pr, GitAlgorithm::Sha256, 64),
    ] {
        let mut v = vectors().remove(2);
        for cap in [&mut v.registry.body.allowed, &mut v.profile.body.selected] {
            cap.handlers[0].stage = stage;
            cap.environments.clear();
        }
        for check in &mut v.registry.body.checks {
            check.stages = vec![stage];
        }
        for criterion in &mut v.acceptance.body.criteria {
            criterion.stages = vec![stage];
        }
        v.profile.body.policy_ref = v.registry.reference().unwrap();
        v.acceptance.body.profile = v.profile.reference().unwrap();
        v.reference = v.acceptance.reference().unwrap();
        let mut e = v.statement();
        e.schema = 2;
        let input = &mut e.body.statement.inputs;
        input.stage = stage;
        input.environment = None;
        let items = [
            ("base", "commit", "a"),
            ("head", "commit", "b"),
            ("tree", "tree", "c"),
        ]
        .map(|(role, kind, symbol)| GitMaterial {
            role: role.into(),
            object_kind: kind.into(),
            oid: GitOid {
                algorithm: format,
                value: symbol.repeat(width).try_into().unwrap(),
            },
            raw_sha256: "1".repeat(64),
        });
        input.subject.base = items[0].oid.clone();
        input.materials = items.iter().map(|m| m.digest().unwrap()).collect();
        input.materials.sort();
        input.git_materials = Some(items.to_vec());
        let frozen = input.clone();
        {
            let mut changed = e.clone();
            let i = &mut changed.body.statement.inputs;
            if i.stage == Stage::Pr {
                i.previous_evidence.clear();
            } else {
                i.materials.push("f".repeat(64));
            }
            assert_eq!(
                v.gate(&frozen, &[id("author")])
                    .verify(&changed, &Witness::for_record(&changed)),
                Err("evidence_mismatch")
            );
        }
        let check = |e: &Record<EvidenceSet>| {
            v.gate(&e.body.statement.inputs, &[id("author")])
                .verify(e, &Witness::for_record(e))
        };
        assert_eq!(check(&e), Ok(()));
        assert!(
            e.statement_bytes()
                .unwrap()
                .starts_with(b"clade/evidence/v2\n")
        );
        assert_ne!(
            e.reference().unwrap().digest,
            digest("evidence", &e).unwrap()
        );
        for fault in 0..6 {
            let mut wrong = e.clone();
            let i = &mut wrong.body.statement.inputs;
            let native = i.git_materials.as_mut().unwrap();
            match fault {
                0 => wrong.schema = 1,
                1 => native[1].object_kind = "tree".into(),
                2 => native.swap(1, 2),
                3 => i.materials[0] = "0".repeat(40),
                4 => {
                    native[2].oid.algorithm = if width == 40 {
                        GitAlgorithm::Sha256
                    } else {
                        GitAlgorithm::Sha1
                    }
                }
                _ => i.materials[0] = digest("git_material", &native[0]).unwrap(),
            }
            assert!(check(&wrong).is_err(), "fault {fault}");
        }
    }
}
