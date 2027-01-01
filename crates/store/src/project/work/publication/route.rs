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
impl Context<'_, '_> {
    pub(super) fn route(&mut self, dev: &Value, outbound: bool) -> Result<Route> {
        if dev["scope"]["mode"] == "local" && !outbound {
            let service: Services = decode(dev["scope"]["local_services"].clone())?;
            service.validate()?;
            return Ok(Route::Local(service));
        }
        let b = self.publication_binding(&decode(dev["repo_id"].clone())?)?;
        require(
            dev["repository"] == b.repository.as_str(),
            "repository_mismatch",
        )?;
        if dev["scope"]["mode"] == "local" {
            let service: Services = decode(dev["scope"]["local_services"].clone())?;
            require(
                b.source_ref.is_some()
                    && json!(b.source_ref) == dev["scope"]["editor"]["snapshot"]["source_ref"],
                "source_mismatch",
            )?;
            require(
                dev["origin"] != "live"
                    && b.review_proof == service.review_proof
                    && b.verify_proof == service.verify_proof
                    && ((dev["origin"] == "fixture" && b.local_port != 0)
                        || (dev["origin"] == "lab" && b.local_port == 0)),
                "target_mismatch",
            )?;
        }
        Ok(Route::Hosted(Box::new(b)))
    }
}
