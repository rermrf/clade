//! Entire quota account shares one transaction, including across grants and
//! workspaces. A sender wins only on the transition Reserved -> Marked.
use super::*;
use inference::*;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Account {
    pub project: String,
    pub currency: String,
    pub ceiling: u64,
    pub calls: u64,
    pub per_minute: u64,
}
#[derive(Serialize, Deserialize, Default)]
struct Ledger {
    // One controller-wide book. A change of provider account cannot
    // change the order key, reset the cumulative cap or skip a marker.
    accounts: BTreeMap<String, Account>,
    calls: BTreeMap<String, Entry>,
    current: BTreeMap<String, Active>,
    usage: BTreeMap<String, String>,
    alerts: Vec<(Signed<Receipt>, Signed<Bill>, Signed<Witness>)>,
    last: BTreeMap<String, String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Active {
    pub version: u64,
    pub grant: Grant,
    pub frame: Frame,
    pub revoked: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Phase {
    Reserved,
    Marked,
    Cancelled,
    Consumed,
    NotApplied,
    Rejected,
    Conflict,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub request: Request,
    pub permit: ModelPermit,
    pub authorization: Signed<Grant>,
    pub permission: Signed<ModelPermit>,
    pub phase: Phase,
    pub version: u64,
    pub held: u64,
    pub sent: u64,
    pub fact: Option<Signed<Receipt>>,
    pub bill: Option<Signed<Bill>>,
    pub witness: Option<Signed<Witness>>,
    pub consumption: Option<String>,
    /// Canonical reference only, never raw model text or hidden reasoning.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<Action>,
}
impl Entry {
    fn pending(&self) -> bool {
        matches!(
            self.phase,
            Phase::Reserved | Phase::Marked | Phase::Conflict
        )
    }
    fn order(&self) -> (&str, &str, &str) {
        (
            &self.permit.workspace,
            &self.permit.repo_id,
            &self.permit.order,
        )
    }
    fn candidate(&self) -> Result<&Call> {
        if let Target::Inference(c) = &self.request.action {
            Ok(c)
        } else {
            Err("wrong_service")
        }
    }
}
pub struct Meter<'a> {
    pub journal: &'a Journal,
    pub binding: &'a ServiceBinding,
    pub account: &'a Account,
    pub permit_key: &'a Key,
}
pub struct Input<'a> {
    pub permit: &'a Signed<ModelPermit>,
    pub grant: &'a Signed<Grant>,
    pub frame: &'a Frame,
    pub materials: &'a BTreeMap<String, String>,
    pub wire: &'a [u8],
}
pub struct Observation<'a> {
    pub fact: Signed<Receipt>,
    pub proxy: Signed<Witness>,
    pub provider: Signed<Bill>,
    pub reply: &'a [u8],
}
fn order(p: &ModelPermit) -> Result<String> {
    digest("order", &(&p.workspace, &p.repo_id, &p.order))
}
impl Meter<'_> {
    fn tx<R>(&self, op: impl FnOnce(&mut Ledger) -> Result<R>) -> Result<R> {
        ensure(
            self.binding.origin != Origin::Live,
            "unsupported_capability",
        )?;
        ensure(
            self.binding.accounting_root == self.journal.root(),
            "wrong_ledger",
        )?;
        self.journal.transact(|l: &mut Ledger| {
            ensure(
                l.accounts
                    .entry(self.account.project.clone())
                    .or_insert_with(|| self.account.clone())
                    == self.account,
                "account_mismatch",
            )?;
            op(l)
        })
    }
    /// Controller path only. The current grant and frame are not a model input.
    pub fn activate(&self, permit: &ModelPermit, active: &Signed<Active>, key: &Key) -> Result {
        permit.validate(self.binding, clock()?)?;
        active.authenticate(self.binding, Role::Controller, key)?;
        ensure(
            active.body.version > 0
                && active.body.grant.epoch == permit.epoch
                && active.body.grant.permit_ref == digest("model_permit", permit)?,
            "wrong_grant",
        )?;
        self.tx(|l| {
            ensure(
                self.account.project == permit.project
                    && self.account.currency == permit.price.currency,
                "account_mismatch",
            )?;
            let id = order(permit)?;
            ensure(
                !l.calls.values().any(|e| {
                    e.pending()
                        && e.order() == (&permit.workspace, &permit.repo_id, &permit.order)
                        && e.permit.project != permit.project
                }),
                "possibly_sent",
            )?;
            ensure(
                l.calls.values().all(|e| {
                    e.order() != (&permit.workspace, &permit.repo_id, &permit.order)
                        || e.permit.price.currency == permit.price.currency
                }),
                "currency_mismatch",
            )?;
            if let Some(old) = l.current.get(&id) {
                if old == &active.body {
                    return Ok(());
                }
                ensure(
                    active.body.version > old.version
                        && active.body.grant.epoch >= old.grant.epoch
                        && (!old.revoked || active.body.grant.epoch > old.grant.epoch)
                        && (active.body.grant.epoch > old.grant.epoch
                            || (active.body.grant == old.grant
                                && active.body.frame.round >= old.frame.round)),
                    "stale",
                )?;
            }
            l.current.insert(id, active.body.clone());
            Ok(())
        })
    }
    fn balance(&self, l: &Ledger, p: &ModelPermit) -> Result {
        let sum = |n: u64, e: &Entry| n.checked_add(e.held).ok_or("overflow");
        ensure(
            l.alerts.is_empty()
                && l.calls
                    .values()
                    .filter(|e| e.permit.project == p.project)
                    .count() as u64
                    <= self.account.calls
                && l.calls
                    .values()
                    .filter(|e| e.permit.project == p.project)
                    .try_fold(0, sum)?
                    <= self.account.ceiling
                && l.calls
                    .values()
                    .filter(|e| e.order() == (&p.workspace, &p.repo_id, &p.order))
                    .try_fold(0, sum)?
                    <= p.total,
            "account_frozen",
        )
    }
    fn prepare(&self, l: &Ledger, input: &Input<'_>, now: u64) -> Result<Call> {
        let p = &input.permit.body;
        let g = &input.grant.body;
        input
            .permit
            .authenticate(self.binding, Role::Permit, self.permit_key)?;
        input
            .grant
            .authenticate(self.binding, Role::Permit, self.permit_key)?;
        p.validate(self.binding, now)?;
        ensure(
            p.project == self.account.project
                && p.price.currency == self.account.currency
                && now < input.frame.deadline,
            "denied",
        )?;
        self.balance(l, p)?;
        let active = l.current.get(&order(p)?).ok_or("denied")?;
        ensure(
            !active.revoked && active.grant == *g && active.frame == *input.frame,
            "stale",
        )?;
        Call::bind(p, g, input.frame, input.materials, input.wire)
    }
    pub fn reserve(&self, input: &Input<'_>) -> Result<Entry> {
        self.tx(|l| {
            let now = clock()?;
            let p = &input.permit.body;
            let c = self.prepare(l, input, now)?;
            let id = c.id()?;
            if let Some(old) = l.calls.get(&id) {
                ensure(old.candidate()? == &c, "conflict")?;
                return Ok(old.clone());
            }
            ensure(c.frame.previous == previous(l, p)?, "broken_chain")?;
            let same = |x: &&Entry| {
                x.order() == (p.workspace.as_str(), p.repo_id.as_str(), p.order.as_str())
            };
            let prior: Vec<_> = l.calls.values().filter(same).collect();
            ensure(!prior.iter().any(|x| x.pending()), "possibly_sent")?;
            for x in &prior {
                ensure(x.candidate()?.frame.round < c.frame.round, "stale")?;
                if matches!(
                    x.phase,
                    Phase::NotApplied | Phase::Cancelled | Phase::Rejected
                ) {
                    ensure(x.candidate()?.grant != c.grant, "new_approval_required")?;
                }
            }
            let sum = |acc: u64, x: &Entry| acc.checked_add(x.held).ok_or("overflow");
            ensure(
                l.calls
                    .values()
                    .filter(|e| e.permit.project == p.project)
                    .count()
                    < (self.account.calls as usize)
                    && prior.len() < (p.calls as usize)
                    && l.calls
                        .values()
                        .filter(|e| e.permit.project == p.project)
                        .try_fold(c.reserved, sum)?
                        <= self.account.ceiling
                    && prior.into_iter().try_fold(c.reserved, sum)? <= p.total,
                "over_budget",
            )?;
            let req = Request::prepare(
                self.binding,
                Target::Inference(c.clone()),
                c.grant.clone(),
                c.frame.draft.clone(),
                c.composition.clone(),
                now..c.frame.deadline,
            )?;
            req.check(self.binding, now)?;
            let entry = Entry {
                request: req,
                version: l.current.get(&order(p)?).ok_or("denied")?.version,
                permit: p.clone(),
                authorization: input.grant.clone(),
                permission: input.permit.clone(),
                phase: Phase::Reserved,
                held: c.reserved,
                sent: 0,
                fact: None,
                bill: None,
                witness: None,
                consumption: None,
                action: None,
            };
            l.calls.insert(id, entry.clone());
            Ok(entry)
        })
    }
    pub fn cancel(&self, id: &str, cancellation: &Signed<Check>, controller: &Key) -> Result {
        cancellation.authenticate(self.binding, Role::Controller, controller)?;
        self.tx(|l| {
            let e = l.calls.get_mut(id).ok_or("unknown_call")?;
            ensure(
                e.request.service_binding_ref == self.binding.reference()?
                    && e.request.lookup()? == cancellation.body,
                "denied",
            )?;
            ensure(e.phase == Phase::Reserved, "possibly_sent")?;
            e.held = 0;
            e.phase = Phase::Cancelled;
            Ok(())
        })
    }
    pub fn dispatch<R>(
        &self,
        input: &Input<'_>,
        outlet: impl FnOnce(&Request, &[u8]) -> Result<R>,
    ) -> Result<R> {
        let request = self.tx(|l| {
            let now = clock()?;
            let c = self.prepare(l, input, now)?;
            ensure(
                c.frame.previous == previous(l, &input.permit.body)?,
                "broken_chain",
            )?;
            ensure(
                (l.calls
                    .values()
                    .filter(|e| {
                        e.permit.project == self.account.project
                            && e.sent > 0
                            && e.sent.saturating_add(60000) > now
                    })
                    .count() as u64)
                    < self.account.per_minute,
                "rate_limit",
            )?;
            let version = l
                .current
                .get(&order(&input.permit.body)?)
                .ok_or("denied")?
                .version;
            let e = l.calls.get_mut(&c.id()?).ok_or("unknown_call")?;
            ensure(e.version == version, "stale")?;
            ensure(
                e.candidate()? == &c && e.phase == Phase::Reserved,
                "possibly_sent",
            )?;
            e.request.check(self.binding, now)?;
            e.phase = Phase::Marked;
            e.sent = now;
            Ok(e.request.clone())
        })?;
        outlet(&request, input.wire)
    }
    pub fn lookup(&self, id: &str) -> Result<Entry> {
        self.tx(|l| {
            let e = l.calls.get(id).ok_or("unknown_call")?;
            ensure(
                e.request.service_binding_ref == self.binding.reference()?,
                "wrong_service",
            )?;
            Ok(e.clone())
        })
    }
    pub fn settle(
        &self,
        id: &str,
        seen: Observation<'_>,
        proxy: &Key,
        provider: &Key,
    ) -> Result<Entry> {
        self.tx(|l| {
            let now = clock()?;
            let saved = l.calls.get(id).ok_or("unknown_call")?;
            ensure(
                saved.permit.project == self.account.project
                    && saved.request.service_binding_ref == self.binding.reference()?,
                "wrong_service",
            )?;
            let eligible = self.balance(l, &saved.permit).is_ok()
                && previous(l, &saved.permit)? == saved.candidate()?.frame.previous;
            let e = l.calls.get_mut(id).ok_or("unknown_call")?;
            let r = &e.request;
            ensure(e.sent != 0, "not_pending")?;
            seen.fact.verify(self.binding, proxy, r, e.sent, now)?;
            seen.proxy.authenticate(self.binding, Role::Proxy, proxy)?;
            seen.provider
                .authenticate(self.binding, Role::Provider, provider)?;
            let bill = &seen.provider.body;
            let w = &seen.proxy.body;
            let usage_id = digest(
                "provider_usage",
                &(&bill.project, &bill.provider, &bill.provider_request),
            )?;
            let p = &e.permit;
            let c = e.candidate()?.clone();
            let denial = matches!(seen.fact.body.result, Outcome::NotApplied { .. });
            let no_result = bill.usage.output == 0
                && bill.usage.reasoning == 0
                && bill.response == "none"
                && w.action_digest == hash(b"")
                && bill.reply_sha256 == hash(b"")
                && seen.reply.is_empty();
            let valid = (!denial || no_result)
                && (denial || bill.response != "none")
                && bill.verify(p, r).is_ok()
                && w.bill == digest("bill", &seen.provider)?
                && w.reply_sha256 == bill.reply_sha256
                && w.completed_at >= e.sent
                && w.completed_at <= seen.fact.body.observed_at
                && [&w.process, &w.rpc, &w.item, &w.turn, &w.thread]
                    .iter()
                    .all(|v| name(v))
                && l.usage.get(&usage_id).is_none_or(|old| old == id)
                && (denial || seen.fact.matches(w, std::slice::from_ref(&w.bill)).is_ok());
            if matches!(seen.fact.body.result, Outcome::Pending) {
                return Err("possibly_sent");
            }
            if e.phase == Phase::Conflict {
                return Err("billing_conflict");
            }
            if !valid
                || e.fact.as_ref().is_some_and(|a| {
                    a != &seen.fact
                        || e.bill.as_ref() != Some(&seen.provider)
                        || e.witness.as_ref() != Some(&seen.proxy)
                })
            {
                l.alerts.push((seen.fact, seen.provider, seen.proxy));
                e.phase = Phase::Conflict;
                e.held = c.reserved;
                return Ok(Err("billing_conflict"));
            }
            if e.fact.is_some() {
                return Ok(Ok(e.clone()));
            }
            ensure(e.phase == Phase::Marked, "conflict")?;
            l.usage.insert(usage_id, id.to_owned());
            let active = l.current.get(&order(p)?).ok_or("unknown_call")?;
            let parsed = accepted_action(&c, w, seen.reply).ok();
            let usable = eligible
                && p.validate(self.binding, now).is_ok()
                && parsed.is_some()
                && now < r.expires_at
                && !active.revoked
                && active.version == e.version
                && active.frame == c.frame
                && digest("model_grant", &active.grant)? == c.grant;
            e.phase = if denial {
                Phase::NotApplied
            } else if usable {
                e.action = parsed;
                e.consumption = Some(digest(
                    "consumed_call",
                    &(
                        &c.frame.previous,
                        id,
                        &seen.proxy,
                        &seen.provider,
                        &w.action_digest,
                    ),
                )?);
                l.last
                    .insert(order(p)?, e.consumption.clone().ok_or("broken_chain")?);
                Phase::Consumed
            } else {
                Phase::Rejected
            };
            e.held = bill.charged;
            e.bill = Some(seen.provider);
            e.fact = Some(seen.fact);
            e.witness = Some(seen.proxy);
            Ok(Ok(e.clone()))
        })?
    }
}
fn accepted_action(c: &Call, w: &Witness, reply: &[u8]) -> Result<Action> {
    let a: Action = decode(reply)?;
    ensure(
        hash(reply) == w.reply_sha256
            && a.schema_ref == c.frame.schema_ref
            && sha_ref(&a.action_ref)
            && digest("model_action", &a)? == w.action_digest,
        "invalid_action",
    )?;
    Ok(a)
}
fn sha_ref(s: &str) -> bool {
    clade_engine::delivery::sha256(s)
}

