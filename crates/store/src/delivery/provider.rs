//! GitHub App REST and the separately authenticated build/deployment service.
//! Credentials and provider response bodies never enter audit diagnostics.
use super::{Observation, failure, require};
use crate::{Error, Result, setting};
use clade_engine::{
    RepositoryId,
    delivery::{MergeContract, Operation, Preview, PullFact, Receipt},
    device::oid,
};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;
use std::time::Duration;
use ureq::Agent;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Policy {
    workspace: String,
    owner: String,
    pub repository: RepositoryId,
    pub repository_id: i64,
    installation: i64,
    reviewer: u64,
    check_app: u64,
    merge_bot: u64,
    gateway: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lab_port: Option<u16>,
}

impl Policy {
    pub fn load(ws: &str) -> Result<Self> {
        let policy: Self = serde_json::from_str(&setting("CLADE_DELIVERY_POLICY")?)
            .map_err(|_| Error::Configuration)?;
        let valid = |s: &str| {
            !s.is_empty()
                && s.len() <= 128
                && !s.starts_with('.')
                && !s.ends_with('.')
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        };
        if policy.workspace != ws
            || !valid(&policy.owner)
            || !valid(policy.repository.as_str())
            || policy.repository_id <= 0
            || policy.installation <= 0
            || [policy.reviewer, policy.check_app, policy.merge_bot].contains(&0)
            || policy.reviewer == policy.merge_bot
            || match policy.lab_port {
                Some(port) => {
                    !cfg!(feature = "delivery-lab") || port == 0 || policy.gateway != "lab"
                }
                None => {
                    !valid(&policy.gateway)
                        || !policy.gateway.contains('.')
                        || policy.gateway.contains("..")
                }
            }
        {
            return Err(Error::Configuration);
        }
        Ok(policy)
    }
    pub(super) fn name(&self) -> String {
        format!("{}/{}", self.owner, self.repository.as_str())
    }
    fn matches_repo(&self, repo: &Value) -> bool {
        repo["id"] == self.repository_id && repo["full_name"] == self.name()
    }
    pub fn webhook(&self, signature: &str, bytes: &[u8]) -> Result<(i64, String)> {
        let key = setting(if self.lab_port.is_some() {
            "CLADE_LAB_HOOK"
        } else {
            "CLADE_GITHUB_WEBHOOK_SECRET"
        })?;
        if key.len() < 32 {
            return Err(Error::Configuration);
        }
        let hex = signature
            .strip_prefix("sha256=")
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or(Error::Unauthorized)?;
        let mut tag = [0u8; 32];
        for (i, b) in tag.iter_mut().enumerate() {
            *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|_| Error::Unauthorized)?;
        }
        let mut mac =
            Hmac::<Sha256>::new_from_slice(key.as_bytes()).map_err(|_| Error::Configuration)?;
        mac.update(bytes);
        mac.verify_slice(&tag).map_err(|_| Error::Unauthorized)?;
        let v: Value = serde_json::from_slice(bytes).map_err(|_| failure("invalid_input"))?;
        let pr = &v["pull_request"];
        let n = v["number"]
            .as_i64()
            .filter(|n| *n > 0)
            .ok_or_else(|| failure("invalid_input"))?;
        let head = text(&pr["head"]["sha"])?;
        require(
            self.matches_repo(&v["repository"])
                && v["installation"]["id"] == self.installation
                && pr["number"] == n
                && pr["base"]["ref"] == "main"
                && oid(&head),
            "target_mismatch",
        )?;
        Ok((n, head))
    }
}

fn text(value: &Value) -> Result<String> {
    value
        .as_str()
        .filter(|s| !s.contains('\0') && s.len() <= 1024)
        .map(str::to_owned)
        .ok_or_else(|| failure("provider_response"))
}
fn number(v: &Value) -> Result<u64> {
    v.as_u64().ok_or_else(|| failure("provider_response"))
}
fn list(v: &Value) -> Result<&[Value]> {
    v.as_array()
        .filter(|a| a.len() <= 100)
        .map(Vec::as_slice)
        .ok_or_else(|| failure("provider_response"))
}

