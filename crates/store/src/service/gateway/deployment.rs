//! Isolated deployment peer. Authorization and preview are distinct from
//! installation. The target comparison and all effects share the gateway lock.
use super::*;
use release::{Action, Eligibility, Operation, Preview, Reason, Source};

#[derive(Clone, Serialize, Deserialize)]
struct Plan {
    preview: Preview,
    changes: BTreeMap<String, String>,
    until: u64,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Deployment {
    pub(super) objects: BTreeMap<String, Vec<u8>>,
    plans: BTreeMap<String, Plan>,
    sources: BTreeMap<String, Signed<Source>>,
    events: BTreeMap<String, Vec<Signed<Eligibility>>>,
    permissions: BTreeMap<String, Signed<Operation>>,
    // Point to exact installed operations, including failures.
    pointers: BTreeMap<String, Operation>,
    accepted: BTreeMap<String, Operation>,
    smoke_exit: i32,
}
fn target(environment: &str, id: &str) -> Result<String> {
    digest("target", &(environment, id))
}
impl Deployment {
    fn state(&self, env: &str, id: &str) -> Result<String> {
        let key = target(env, id)?;
        digest(
            "installed_state",
            &(
                &key,
                self.pointers
                    .get(&key)
                    .map_or("empty", |op| op.intent.as_str()),
            ),
        )
    }
    fn pointer(&self, env: &str, id: &str) -> Result<&str> {
        Ok(self
            .pointers
            .get(&target(env, id)?)
            .map_or("empty", |o| o.delivery_id.as_str()))
    }
    fn events_for(&self, src: &Source) -> Result<Vec<Eligibility>> {
        let history = self.events.get(&src.delivery).ok_or("missing_history")?;
        ensure(
            history
                .iter()
                .all(|e| e.body.reason == Reason::BaselineAdvanced),
            "revoked",
        )?;
        Ok(history.iter().map(|e| e.body.clone()).collect())
    }
}
impl Gateway<'_> {
    pub fn state_ref(&self, env: &str, id: &str) -> Result<String> {
        self.tx(|s| s.deployment.state(env, id))
    }
    pub fn allow_source(&self, source: Signed<Source>) -> Result {
        source.authenticate(self.binding, Role::Admin, self.keys.get(Role::Admin))?;
        self.tx(|s| {
            let a = &source.body;
            ensure(
                !s.revoked
                    && name(&a.delivery)
                    && a.delivery != "empty"
                    && a.epoch > 0
                    && hashes([&a.paths, &a.design, &a.appendix])
                    && a.policy == self.binding.policy
                    && s.artifacts
                        .get(&a.artifact.key)
                        .is_some_and(|x| x.body == a.artifact)
                    && !s.deployment.sources.contains_key(&a.delivery),
                "unauthorized",
            )?;
            s.deployment.events.insert(a.delivery.clone(), vec![]);
            s.deployment.sources.insert(a.delivery.clone(), source);
            Ok(())
        })
    }
    pub fn event(&self, event: Signed<Eligibility>) -> Result {
        event.authenticate(self.binding, Role::Admin, self.keys.get(Role::Admin))?;
        self.tx(|s| {
            let e = &event.body;
            let src = &s
                .deployment
                .sources
                .get(&e.delivery)
                .ok_or("missing_history")?
                .body;
            let events = s
                .deployment
                .events
                .get_mut(&e.delivery)
                .ok_or("missing_history")?;
            ensure(
                e.seq == events.len() as u64 + 1
                    && e.actor == event.issuer
                    && e.epoch == src.epoch
                    && self.binding.not_before <= e.time
                    && e.time <= clock()?
                    && events.last().is_none_or(|old| old.body.time <= e.time),
                "stale",
            )?;
            events.push(event);
            Ok(())
        })
    }
    pub fn preflight(&self, op: &Operation) -> Result {
        self.tx(|s| self.authorize(s, op, clock()?))
    }
    pub fn approve(&self, grant: Signed<Operation>) -> Result {
        grant.authenticate(self.binding, Role::Permit, self.keys.get(Role::Permit))?;
        self.tx(|s| {
            self.authorize(s, &grant.body, clock()?)?;
            ensure(
                s.deployment
                    .permissions
                    .insert(grant.body.intent.clone(), grant)
                    .is_none(),
                "conflict",
            )
        })
    }
    fn authorize(&self, s: &Remote, op: &Operation, now: u64) -> Result {
        op.request(self.binding, now)?.check(self.binding, now)?;
        let d = &s.deployment;
        let plan = d
            .plans
            .get(&op.input_evidence_refs[1])
            .ok_or("missing_preview")?;
        let source = &d.sources.get(&op.delivery_id).ok_or("missing_source")?.body;
        let events = d.events_for(source)?;
        ensure(
            !s.revoked
                && plan.preview.state_ref == d.state(&op.environment, &op.target_id)?
                && op.expires_ms <= plan.until
                && s.artifacts
                    .get(&op.k)
                    .is_some_and(|x| x.body == source.artifact)
                && hash(d.objects.get(&op.k).ok_or("not_found")?) == op.artifact,
            "deployment_drift",
        )?;
        op.authorize(
            &plan.preview,
            &plan.changes,
            d.pointer(&op.environment, &op.target_id)?,
            source,
        )?;
        let preview = &s.proposal.as_ref().ok_or("not_merged")?.mapping.preview;
        let target_key = target(&op.environment, &op.target_id)?;
        let accepted = |key: &str, delivery: &str| -> Result<&Operation> {
            let prior = d
                .accepted
                .get(&digest("accepted", &(key, delivery))?)
                .ok_or("no_accepted_source")?;
            ensure(s.installs.contains_key(&prior.intent), "missing_history")?;
            Ok(prior)
        };
        if op.action == Action::Rollback {
            let installed = d.pointers.get(&target_key).ok_or("missing_history")?;
            let current = &d
                .sources
                .get(&installed.delivery_id)
                .ok_or("missing_source")?
                .body;
            d.events_for(current)?;
            let prior = accepted(&target_key, &source.delivery)?;
            ensure(
                installed.action == Action::Promote
                    && prior.artifact == op.artifact
                    && prior.k == op.k
                    && prior.spec_ref == op.spec_ref
                    && prior.profile_ref == op.profile_ref
                    && prior.source_appendix_ref == op.source_appendix_ref,
                "wrong_predecessor",
            )?;
            return source.rollback(current, &installed.previous, &events, events.len() as u64);
        }
        ensure(
            events.is_empty()
                && s.base.as_ref() == Some(&op.m)
                && !d
                    .accepted
                    .contains_key(&digest("accepted", &(&target_key, &op.delivery_id))?),
            "stale",
        )?;
        if op.action == Action::Stage {
            ensure(
                op.environment == "preview" && op.target_id == *preview,
                "wrong_target",
            )
        } else {
            let stage = target("preview", preview)?;
            let installed = accepted(&stage, &source.delivery)?;
            ensure(
                op.environment == "release"
                    && d.pointers.get(&stage) == Some(installed)
                    && installed.action == Action::Stage
                    && installed.k == op.k,
                "wrong_target",
            )
        }
    }
    /// Test-only simulation input from the isolated target, never the request.
    pub fn observe_smoke(&self, exit: i32) -> Result {
        self.tx(|s| {
            s.deployment.smoke_exit = exit;
            Ok(())
        })
    }
    pub fn readback(&self, env: &str, id: &str) -> Result<(String, Vec<u8>)> {
        self.tx(|s| {
            let d = &s.deployment;
            let op = d.pointers.get(&target(env, id)?).ok_or("empty")?;
            Ok((
                op.delivery_id.clone(),
                d.objects.get(&op.k).cloned().ok_or("missing_history")?,
            ))
        })
    }
    pub(super) fn deploy(&self, s: &mut Remote, r: &Request, now: u64) -> Result<Outcome> {
        if let Target::Preview(plan) = &r.action {
            let d = &mut s.deployment;
            ensure(
                s.artifacts
                    .get(&plan.artifact.key)
                    .is_some_and(|a| a.body == plan.artifact)
                    && d.pointer(&plan.environment, &plan.target_id)? == plan.previous
                    && r.subject_ref == plan.artifact.key
                    && r.inputs == [plan.artifact.evidence.clone()]
                    && plan.state_ref == d.state(&plan.environment, &plan.target_id)?
                    && r.expected_state == plan.state_ref,
                "deployment_drift",
            )?;
            let changes = plan
                .resources
                .iter()
                .map(|x| (x.clone(), "update".into()))
                .collect();
            let proof = plan.inspect(&changes)?;
            let actual = digest("service_actual", &changes)?;
            d.plans.insert(
                proof.clone(),
                Plan {
                    preview: plan.clone(),
                    changes,
                    until: r.expires_at,
                },
            );
            return Ok(Outcome::Confirmed {
                applied_at: now,
                actual,
                evidence_refs: vec![proof],
            });
        }
        let Target::Install(op) = &r.action else {
            return Err("wrong_service");
        };
        ensure(
            s.deployment
                .permissions
                .get(&r.intent)
                .is_some_and(|a| a.body == *op),
            "unauthorized",
        )?;
        self.authorize(s, op, now)?;
        let d = &mut s.deployment;
        let operation_digest = digest("operation", op)?;
        let installed_sha256 = hash(d.objects.get(&op.k).ok_or("not_found")?);
        let results = Results {
            operation_digest: operation_digest.clone(),
            spec_ref: op.spec_ref.clone(),
            installed_sha256: installed_sha256.clone(),
            exits: BTreeMap::from([("smoke".into(), d.smoke_exit)]),
        };
        let result_evidence_ref = digest("result", &results)?;
        let install = Installation {
            schema: "receipt.v2".into(),
            operation_ref: r.intent.clone(),
            operation_digest,
            applied_ms: now,
            actual_previous: op.previous.clone(),
            installed_sha256,
            issuer: r.actor_ref.clone(),
            attestation_ref: digest(
                "installation_proof",
                &(&op.intent, &result_evidence_ref, &r.actor_ref),
            )?,
            result_evidence_ref: result_evidence_ref.clone(),
        };
        let key = target(&op.environment, &op.target_id)?;
        if d.smoke_exit == 0 && op.action != Action::Rollback {
            d.accepted
                .insert(digest("accepted", &(&key, &op.delivery_id))?, op.clone());
        }
        d.pointers.insert(key, op.clone());
        s.installs.insert(
            r.intent.clone(),
            (self.sign(op.role(), install.clone())?, results),
        );
        Ok(Outcome::Confirmed {
            applied_at: now,
            actual: digest("service_actual", &install)?,
            evidence_refs: vec![result_evidence_ref],
        })
    }
}
