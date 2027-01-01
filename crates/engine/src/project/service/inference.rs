//! No Codex transport here. Independently scoped permission, final bytes,
//! provider accounting, and host-side adoption are separate facts.
use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    None,
    Synthetic,
    Real,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Experiment,
    Delivery,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Price {
    pub version: String,
    pub currency: String,
    pub until: u64,
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    pub fixed: u64,
}
impl Price {
    /// Prices in millionths of the smallest billing unit. Cached input is a
    /// subset of input. Reasoning is already included in output.
    pub fn charge(&self, u: &Usage) -> Validation<u64> {
        ensure(
            u.cached <= u.input && u.reasoning <= u.output && self.cached <= self.input,
            "invalid_usage",
        )?;
        let n = u128::from(u.input - u.cached) * u128::from(self.input);
        let n = n
            .checked_add(u128::from(u.cached) * u128::from(self.cached))
            .and_then(|n| n.checked_add(u128::from(u.output) * u128::from(self.output)))
            .ok_or("overflow")?;
        u64::try_from(n.div_ceil(1000000))
            .ok()
            .and_then(|x| x.checked_add(self.fixed))
            .ok_or("overflow")
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelPermit {
    pub schema: u8,
    pub workspace: String,
    pub repo_id: String,
    pub order: String,
    pub origin: Origin,
    pub purpose: Purpose,
    pub source: Source,
    pub base: GitOid,
    pub client: String,
    pub binary: String,
    pub protocol: String,
    pub processors: String,
    pub adapter: String,
    pub route: String,
    pub provider: String,
    pub project: String,
    pub model: String,
    pub tier: String,
    pub allowed: BTreeMap<String, String>,
    pub region: String,
    pub retention: String,
    pub destruction: String,
    pub meter: String,
    pub price: Price,
    pub max_output: u64,
    pub single: u64,
    pub total: u64,
    pub calls: u64,
    pub epoch: u64,
    pub until: u64,
}
impl ModelPermit {
    pub fn validate(&self, b: &ServiceBinding, now: u64) -> Validation {
        b.current(now)?;
        ensure(
            self.schema == 2
                && self.workspace == b.workspace
                && self.repo_id == b.repo_id
                && self.origin == b.origin
                && b.native(&self.base)
                && self.route == b.reference()?
                && self.epoch > 0
                && self.calls > 0
                && self.calls <= 1024
                && self.max_output > 0
                && self.max_output <= 131072
                && self.single <= self.total
                && now < self.until
                && self.until <= self.price.until
                && self.until <= b.expires_at
                && self.price.currency.len() == 3
                && self.price.currency.bytes().all(|c| c.is_ascii_uppercase())
                && self.meter == "byte-bound-v1"
                && self.retention == "none"
                && self.destruction == "after-response"
                && hashes([
                    &self.binary,
                    &self.protocol,
                    &self.processors,
                    &self.adapter,
                ])
                && [
                    &self.order,
                    &self.client,
                    &self.provider,
                    &self.project,
                    &self.model,
                    &self.tier,
                    &self.region,
                    &self.price.version,
                ]
                .iter()
                .all(|s| name(s))
                && !self.allowed.is_empty()
                && self.allowed.len() <= 128
                && self.allowed.iter().all(|(k, v)| {
                    sha256(k)
                        && matches!(
                            v.as_str(),
                            "system" | "source" | "knowledge" | "diagnostic" | "task"
                        )
                })
                && matches!(
                    (b.origin, self.source, self.purpose),
                    (_, Source::None, Purpose::Experiment)
                        | (
                            Origin::Fixture | Origin::Lab,
                            Source::Synthetic,
                            Purpose::Experiment
                        )
                        | (Origin::Live, Source::Real, _)
                ),
            "invalid_model_permit",
        )
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub permit_ref: String,
    pub development: String,
    pub scope: String,
    pub epoch: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub fence: String,
    pub session: String,
    pub previous: String,
    pub draft: String,
    pub round: u64,
    pub schema_ref: String,
    pub required: Vec<String>,
    pub selected: Vec<String>,
    pub budget: String,
    pub deadline: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Payload {
    pub model: String,
    pub tier: String,
    pub parts: Vec<String>,
    pub schema_ref: String,
    pub max_output_tokens: u64,
    pub store: bool,
    pub tools: Vec<String>,
    pub metadata: BTreeMap<String, String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    pub order: String,
    pub grant: String,
    pub frame: Frame,
    pub route: String,
    pub project: String,
    pub model: String,
    pub sequence: u8,
    pub body_sha256: String,
    pub composition: Vec<String>,
    pub input_bound: u64,
    pub max_output: u64,
    pub reserved: u64,
}
impl Call {
    pub fn id(&self) -> Validation<String> {
        digest("model_call", &(&self.order, &self.grant, &self.frame))
    }
    pub fn bind(
        p: &ModelPermit,
        g: &Grant,
        f: &Frame,
        materials: &BTreeMap<String, String>,
        wire: &[u8],
    ) -> Validation<Self> {
        ensure(
            p.source != Source::None
                && g.permit_ref == digest("model_permit", p)?
                && hashes([&g.development, &g.scope])
                && p.epoch == g.epoch
                && !f.required.is_empty()
                && f.required
                    .iter()
                    .any(|k| p.allowed.get(k).is_some_and(|v| v == "system"))
                && f.selected
                    .iter()
                    .all(|k| p.allowed.get(k).is_some_and(|v| v != "system"))
                && f.deadline <= p.until
                && f.round > 0
                && f.round <= p.calls
                && hashes([
                    &f.fence,
                    &f.session,
                    &f.previous,
                    &f.draft,
                    &f.schema_ref,
                    &f.budget,
                ]),
            "invalid_call",
        )?;
        let refs: Vec<_> = f.required.iter().chain(&f.selected).cloned().collect();
        ensure(
            refs.len() <= 128
                && refs.iter().collect::<std::collections::BTreeSet<_>>().len() == refs.len(),
            "invalid_disclosure",
        )?;
        let mut parts = Vec::new();
        for h in &refs {
            let text = materials.get(h).ok_or("denied")?;
            ensure(
                p.allowed.contains_key(h) && !text.is_empty() && hash(text.as_bytes()) == *h,
                "denied",
            )?;
            ensure(text.len() <= 1048576, "limit")?;
            parts.push(text.clone());
        }
        let payload = Payload {
            model: p.model.clone(),
            tier: p.tier.clone(),
            parts,
            schema_ref: f.schema_ref.clone(),
            max_output_tokens: p.max_output,
            store: false,
            tools: vec![],
            metadata: BTreeMap::new(),
        };
        ensure(wire == encode(&payload)?, "invalid_disclosure")?;
        let bound = wire.len() as u64;
        let cost = p.price.charge(&Usage {
            input: bound,
            cached: 0,
            output: p.max_output,
            reasoning: 0,
        })?;
        ensure(cost <= p.single, "over_budget")?;
        let composition = vec![
            digest("ordered_parts", &refs)?,
            digest("metadata", &payload.metadata)?,
            digest("cache", &payload.store)?,
            digest("tools", &payload.tools)?,
            digest("output", &(&payload.schema_ref, p.max_output))?,
        ];
        Ok(Self {
            order: p.order.clone(),
            grant: digest("model_grant", g)?,
            frame: f.clone(),
            route: p.route.clone(),
            project: p.project.clone(),
            model: p.model.clone(),
            sequence: 1,
            body_sha256: hash(wire),
            composition,
            input_bound: bound,
            max_output: p.max_output,
            reserved: cost,
        })
    }
    pub fn validate(&self, b: &ServiceBinding, r: &Request, now: u64) -> Validation {
        ensure(
            self.route == b.reference()?
                && self.sequence == 1
                && self.frame.deadline == r.expires_at
                && now < self.frame.deadline
                && r.subject_ref == self.grant
                && r.expected_state == self.frame.draft
                && r.inputs == self.composition
                && hashes([&self.body_sha256])
                && self.max_output > 0,
            "invalid_call",
        )
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Usage {
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    pub reasoning: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bill {
    pub check: Check,
    pub body_sha256: String,
    pub source: Source,
    pub project: String,
    pub provider: String,
    pub model: String,
    pub tier: String,
    pub provider_request: String,
    pub response: String,
    pub reply_sha256: String,
    pub usage: Usage,
    pub price: String,
    pub charged: u64,
    pub account_ref: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Witness {
    pub bill: String,
    pub process: String,
    pub rpc: String,
    pub thread: String,
    pub turn: String,
    pub item: String,
    pub reply_sha256: String,
    pub action_digest: String,
    pub completed_at: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub schema_ref: String,
    pub action_ref: String,
}
impl Bill {
    pub fn verify(&self, p: &ModelPermit, r: &Request) -> Validation {
        let Target::Inference(c) = &r.action else {
            return Err("wrong_service");
        };
        ensure(
            c.route == p.route
                && c.model == p.model
                && c.project == p.project
                && c.order == p.order
                && c.max_output == p.max_output
                && r.origin == p.origin
                && r.workspace == p.workspace
                && r.repo_id == p.repo_id
                && self.check == r.lookup()?
                && self.body_sha256 == c.body_sha256
                && self.source == p.source
                && self.project == p.project
                && self.provider == p.provider
                && self.model == p.model
                && self.tier == p.tier
                && self.price == digest("price", &p.price)?
                && name(&self.provider_request)
                && name(&self.response)
                && hashes([&self.reply_sha256, &self.account_ref])
                && self.usage.input <= c.input_bound
                && self.usage.output <= c.max_output
                && self.charged == p.price.charge(&self.usage)?
                && self.charged <= c.reserved,
            "billing_conflict",
        )
    }
}
/// An offline policy calculation only, never an authorization or a receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Policy {
    LocalOnly,
    FixtureOnly,
    RequiresLiveProof,
}
impl ModelPermit {
    pub fn policy(&self, b: &ServiceBinding, now: u64) -> Validation<Policy> {
        self.validate(b, now)?;
        Ok(match (b.origin, self.purpose, self.source) {
            (Origin::Live, Purpose::Delivery, Source::Real) => Policy::RequiresLiveProof,
            (Origin::Fixture | Origin::Lab, Purpose::Experiment, Source::Synthetic) => {
                Policy::FixtureOnly
            }
            _ => Policy::LocalOnly,
        })
    }
}