pub(super) struct Remote<'a> {
    policy: &'a Policy,
    agent: Agent,
    origin: String,
    token: String,
}
impl<'a> Remote<'a> {
    pub fn new(policy: &'a Policy, github: bool) -> Result<Self> {
        let (base, token, seconds) = if let Some(port) = policy.lab_port {
            (
                format!("http://127.0.0.1:{port}"),
                setting(if github {
                    "CLADE_LAB_GITHUB"
                } else {
                    "CLADE_LAB_GATEWAY"
                })?,
                2,
            )
        } else if github {
            (
                "https://api.github.com".into(),
                setting("CLADE_GITHUB_INSTALLATION_TOKEN")?,
                15,
            )
        } else {
            (
                format!("https://{}", policy.gateway),
                setting("CLADE_DEPLOY_TOKEN")?,
                20,
            )
        };
        let origin = if github {
            format!("{base}/repos/{}", policy.name())
        } else {
            format!("{base}/v1/{}", policy.repository_id)
        };
        let agent = Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .max_idle_connections(0)
            .timeout_global(Some(Duration::from_secs(seconds)))
            .build()
            .into();
        Ok(Self {
            policy,
            agent,
            origin,
            token: format!("Bearer {token}"),
        })
    }
    fn request(&self, path: &str, put: Option<Value>) -> Result<Value> {
        let url = format!("{}{path}", self.origin);
        let mut response = match put {
            Some(body) => self
                .agent
                .put(url)
                .header("Authorization", &self.token)
                .header("User-Agent", "clade-delivery")
                .send_json(body),
            None => self
                .agent
                .get(url)
                .header("Authorization", &self.token)
                .header("User-Agent", "clade-delivery")
                .call(),
        }
        .map_err(|e| {
            failure(if matches!(e, ureq::Error::Timeout(_)) {
                "provider_timeout"
            } else {
                "provider_unavailable"
            })
        })?;
        require(
            response.status().as_u16() == 200 && !response.headers().contains_key("link"),
            "provider_response",
        )?;
        response
            .body_mut()
            .with_config()
            .limit(2 * 1024 * 1024)
            .read_json()
            .map_err(|_| failure("provider_response"))
    }
    fn get(&self, path: &str) -> Result<Value> {
        self.request(path, None)
    }
    fn pull(&self, c: &MergeContract) -> Result<Value> {
        let pr = self.get(&format!("/pulls/{}", c.number))?;
        require(
            self.policy.matches_repo(&pr["base"]["repo"])
                && pr["base"]["ref"] == "main"
                && pr["number"] == c.number,
            "target_mismatch",
        )?;
        require(pr["head"]["sha"] == c.head.as_str(), "head_mismatch")?;
        Ok(pr)
    }
    pub fn main_at(&self, expected: &str) -> Result<()> {
        let branch = self.get("/branches/main")?;
        require(
            branch["name"] == "main"
                && branch["protected"] == true
                && branch["commit"]["sha"] == expected,
            "base_mismatch",
        )
    }
    pub fn verify(&self, c: &MergeContract) -> Result<Value> {
        let path = format!("/pulls/{}", c.number);
        let files = self.get(&format!("{path}/files?per_page=100"))?;
        require(
            list(&files)?.len() == 1
                && files[0]["filename"] == c.path
                && matches!(files[0]["status"].as_str(), Some("modified" | "added")),
            "path_binding_mismatch",
        )?;
        let reviews = self.get(&format!("{path}/reviews?per_page=100"))?;
        // Fail closed on outstanding change requests, dismissed or superseded votes.
        let reviews = list(&reviews)?;
        // GitHub lists reviews chronologically. A comment does not retract
        // the actor's vote; a new decisive review supersedes the old one.
        let mut votes = std::collections::BTreeMap::new();
        for r in reviews {
            if r["state"] == "COMMENTED" {
                continue;
            }
            require(
                matches!(
                    r["state"].as_str(),
                    Some("APPROVED" | "DISMISSED" | "CHANGES_REQUESTED")
                ),
                "missing_review",
            )?;
            votes.insert(number(&r["user"]["id"])?, r);
        }
        require(
            !votes.values().any(|r| r["state"] == "CHANGES_REQUESTED"),
            "missing_review",
        )?;
        let reviewer = self.policy.reviewer;
        let review = votes
            .get(&reviewer)
            .ok_or_else(|| failure("missing_review"))?;
        let checks = self.get(&format!(
            "/commits/{}/check-runs?filter=latest&per_page=100",
            c.head.as_str()
        ))?;
        let runs = list(&checks["check_runs"])?;
        require(
            number(&checks["total_count"])? == runs.len() as u64,
            "missing_evidence",
        )?;
        let mut matching = runs.iter().filter(|r| r["name"] == "clade/verify-v1");
        let check = matching.next().ok_or_else(|| failure("missing_evidence"))?;
        require(matching.next().is_none(), "missing_evidence")?;
        let protection = self.get("/branches/main/protection/required_status_checks")?;
        require(
            protection["strict"] == true
                && list(&protection["checks"])?.iter().any(|r| {
                    r["context"] == "clade/verify-v1" && r["app_id"] == self.policy.check_app
                }),
            "unprotected_branch",
        )?;
        self.main_at(c.base.as_str())?;
        let pr = self.pull(c)?;
        require(
            pr["state"] == "open"
                && pr["merged"] == false
                && pr["draft"] == false
                && pr["mergeable"] == true
                && pr["mergeable_state"] == "clean"
                && pr["changed_files"] == 1,
            "not_mergeable",
        )?;
        require(number(&pr["user"]["id"])? != reviewer, "missing_review")?;
        let fact = PullFact {
            number: c.number,
            base: text(&pr["base"]["sha"])?,
            head: text(&pr["head"]["sha"])?,
            reviewer,
            review_head: text(&review["commit_id"])?,
            approved: review["state"] == "APPROVED",
            review_base: review["body"]
                .as_str()
                .and_then(|s| s.strip_prefix("Clade-Base: "))
                .unwrap_or_default()
                .into(),
            check_app: number(&check["app"]["id"])?,
            check_head: text(&check["head_sha"])?,
            external_id: text(&check["external_id"])?,
            success: check["status"] == "completed" && check["conclusion"] == "success",
        };
        c.validate_pull(&fact, reviewer, self.policy.check_app)
            .map_err(failure)?;
        Ok(
            json!({"fact":fact,"review_id":number(&review["id"])?,"check_run_id":number(&check["id"])?}),
        )
    }
    pub fn merge(&self, c: &MergeContract, id: &str) -> Result<String> {
        let v = self.request(
            &format!("/pulls/{}/merge", c.number),
            Some(json!({"sha":c.head,"merge_method":"merge","commit_message":format!("Clade-Intent: {id}")})),
        )?;
        require(v["merged"] == true, "outcome_unknown")?;
        text(&v["sha"])
    }
    pub fn confirm(&self, c: &MergeContract, id: &str) -> Result<String> {
        let pr = self.pull(c)?;
        require(
            pr["merged"] == true && pr["state"] == "closed",
            "outcome_unknown",
        )?;
        let sha = text(&pr["merge_commit_sha"])?;
        require(
            oid(&sha)
                && sha.len() == c.head.as_str().len()
                && pr["merged_by"]["id"] == self.policy.merge_bot,
            "target_mismatch",
        )?;
        let commit = self.get(&format!("/commits/{sha}"))?;
        require(
            commit["sha"] == sha
                && list(&commit["parents"])?.len() == 2
                && commit["parents"][0]["sha"] == c.base.as_str()
                && commit["parents"][1]["sha"] == c.head.as_str()
                && commit["commit"]["message"]
                    .as_str()
                    .and_then(|m| m.trim_end().lines().last())
                    == Some(format!("Clade-Intent: {id}").as_str()),
            "target_mismatch",
        )?;
        Ok(sha)
    }
    pub fn preview(&self, commit: &str) -> Result<Preview> {
        serde_json::from_value(self.get(&format!("/builds/{commit}"))?)
            .map_err(|_| failure("invalid_build"))
    }
    pub fn deploy(&self, operation: &Operation, send: bool) -> Result<Observation> {
        let path = format!("/operations/{}", operation.intent.as_str());
        let value = self.request(&path, send.then(|| json!(operation)))?;
        // A 404/409 is not proof of non-execution. Only accept a durable,
        // provider-fenced rejection on an authenticated read of this exact ID.
        if !send && value == json!({"not_applied":operation,"reason":"precondition_failed"}) {
            return Ok(Observation::NotApplied);
        }
        serde_json::from_value::<Receipt>(value)
            .map(|r| Observation::Deployment(Box::new(r)))
            .map_err(|_| failure("provider_response"))
    }
}