fn previous(l: &Ledger, p: &ModelPermit) -> Result<String> {
    let id = order(p)?;
    Ok(l.last
        .get(&id)
        .cloned()
        .unwrap_or(digest("first_call", &id)?))
}
pub fn first_call(p: &ModelPermit) -> Result<String> {
    digest("first_call", &order(p)?)
}

impl Meter<'_> {
    /// Offline policy projection for one independently observed call. The
    /// result cannot be presented to a sender or replace a current ledger.
    pub fn audit_call(
        &self,
        e: &Entry,
        proxy: &Key,
        provider: &Key,
        now: u64,
    ) -> Result<(Policy, String)> {
        let p = &e.permission.body;
        let permission = p.policy(self.binding, now)?;
        e.permission
            .authenticate(self.binding, Role::Permit, self.permit_key)?;
        e.authorization
            .authenticate(self.binding, Role::Permit, self.permit_key)?;
        let c = e.candidate()?;
        let id = c.id()?;
        let w = e.witness.as_ref().ok_or("missing_history")?;
        let bill = e.bill.as_ref().ok_or("missing_history")?;
        let fact = e.fact.as_ref().ok_or("missing_history")?;
        e.request.check(self.binding, e.sent)?;
        fact.verify(self.binding, proxy, &e.request, e.sent, now)?;
        fact.matches(&w.body, std::slice::from_ref(&w.body.bill))?;
        w.authenticate(self.binding, Role::Proxy, proxy)?;
        bill.authenticate(self.binding, Role::Provider, provider)?;
        bill.body.verify(p, &e.request)?;
        let grant = &e.authorization.body;
        let action = e.action.as_ref().ok_or("missing_history")?;
        accepted_action(c, &w.body, &encode(action)?)?;
        let actual = digest(
            "consumed_call",
            &(&c.frame.previous, id, w, bill, &w.body.action_digest),
        )?;
        ensure(
            e.phase == Phase::Consumed
                && *p == e.permit
                && p.source != Source::None
                && self.account.project == p.project
                && self.account.currency == p.price.currency
                && grant.permit_ref == digest("model_permit", p)?
                && grant.epoch == p.epoch
                && c.grant == digest("model_grant", grant)?
                && c.frame.deadline <= p.until
                && c.reserved <= p.single
                && e.held == bill.body.charged
                && w.body.bill == digest("bill", bill)?
                && w.body.reply_sha256 == bill.body.reply_sha256
                && e.sent <= w.body.completed_at
                && w.body.completed_at <= fact.body.observed_at
                && w.body.completed_at < c.frame.deadline
                && bill.body.response != "none"
                && [
                    &w.body.process,
                    &w.body.rpc,
                    &w.body.item,
                    &w.body.turn,
                    &w.body.thread,
                ]
                .iter()
                .all(|id| name(id))
                && e.consumption.as_ref() == Some(&actual),
            "broken_chain",
        )?;
        Ok((permission, actual))
    }
    /// Rebuild the consumption chain under the shared account lock. The ledger
    /// contains signed facts, not the response text or provider credentials.
    pub fn trace(
        &self,
        p: &ModelPermit,
        development: &str,
        proxy: &Key,
        provider: &Key,
        now: u64,
    ) -> Result<Vec<String>> {
        p.validate(self.binding, now)?;
        self.tx(|l| {
            self.balance(l, p)?;
            let active = l.current.get(&order(p)?).ok_or("denied")?;
            ensure(
                !active.revoked
                    && active.grant.permit_ref == digest("model_permit", p)?
                    && active.grant.development == development,
                "revoked",
            )?;
            let mut entries: Vec<_> = l
                .calls
                .values()
                .filter(|e| e.order() == (&p.workspace, &p.repo_id, &p.order))
                .collect();
            entries.sort_by_key(|e| e.candidate().map(|c| c.frame.round).unwrap_or(0));
            let mut chain = vec![];
            let mut last = first_call(p)?;
            for e in entries {
                ensure(!e.pending(), "possibly_sent")?;
                if matches!(e.phase, Phase::Cancelled | Phase::NotApplied) {
                    continue;
                }
                ensure(
                    e.phase == Phase::Consumed && e.permit == *p && e.permission.body == *p,
                    "ineligible",
                )?;
                ensure(
                    e.authorization.body == active.grant && e.candidate()?.frame.previous == last,
                    "broken_chain",
                )?;
                let (_, id) = self.audit_call(e, proxy, provider, now)?;
                last = id;
                chain.push(last.clone());
            }
            ensure(
                !chain.is_empty()
                    && last == previous(l, p)?
                    && l.calls.values().any(|e| {
                        e.consumption.as_ref() == Some(&last)
                            && e.version == active.version
                            && e.candidate().is_ok_and(|c| c.frame == active.frame)
                    }),
                "broken_chain",
            )?;
            Ok(chain)
        })
    }
}
