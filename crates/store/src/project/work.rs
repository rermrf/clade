//! One authority transaction per proposal, review, activation or withdrawal.
pub(crate) mod baselines;
pub(super) mod context;
pub(crate) mod publication;
mod review;
mod scope;
use super::contracts::invalid;
use crate::{Context, Error, Result, decode, refuse, sql_number};
use clade_engine::{
    DocumentRef, EventId, RunId,
    project::{GitOid, Origin, Purpose, Reference, TrialTarget, digest, digest_version},
    workflow::{Action, Event, Graph, POLICY, Role, State, Step},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Proposal {
    order: RunId,
    plan: DocumentRef,
    profile: Reference,
    spec: Reference,
    base: GitOid,
    paths: Vec<String>,
    risk: String,
    cost: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TrialRequest {
    order: RunId,
    id: EventId,
    action: Purpose,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Consumption {
    order: RunId,
    action: Purpose,
    digest: String,
    effect: EventId,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TrialSnapshot {
    target: TrialTarget,
    risk: String,
    cost: String,
    difference: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent: Option<String>,
}

fn work_version(b: &Value) -> Result<u8> {
    match (b["schema"].as_str(), b["scope"]["editor"].get("snapshot")) {
        (Some("clade.work.v1"), None) => Ok(1),
        (Some("clade.work.v2"), Some(r)) if r["schema"] == 2 => Ok(2),
        _ => Err(Error::CorruptData),
    }
}
fn from_record<T: DeserializeOwned + Serialize>(raw: &str) -> Result<T> {
    let mut parser = serde_json::Deserializer::from_str(raw);
    let value = super::strict(&mut parser).map_err(|_| invalid("invalid_authority"))?;
    parser.end().map_err(|_| invalid("invalid_authority"))?;
    Ok(value)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vote {
    order: RunId,
    action: Purpose,
    serial: i64,
    seq: usize,
    round: u8,
    digest: String,
    pub(crate) expires_at: i64,
    decision: Action,
}
impl Vote {
    pub(crate) fn purpose(&self) -> &'static str {
        self.action.name()
    }
}

impl Context<'_, '_> {
    pub(super) fn propose_work(
        &mut self,
        p: Proposal,
        previous: u64,
        native: bool,
    ) -> Result<Value> {
        if self.simulated()? {
            return Err(Error::ProfileMismatch);
        }
        let ws = self.workspace.as_str();
        if self
            .tx
            .query_opt(
                "SELECT 1 FROM clade.work_orders WHERE workspace=$1 AND action='develop'
                 AND ((work_order=$2 AND (plan<>$3 OR $4)) OR (plan=$3 AND work_order<>$2)) LIMIT 1",
                &[&ws, &p.order.as_str(), &p.plan.id.as_str(), &(previous==0)],
            )?
            .is_some()
        {
            return refuse("work_order_exists");
        }
        let flow=self.tx.query_opt("SELECT revision FROM clade.flows WHERE workspace=$1 ORDER BY revision DESC LIMIT 1",&[&ws])?.ok_or_else(||invalid("missing_workflow"))?.get(0);
        let serial = self.next_serial(&p.order, Purpose::Develop, previous)?;
        let now = self.now()?;
        let bundle = self.development(&p, serial, now, flow)?;
        self.iteration_base(&bundle)?;
        // This check applies to new development, never to a later
        // forensics-only signature over an already sealed candidate.
        if bundle["scope"]["model_permit"]["expires_ms"]
            .as_u64()
            .is_some_and(|end| end <= now)
        {
            return refuse("invalid_model_permit");
        }
        if (work_version(&bundle)? == 2) != native {
            return refuse("unsupported_version");
        }
        self.insert_work(&p.order, Purpose::Develop, serial, bundle)
    }

    fn next_serial(&mut self, order: &RunId, action: Purpose, previous: u64) -> Result<i64> {
        let last:i64=self.tx.query_one("SELECT coalesce(max(serial),0) FROM clade.work_orders WHERE workspace=$1 AND work_order=$2 AND action=$3",&[&self.workspace.as_str(),&order.as_str(),&action.name()])?.get(0);
        if sql_number(previous)? != last {
            return refuse("stale_card");
        }
        Ok(last + 1)
    }

    fn stop_work(&mut self, order: &RunId, action: Purpose, reason: &str) -> Result<()> {
        self.tx.execute(
            "INSERT INTO clade.work_withdrawals(workspace,digest,reason)
            SELECT workspace,digest,$4 FROM clade.work_orders WHERE workspace=$1 AND work_order=$2
            AND (action=$3 OR $3='develop') ON CONFLICT DO NOTHING",
            &[
                &self.workspace.as_str(),
                &order.as_str(),
                &action.name(),
                &reason,
            ],
        )?;
        Ok(())
    }
    pub(super) fn withdraw_work(
        &mut self,
        order: &RunId,
        action: Purpose,
        serial: u64,
        hash: &str,
        reason: &str,
    ) -> Result<Value> {
        if reason.trim().is_empty() || reason.len() > 1024 {
            return refuse("invalid_reason");
        }
        let card = self.work_card(order, action, None)?;
        if card.serial == sql_number(serial)? && card.hash == hash {
            self.stop_work(order, action, reason)?;
        } else {
            // Only an exact historical source of an installed predecessor may
            // be withdrawn this way. Never stop the current card by accident.
            let source = self.tx.query_opt("SELECT 1 FROM clade.work_orders o
                JOIN clade.shipment_notes n ON n.workspace=o.workspace AND o.digest IN
                (n.appendix->>'development',n.appendix->>'merge_approval',n.appendix->>'qualification',n.appendix->>'submission')
                WHERE o.workspace=$1 AND o.work_order=$2 AND o.action=$3 AND o.serial=$4 AND o.digest=$5
                AND o.serial<$6 LIMIT 1",
                &[&self.workspace.as_str(),&order.as_str(),&action.name(),&sql_number(serial)?,&hash,&card.serial])?;
            if source.is_none() {
                return refuse("stale_card");
            }
        }
        // A prior baseline change may already have consumed the immutable
        // withdrawal slot. Explicit revocation still ends rollback rights.
        self.tx.execute("INSERT INTO clade.shipment_events(workspace,reference,seq,reason,actor)
            SELECT n.workspace,n.reference,m.seq+1,'revoked',$2 FROM clade.shipment_notes n JOIN clade.shipment_watermarks m USING(workspace,reference)
            WHERE n.workspace=$1 AND $2 IN (n.appendix->>'development',n.appendix->>'merge_approval',n.appendix->>'qualification',n.appendix->>'submission')
            AND NOT EXISTS(SELECT FROM clade.shipment_events e WHERE e.workspace=n.workspace AND e.reference=n.reference AND reason='revoked')",
            &[&self.workspace.as_str(),&hash])?;
        Ok(json!({"order":order,"action":action,"serial":serial,"withdrawn":true,"digest":hash}))
    }
    fn insert_work(
        &mut self,
        order: &RunId,
        action: Purpose,
        serial: i64,
        b: Value,
    ) -> Result<Value> {
        let hash = digest_version("approval", &b, work_version(&b)?).map_err(invalid)?;
        let plan: DocumentRef = decode(b["binding"]["plan"].clone())?;
        let authority: i64 = decode(b["authority_rev"].clone())?;
        let repo: &str = b["repo_id"].as_str().ok_or(Error::CorruptData)?;
        let flow: i64 = decode(b["flow_ref"]["revision"].clone())?;
        if serial > 1 && !b["post_merge"].is_object() {
            self.stop_work(order, action, "superseded")?;
        }
        self.tx.execute("INSERT INTO clade.work_orders(workspace,work_order,action,serial,repo_id,authority_rev,flow,plan,plan_rev,bundle,digest)
            VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)", &[&self.workspace.as_str(),&order.as_str(),&action.name(),&serial,&repo,&authority,&flow,&plan.id.as_str(),&sql_number(plan.revision.0.get())?,&b,&hash])?;
        Ok(
            json!({"order":order,"action":action,"serial":serial,"digest":hash,"scope_digest":b["scope_digest"],"expires_at":b["expires_at"]}),
        )
    }
    pub(super) fn propose_trial(&mut self, r: TrialRequest, previous: u64) -> Result<Value> {
        if self.simulated()? || r.action == Purpose::Develop {
            return refuse("not_ready");
        }
        let serial = self.next_serial(&r.order, r.action, previous)?;
        let now = self.now()?;
        let bundle = self.trial_bundle(&r, serial, now)?;
        self.unused_trial(&bundle)?;
        self.insert_work(&r.order, r.action, serial, bundle)
    }
    fn trial_bundle(&mut self, r: &TrialRequest, serial: i64, start: u64) -> Result<Value> {
        let dev = self.work_card(&r.order, Purpose::Develop, None)?;
        // A rollback is based on the separately registered prior deployment.
        // Still revalidate the entire original chain, including explicit stops.
        if dev.bundle["scope"]["editor"].is_object()
            || !dev.accepted()?
            || (r.action != Purpose::Rollback && !dev.approved()?)
            || dev.bundle["origin"] != "fixture"
        {
            return refuse("not_ready");
        }
        let row=self.tx.query_opt("SELECT record,expires_ms FROM clade.work_trials WHERE workspace=$1 AND id=$2 AND development_digest=$3",
            &[&self.workspace.as_str(),&r.id.as_str(),&dev.hash])?.ok_or_else(||invalid("not_ready"))?;
        let TrialSnapshot {
            target,
            risk,
            cost,
            difference,
            parent,
        } = from_record(row.get(0))?;
        if [&risk, &cost]
            .iter()
            .any(|s| s.trim().is_empty() || s.len() > 1024)
            || difference.trim().is_empty()
            || difference.len() > 65536
        {
            return refuse("invalid_target");
        }
        if target.purpose() != r.action {
            return refuse("target_mismatch");
        }
        let mut b = dev.bundle;
        validate_target(&b, &target, None)?;
        // Only the trusted fixture producer supplies these facts. Bind a merge
        // to the exact submitted candidate, and promotion to its signed merge.
        let source = match &target {
            TrialTarget::Merge { .. } => Some(Purpose::SubmitPr),
            TrialTarget::Promote { .. } => Some(Purpose::Merge),
            _ => None,
        };
        if let Some(action) = source {
            let prior = self.work_card(&r.order, action, None)?;
            if parent.as_ref() != Some(&prior.hash)
                || !prior.accepted()?
                || prior.consumed.len() != action.effects().len()
                || prior.bundle["development_digest"] != dev.hash
            {
                return refuse("not_ready");
            }
            let matches = match &target {
                TrialTarget::Merge { candidate, .. } => {
                    json!(candidate) == prior.bundle["target"]["candidate"]
                }
                TrialTarget::Promote { deployment, .. } => {
                    prior.approved()? && prior.signer() == Some(deployment.merge_signer.as_str())
                }
                _ => false,
            };
            if !matches {
                return refuse("target_mismatch");
            }
            b["parent_digest"] = json!(prior.hash);
        } else if parent.is_some() {
            return refuse("target_mismatch");
        }
        if let TrialTarget::SubmitPr { candidate, .. } | TrialTarget::Merge { candidate, .. } =
            &target
            && digest("trial_diff", &difference).map_err(invalid)? != candidate.diff
        {
            return refuse("target_mismatch");
        }
        b["risk"] = json!(risk);
        b["cost"] = json!(cost);
        b["difference"] = json!(difference);
        b["target_key"] = json!(
            target
                .target_key(&decode(b["repo_id"].clone())?)
                .map_err(invalid)?
        );
        let limit = u64::try_from(row.get::<_, i64>(1)).map_err(|_| invalid("approval_expired"))?;
        let dev_end = decode::<u64>(b["expires_at"].clone())?;
        let ttl = dev_end
            .checked_sub(decode(b["not_before"].clone())?)
            .ok_or(Error::CorruptData)?;
        let expires = limit
            .min(start + r.action.max_ms())
            .min(if r.action == Purpose::Rollback {
                start + ttl
            } else {
                dev_end
            });
        if expires <= start {
            return refuse("approval_expired");
        }
        b["action"] = json!(r.action);
        b["class"] = json!(r.action.class());
        b["serial"] = json!(serial);
        b["effects"] = json!(r.action.effects());
        b["trial"] = json!(r.id);
        b["target"] = json!(target);
        b["not_before"] = json!(start);
        b["expires_at"] = json!(expires);
        b["development_digest"] = json!(dev.hash);
        b["subject_ref"] = json!(digest("trial", &target).map_err(invalid)?);
        Ok(b)
    }
}
fn validate_target(b: &Value, target: &TrialTarget, signer: Option<&EventId>) -> Result<()> {
    let paths: Vec<String> = decode(b["paths"].clone())?;
    target
        .validate(
            &decode(b["base"].clone())?,
            &paths,
            &decode(b["author"].clone())?,
            signer,
        )
        .map_err(invalid)
}
