//! The local verifier is a distinct authority, not an installation.
use super::*;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::project::work) struct Services {
    pub checker_port: u16,
    pub assertions: std::collections::BTreeMap<String, String>,
    pub review_key: String,
    pub verify_key: String,
    pub read_key: String,
    pub review_proof: String,
    pub verify_proof: String,
}
impl Services {
    pub(in crate::project::work) fn validate(&self) -> Result<()> {
        let keys = [
            &self.review_key,
            &self.verify_key,
            &self.read_key,
            &self.review_proof,
            &self.verify_proof,
        ];
        require(
            self.assertions.len() <= 32
                && self
                    .assertions
                    .iter()
                    .all(|(p, h)| clade_engine::project::candidate::portable(p) && sha256(h))
                && self.checker_port > 0
                && keys
                    .iter()
                    .enumerate()
                    .all(|(i, k)| sha256(k) && !keys[..i].contains(k)),
            "invalid_local_services",
        )
    }
}
pub(super) enum Route {
    Local(Services),
    Hosted(Box<Binding>),
}
impl Route {
    pub(super) fn hosted(&self) -> Result<&Binding> {
        match self {
            Self::Hosted(b) => Ok(b),
            _ => refuse("publication_disabled"),
        }
    }
    pub(super) fn hash(&self) -> Result<String> {
        match self {
            Self::Hosted(b) => sum("publication_binding", b),
            Self::Local(s) => sum("local_services", s),
        }
    }
    pub(super) fn credential(&self, role: &str) -> Result<&str> {
        macro_rules! key {
            ($k:ident) => {
                match self {
                    Self::Hosted(b) => &b.$k,
                    Self::Local(s) => &s.$k,
                }
            };
        }
        Ok(match role {
            "REVIEW" => key!(review_key),
            "VERIFY" => key!(verify_key),
            "READ" => key!(read_key),
            "REVIEW_PROOF" => key!(review_proof),
            "VERIFY_PROOF" => key!(verify_proof),
            _ => return refuse("wrong_service"),
        })
    }
}
/// Physical mapping is appended only after Local verification. An old
/// publication binding without these role pins remains unable to serve live.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Trust {
    pub(super) ci: String,
    project: String,
    identity: String,
    reviewer: String,
    authority: clade_engine::device::context::agent::v2::experiment::Authority,
}
impl Binding {
    pub(super) fn valid_live(&self) -> bool {
        self.live.as_ref().is_none_or(|t| {
            self.local_port == 0
                && sha256(&t.ci)
                && ![
                    &t.reviewer,
                    &t.authority.b1,
                    &t.authority.b2,
                    &t.authority.attestor,
                    &t.authority.verifier,
                ]
                .contains(&&t.ci)
                && self.delivery.is_some()
                && self.source_ref.is_some()
                && t.authority.distinct(&t.reviewer)
                && t.project.starts_with("proj_")
                && sha256(&t.identity)
                && self
                    .gateway
                    .split('.')
                    .all(|name| !name.starts_with('-') && !name.ends_with('-') && name.len() <= 63)
                && self
                    .gateway
                    .rsplit('.')
                    .next()
                    .is_some_and(|s| s.len() >= 2 && s.bytes().all(|b| b.is_ascii_lowercase()))
        })
    }
    pub(super) fn same_domain(&self, origin: &Value) -> bool {
        if self.live.is_some() {
            origin == "live"
                && !cfg!(any(feature = "simulation", feature = "delivery-lab"))
                && self.valid_live()
        } else if self.local_port == 0 {
            origin == "lab"
        } else {
            origin == "fixture"
        }
    }
    fn permits_live(&self, dev: &Value) -> Result<()> {
        use clade_engine::device::context::agent::v2::experiment::{Policy, domain};
        let p = &dev["scope"]["model_permit"];
        let x = Policy::parse(p).map_err(invalid)?;
        let trust = self.live.as_ref().ok_or_else(|| invalid("ineligible"))?;
        require(
            x.purpose == "delivery"
                && x.source == "real"
                && x.base == dev["base"]
                && x.project == trust.project
                && x.identity == trust.identity
                && x.reviewer.as_ref() == Some(&trust.reviewer)
                && json!(x.authority) == json!(trust.authority)
                && p["processors"] == dev["scope"]["processors_digest"]
                && dev["scope"]["model_policy_ref"]
                    == digest_version(domain(p), p, 2).map_err(invalid)?
                && dev["scope"]["model_permit"]["data_class"]
                    == dev["scope"]["data_policy"]["class"]
                && dev["scope"]["data_policy"]["inference_outbound"] == true,
            "ineligible",
        )
    }
}
impl Context<'_, '_> {
    pub(super) fn route(&mut self, dev: &Value, outbound: bool) -> Result<Route> {
        if dev["scope"]["mode"] == "local" && !outbound {
            let service: Services = decode(dev["scope"]["local_services"].clone())?;
            service.validate()?;
            return Ok(Route::Local(service));
        }
        let b = self.publication_binding(&decode(dev["repo_id"].clone())?)?;
        require(
            dev["repository"] == b.repository.as_str()
                && b.same_domain(&dev["origin"])
                && (b.live.is_none() || dev["scope"]["mode"] == "local"),
            "repository_mismatch",
        )?;
        if dev["scope"]["mode"] == "local" {
            let service: Services = decode(dev["scope"]["local_services"].clone())?;
            service.validate()?;
            if b.delivery.is_some() {
                let p = &dev["scope"]["model_permit"];
                require(
                    p["experiment"].is_null()
                        && p["admission_only"] == false
                        && p["origin"] == dev["origin"]
                        && p["workspace"] == dev["workspace"]
                        && p["repo_id"] == dev["repo_id"]
                        && p["order"] == dev["order"]
                        && if dev["origin"] == "live" {
                            b.permits_live(dev)?;
                            true
                        } else {
                            p["provider"] == "synthetic"
                                && p["outbound"] == false
                                && p.get("delivery").is_none()
                        },
                    "ineligible",
                )?;
            }
            require(
                b.source_ref.is_some()
                    && json!(b.source_ref) == dev["scope"]["editor"]["snapshot"]["source_ref"],
                "source_mismatch",
            )?;
            require(
                b.review_proof == service.review_proof && b.verify_proof == service.verify_proof,
                "target_mismatch",
            )?;
        }
        Ok(Route::Hosted(Box::new(b)))
    }
}

