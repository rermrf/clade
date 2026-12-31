use super::{
    Context, Error, EventId, Intent, MergeContract, Operation, Result, RunId, Value, decode,
    digest, failure, json, new_id, require,
};
use clade_engine::{delivery::Action, workflow::Role};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Gate {
    Review,
    Send,
    // The server already authorised the write. Its receipt carries the
    // attested time of installation, not the time of this later GET.
    Receipt,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vote {
    intent: EventId,
    digest: String,
    approve: bool,
}

impl Context<'_, '_> {
    pub(super) fn deployed(&mut self, environment: &str) -> Result<Option<EventId>> {
        self.tx
            .query_opt(
                "SELECT intent FROM clade.deployment_state WHERE workspace=$1 AND environment=$2",
                &[&self.workspace.as_str(), &environment],
            )?
            .map(|r| decode(json!(r.get::<_, String>(0))))
            .transpose()
    }

    pub(super) fn deployment(
        &mut self,
        run: RunId,
        contract: MergeContract,
        action: &str,
        evidence: Value,
    ) -> Result<Intent> {
        let environment = if action == "stage" {
            "preview"
        } else {
            "production"
        };
        let id = new_id()?;
        let operation = Operation {
            intent: id.clone(),
            environment: environment.into(),
            action: action.into(),
            previous: self.deployed(environment)?,
            artifact: decode(evidence["artifact"].clone())?,
            commit: decode(evidence["commit"].clone())?,
            evidence: digest(&evidence),
            expires_ms: self.now()? + 900_000,
        };
        Ok(Intent {
            id,
            run,
            action: action.into(),
            contract,
            evidence,
            operation: Some(operation),
            comparison: None,
            retry_of: None,
        })
    }

    pub(crate) fn request_release(
        &mut self,
        run: RunId,
        action: Action,
        ttl_seconds: u32,
    ) -> Result<Value> {
        require((1..=900).contains(&ttl_seconds), "invalid_expiry")?;
        let (_, contract) = self.release_source(&run, action == Action::Rollback)?;
        let ws = self.workspace.as_str();
        let appendix: Value = self
            .tx
            .query_opt(
                "SELECT appendix FROM clade.as_built WHERE workspace=$1 AND run=$2",
                &[&ws, &run.as_str()],
            )?
            .ok_or_else(|| failure("acceptance_required"))?
            .get(0);
        let action = match action {
            Action::Promote => "promote",
            Action::Rollback => "rollback",
        };
        let mut i = self.deployment(run, contract, action, appendix)?;
        i.operation.as_mut().ok_or(Error::CorruptData)?.expires_ms =
            self.now()? + u64::from(ttl_seconds) * 1000;
        let previous = i
            .operation()?
            .previous
            .as_ref()
            .map(|id| self.intent(id))
            .transpose()?;
        let from = previous.as_ref().map(Intent::operation).transpose()?;
        let base = from.map_or(i.contract.base.as_str(), |op| op.commit.as_str());
        let risk: &str = if action == "rollback" {
            "恢复上一制品可能移除现行功能。确认数据与配置向后兼容。"
        } else {
            "切换生产制品会改变运行行为。确认预演范围、数据与配置兼容性。"
        };
        let card = self.tx.query_one(
            "SELECT bundle#>>'{target,risk}' FROM clade.cards JOIN clade.run_cards
             USING(workspace,plan,serial) WHERE workspace=$1 AND run=$2",
            &[&ws, &i.run.as_str()],
        )?;
        i.comparison = Some(
            json!({"current":from,"risk":risk,"design_risk":card.get::<_,&str>(0),
            "diff":format!("git diff {base} {}",i.operation()?.commit)}),
        );
        self.check_release(&i, Gate::Review)?;
        let sum = self.insert_intent(&i)?;
        Ok(json!({"intent":i.id,"digest":sum,"operation":i.operation,"status":"pending_approval"}))
    }

    pub(super) fn check_release(&mut self, i: &Intent, gate: Gate) -> Result<()> {
        let ws = self.workspace.as_str();
        let op = i.operation()?;
        if gate != Gate::Receipt {
            self.environment_clear("production")?;
        }
        require(
            op.environment == "production" && op.action == i.action && op.intent == i.id,
            "target_mismatch",
        )?;
        let (commit, contract) = self.release_source(&i.run, i.action == "rollback")?;
        require(
            crate::legacy::validated_receipt(&i.contract, &i.evidence).is_some(),
            "target_mismatch",
        )?;
        let accepted = self.tx.query_opt(
            "SELECT 1 FROM clade.as_built WHERE workspace=$1 AND run=$2 AND appendix=$3",
            &[&ws, &i.run.as_str(), &i.evidence],
        )?;
        require(
            commit == op.commit
                && contract == i.contract
                && digest(&i.evidence) == op.evidence
                && op.artifact == i.evidence["artifact"]
                && accepted.is_some(),
            "target_mismatch",
        )?;
        require(
            op.previous == self.deployed("production")?,
            "deployment_changed",
        )?;
        if i.action == "rollback" {
            // Only the immediate, previously accepted production deployment.
            let previous = op
                .previous
                .as_ref()
                .ok_or_else(|| failure("no_rollback_target"))?;
            let current = self.intent(previous)?;
            let target = current
                .operation()?
                .previous
                .as_ref()
                .ok_or_else(|| failure("no_rollback_target"))?;
            require(
                self.tx
                    .query_opt(
                        "SELECT 1 FROM clade.delivery_receipts JOIN clade.delivery_intents
                 USING(workspace,intent)
                 WHERE workspace=$1 AND intent=$2 AND accepted AND run=$3 AND
                 bundle#>>'{operation,artifact}'=$4",
                        &[&ws, &target.as_str(), &i.run.as_str(), &op.artifact],
                    )?
                    .is_some(),
                "no_rollback_target",
            )?;
        } else {
            require(
                i.action == "promote" && json!(self.deployed("preview")?) == i.evidence["stage"],
                "stage_changed",
            )?;
        }
        if let Some(prior) = &op.previous {
            require(
                self.intent(prior)?.operation()?.artifact != op.artifact,
                "already_deployed",
            )?;
        }
        if gate != Gate::Review {
            require(
                self.tx
                    .query_opt(
                        "SELECT 1 FROM clade.production_approvals a JOIN clade.people p ON
                 p.workspace=a.workspace AND p.handle=a.actor
                 WHERE a.workspace=$1 AND a.intent=$2 AND a.approved AND a.digest=$3 AND NOT
                 p.revoked AND p.duty='release' AND p.passkey IS NOT NULL",
                        &[&ws, &i.id.as_str(), &digest(&json!(i))],
                    )?
                    .is_some(),
                "approval_required",
            )?;
        }
        require(
            gate == Gate::Receipt || self.now()? < op.expires_ms,
            "approval_expired",
        )
    }

    pub(crate) fn releases(&mut self, after: Option<clade_engine::DocumentId>) -> Result<Value> {
        let rows = self.tx.query(
            "SELECT i.bundle,i.digest FROM clade.delivery_intents i LEFT JOIN
             clade.production_approvals a USING(workspace,intent)
             WHERE i.workspace=$1 AND i.action IN ('promote','rollback') AND a.intent IS NULL
             AND i.intent>$2
             AND (i.bundle#>>'{operation,expires_ms}')::bigint>floor(extract(epoch FROM
             clock_timestamp())*1000)
             ORDER BY i.intent LIMIT 51",
            &[
                &self.workspace.as_str(),
                &after.as_ref().map_or("", |k| k.as_str()),
            ],
        )?;
        let more = rows.len() > 50;
        let mut cards = Vec::new();
        for row in rows.into_iter().take(50) {
            let i: Intent = decode(row.get(0))?;
            let current = match self.check_release(&i, Gate::Review) {
                Ok(()) => true,
                Err(Error::Refused(_)) => false,
                Err(e) => return Err(e),
            };
            let display = crate::legacy::release_display(&i.contract, &i.evidence);
            cards.push(json!({"bundle":i,"digest":row.get::<_,String>(1),"current":current,"display":display}));
        }
        Ok(json!({"cards":cards,"more":more}))
    }

    pub(crate) fn release_vote(
        &mut self,
        v: &Vote,
        role: Role,
        commit: Option<(&str, &str)>,
    ) -> Result<Value> {
        if role != Role::Release {
            return Err(Error::Unauthorized);
        }
        let i = self.intent(&v.intent)?;
        require(
            matches!(i.action.as_str(), "promote" | "rollback") && digest(&json!(i)) == v.digest,
            "target_mismatch",
        )?;
        self.check_release(&i, Gate::Review)?;
        let ws = self.workspace.as_str();
        require(
            self.tx
                .query_opt(
                    "SELECT 1 FROM clade.production_approvals WHERE workspace=$1 AND intent=$2",
                    &[&ws, &v.intent.as_str()],
                )?
                .is_none(),
            "already_decided",
        )?;
        if let Some((actor, ceremony)) = commit {
            self.tx.execute(
                "INSERT INTO clade.production_approvals(workspace,intent,digest,actor,ceremony,approved) VALUES($1,$2,$3,$4,$5,$6)",
                &[&ws,&v.intent.as_str(),&v.digest,&actor,&ceremony,&v.approve],
            )?;
        }
        Ok(json!({"intent":i.id,"digest":v.digest,"approved":v.approve}))
    }
}
