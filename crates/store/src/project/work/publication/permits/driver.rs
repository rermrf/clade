//! Isolated transition driver. No merge transport and no capability to
//! reconstruct a winning dispatch after commit. Omitted from normal builds.
use super::*;
#[derive(Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case", deny_unknown_fields)]
pub(in crate::project::work::publication) enum Injection {
    Mark { permit: String, version: i64 },
    Observe { body: Value, mac: String },
}

impl Store {
    pub(in crate::project::work::publication) fn exercise(
        &mut self,
        cmd: &Command,
        input: &Injection,
    ) -> Result<Value> {
        let isolated:bool=self.client.query_one("SELECT current_setting('data_directory') LIKE '/var/lib/postgresql/data/clade-pg-%' AND (current_database()='work_permits' OR
            ($1 AND current_database()='work_restored' AND EXISTS (SELECT FROM clade.snapshot_gate WHERE workspace=$2 AND frozen)))",
            &[&matches!(input,Injection::Observe{..}),&self.workspace.as_str()])?.get(0);
        require(isolated, "publication_disabled")?;
        match input {
            Injection::Mark { permit, version } => {
                require(
                    cmd.op == Op::Authorize && cmd.previous.is_none(),
                    "invalid_input",
                )?;
                let state = self.publication_lock(|c| {
                    let s = c.publication_state(&cmd.order, &cmd.reference)?;
                    require(
                        s.dev["origin"] == "fixture"
                            && s.binding.hosted()?.gateway == "loopback"
                            && s.binding.hosted()?.merge_proof.is_some()
                            && s.binding.hosted()?.delivery.is_none(),
                        "publication_disabled",
                    )?;
                    c.submitted(&s)?;
                    c.dispatchable(&s, cmd, permit, *version)?;
                    Ok(s)
                })?;
                let evidence = self.observe(&state, Op::Authorize)?;
                self.publication_lock(|c| {
                    let s = c.same_state(cmd, &state, Op::Authorize)?;
                    require(s.evidence()? == &evidence, "stale_evidence")?;
                    let p = c.dispatchable(&s, cmd, permit, *version)?;
                    let proof = &p["request"];
                    let intent = text(&proof["intent"])?;
                    let sent = c.mark_permit(&s, cmd, &p, permit, *version)?;
                    let result = json!({"state":"possibly_sent","intent":intent,"request":proof,
                        "sent_ms":sent,"outbound":false});
                    c.note(Op::Authorize, &s.reference, &result)?;
                    Ok(result)
                })
            }
            Injection::Observe { body, mac } => {
                require(
                    cmd.op == Op::Check && cmd.previous.is_some(),
                    "invalid_input",
                )?;
                self.publication_tx(true, |c| c.record_observation(cmd, body, mac, false))
            }
        }
    }
}