#[test]
#[ignore = "temporary keys from CLADE_DELIVERY_VECTOR in a6.test.cjs"]
fn signed_delivery_interop() {
    let v = interop_vector();
    let policy = &v["record"]["permit"]["delivery"];
    let mut dev = json!({"scope":v["scope"],"base":policy["base"]});
    let mut raw = json!({"gateway":"test.invalid","installation":12,"repository_id":42,"owner":"organization","repository":"sample",
        "source_ref":"local-source","author_id":1,"reviewer_id":2,"merge_actor":3,"check_app":4,
        "local_port":0,"checker_port":0,"preview":"isolated-preview","delivery":{"version":2,"release":"isolated-release"},
        "live":{"ci":v["ciKey"],"authority":policy["authority"],"project":policy["project"],"identity":policy["identity"],"reviewer":policy["reviewer"]}});
    for k in [
        "read_key",
        "verify_key",
        "review_key",
        "ci_key",
        "verify_proof",
        "review_proof",
        "ref_key",
        "pr_key",
        "merge_proof",
        "protection",
        "build_policy",
    ] {
        raw[k] = json!(hash(k.as_bytes()));
    }
    for k in [
        "hook",
        "merge_key",
        "post_merge_key",
        "stage_key",
        "stage_proof",
        "promote_key",
        "promote_proof",
        "rollback_key",
        "rollback_proof",
        "build_key",
        "build_proof",
    ] {
        raw["delivery"][k] = json!(hash(k.as_bytes()));
    }
    let b: Binding = decode(raw.clone()).unwrap();
    b.validate(42).unwrap();
    b.permits_live(&dev).unwrap();
    assert!(b.same_domain(&json!("live")));
    let route = Route::Hosted(Box::new(b.clone()));
    let inquiry = Endpoint::connect(&route, &json!("live")).unwrap();
    assert!(inquiry.enable_write().is_err());
    assert!(Endpoint::connect(&route, &json!("fixture")).is_err());
    assert!(!b.same_domain(&json!("fixture")));
    assert!(!b.same_domain(&json!("lab")));
    let legacy = raw.as_object_mut().unwrap();
    legacy.remove("live");
    let legacy: Binding = decode(raw).unwrap();
    assert!(!legacy.same_domain(&json!("live")));
    assert!(legacy.permits_live(&dev).is_err());
    dev["scope"]["model_permit"]["experiment"] = policy.clone();
    assert!(b.permits_live(&dev).is_err());
}
