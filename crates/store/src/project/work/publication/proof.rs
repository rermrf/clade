//! Authenticated replies from the protected checker and the independent
//! read-only reviewer. The checked process has neither signing key.
use super::*;
use clade_engine::project::{
    EvidenceSet, GitMaterial, Issuer, Verification, Verifier, candidate::hex, canonical,
};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use std::num::NonZeroU64;

pub(super) struct Attestation<'a> {
    pub(super) statement: String,
    pub(super) id: EventId,
    pub(super) logs: &'a Value,
    pub(super) processor_log: Option<(String, String)>,
}
impl Verifier for Attestation<'_> {
    fn authentic(&self, _: &Issuer, id: &EventId, digest: &str) -> bool {
        self.id == *id && self.statement == digest
    }
    fn log_matches(&self, id: &EventId, sha: &str) -> bool {
        if let Some((key, sha256)) = &self.processor_log
            && key == id.as_str()
        {
            return sha256 == sha;
        }
        self.logs[id.as_str()]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s.len() <= 4096 && hash(s.as_bytes()) == sha)
    }
}
pub(super) fn verify_independent(public: &str, proof: &Value, ci: bool) -> Result<()> {
    use ring::signature::{ED25519, UnparsedPublicKey};
    let mut payload = proof.clone();
    let signed = payload
        .as_object_mut()
        .and_then(|p| p.remove("signature"))
        .ok_or_else(|| invalid("missing_signature"))?;
    let bytes = |s: &str, n: usize| -> Result<Vec<u8>> {
        require(s.len() == 2 * n && s.is_ascii(), "invalid_signature")?;
        (0..n)
            .map(|i| {
                u8::from_str_radix(&s[2 * i..2 * i + 2], 16)
                    .map_err(|_| invalid("invalid_signature"))
            })
            .collect()
    };
    let domain = if ci {
        "delivery_ci"
    } else {
        "delivery_verification"
    };
    UnparsedPublicKey::new(&ED25519, bytes(public, 32)?)
        .verify(
            &canonical(domain, &payload).map_err(invalid)?,
            &bytes(text(&signed)?, 64)?,
        )
        .map_err(|_| invalid("invalid_signature"))
}

impl Material {
    pub(in crate::project::work) fn git_materials(&self, h: &Value) -> Result<Vec<GitMaterial>> {
        let body = &self.record["body"];
        let entries = vec![
            GitMaterial {
                role: "base".into(),
                object_kind: "commit".into(),
                oid: decode(body["subject"]["base"].clone())?,
                raw_sha256: hash(self.base.commit.as_bytes()),
            },
            GitMaterial {
                role: "head".into(),
                object_kind: "commit".into(),
                oid: decode(h["head"].clone())?,
                raw_sha256: hash(text(&h["commit"])?.as_bytes()),
            },
            GitMaterial {
                role: "tree".into(),
                object_kind: "tree".into(),
                oid: decode(body["candidate_tree"].clone())?,
                raw_sha256: self.target_sha256()?,
            },
        ];
        Ok(entries)
    }
}
impl State {
    pub(super) fn inputs(&self, op: Op) -> Result<Inputs> {
        let h = self.commit()?;
        let review = self.fact(Op::Review)?;
        let is_ci = op == Op::Ci;
        let subject_facts = if is_ci {
            sum("proposal", self.proposal()?)?
        } else {
            sum(
                "candidate_facts",
                &json!({"commit":h,"review":review,"context":self.change["body"]["consumed_context_ref"]}),
            )?
        };
        let mut materials = vec![
            self.reference.clone(),
            text(&h["diff"])?.to_owned(),
            sum("review", review)?,
        ];
        let git_materials = if self.change["schema"] == 2 {
            let entries = self.material.git_materials(h)?;
            for m in &entries {
                materials.push(m.digest().map_err(invalid)?);
            }
            Some(entries)
        } else {
            materials.push(text(&h["head"]["value"])?.to_owned());
            materials.push(text(&h["tree"]["value"])?.to_owned());
            None
        };
        materials.sort();
        materials.dedup();
        let previous_evidence = if is_ci {
            vec![sum("publication_receipt", self.fact(Op::Verify)?)?]
        } else {
            vec![]
        };
        Ok(Inputs {
            subject: self.subject()?,
            stage: if is_ci { Stage::Pr } else { Stage::Candidate },
            change_ref: self.reference.clone(),
            subject_facts,
            environment: None,
            invocation_id: self.id(op)?.try_into().map_err(invalid)?,
            attempt: NonZeroU64::MIN,
            git_materials,
            materials,
            previous_evidence,
        })
    }
    pub(super) fn authenticate(
        policy: &Route,
        op: Op,
        request: &Value,
        reply: &Value,
    ) -> Result<Vec<u8>> {
        let key = if op == Op::Review {
            "REVIEW_PROOF"
        } else {
            "VERIFY_PROOF"
        };
        let expected = if op == Op::Review {
            policy.credential("REVIEW_PROOF")?
        } else {
            policy.credential("VERIFY_PROOF")?
        };
        let secret = provider::credential(key, expected)?;
        let proof = &reply["body"];
        let mut mac =
            Hmac::<Sha256>::new_from_slice(secret.as_bytes()).map_err(|_| Error::Configuration)?;
        mac.update(&canonical("proof", proof).map_err(invalid)?);
        let tag = text(&reply["mac"])?;
        require(sha256(tag), "invalid_attestation")?;
        let raw = (0..64)
            .step_by(2)
            .map(|i| {
                u8::from_str_radix(&tag[i..i + 2], 16).map_err(|_| invalid("invalid_attestation"))
            })
            .collect::<Result<Vec<_>>>()?;
        mac.verify_slice(&raw)
            .map_err(|_| invalid("invalid_attestation"))?;
        require(
            proof["request_digest"] == sum("publication_request", request)?
                && proof["head"] == request["head"]
                && proof["intent"] == request["intent"],
            "target_mismatch",
        )?;
        Ok(raw)
    }
    pub(super) fn proof(&self, op: Op, request: &Value, reply: Value, now: u64) -> Result<Value> {
        let raw = Self::authenticate(&self.binding, op, request, &reply)?;
        let proof = &reply["body"];
        if op == Op::Review {
            let principal = &request["service"]["principal"];
            require(
                principal != &self.dev["author"]
                    && principal != &self.change["body"]["device"]
                    && proof["principal"] == *principal
                    && proof["session"] == request["intent"],
                "not_independent",
            )?;
            let observations = proof["observations"]
                .as_array()
                .ok_or_else(|| invalid("missing_review"))?;
            let entries = self.change["body"]["entries"]
                .as_array()
                .ok_or(Error::CorruptData)?;
            require(observations.len() == entries.len(), "missing_review")?;
            let mut blocking = false;
            for (review, file) in observations.iter().zip(entries) {
                require(
                    review["path"] == file["path"]
                        && review["sha256"] == file["after"]["sha256"]
                        && review["offset"]
                            .as_u64()
                            .is_some_and(|i| Some(i) < file["after"]["bytes"].as_u64())
                        && matches!(review["decision"].as_str(), Some("clear" | "blocked"))
                        && proof["logs"][text(&review["path"])?]
                            .as_str()
                            .is_some_and(|log| {
                                !log.is_empty()
                                    && log.len() <= 4096
                                    && review["log_sha256"] == hash(log.as_bytes())
                            }),
                    "missing_review",
                )?;
                blocking |= review["decision"] == "blocked";
            }
            let model = clade_engine::device::context::agent::v2::experiment::binding(
                &self.dev["scope"]["model_permit"],
            );
            if model["source"] == "real" {
                use ring::signature::{ED25519, UnparsedPublicKey};
                let raw = |v: &Value, n: usize| -> Result<Vec<u8>> {
                    let s = text(v)?;
                    require(s.is_ascii() && s.len() == n * 2, "missing_review")?;
                    (0..n)
                        .map(|i| {
                            u8::from_str_radix(&s[2 * i..2 * i + 2], 16)
                                .map_err(|_| invalid("missing_review"))
                        })
                        .collect()
                };
                let public = raw(&model["reviewer"], 32)?;
                let sig = raw(&proof["review_signature"], 64)?;
                let files=observations.iter().map(|o|json!({"path":o["path"],"sha256":o["sha256"],
                    "offset":o["offset"],"decision":o["decision"],"note":proof["logs"][o["path"].as_str().unwrap_or_default()]})).collect::<Vec<_>>();
                let signed = json!({"request_digest":proof["request_digest"],"session":proof["session"],"principal":principal,"head":proof["head"],"files":files});
                UnparsedPublicKey::new(&ED25519, public)
                    .verify(
                        &canonical(
                            if model["purpose"] == "delivery" {
                                "delivery_review"
                            } else {
                                "experiment_review"
                            },
                            &signed,
                        )
                        .map_err(invalid)?,
                        &sig,
                    )
                    .map_err(|_| invalid("missing_review"))?;
            }
            return Ok(
                json!({"blocking":blocking,"reviewer":principal,"session":proof["session"],"observations":observations,"proof":sum("review_proof",&reply)?}),
            );
        }
        if let Some(x) = self.dev["scope"]["model_permit"].get("delivery") {
            let public = if op == Op::Ci {
                &self
                    .binding
                    .hosted()?
                    .live
                    .as_ref()
                    .ok_or_else(|| invalid("ineligible"))?
                    .ci
            } else {
                text(&x["authority"]["verifier"])?
            };
            verify_independent(public, proof, op == Op::Ci)?;
        }
        if op == Op::Verify && self.reg.body.inspection_package.is_some() {
            require(
                proof["inspection"] == request["inspection"],
                "invalid_inspection",
            )?;
        }
        inspection::check(
            &self.reg,
            request,
            &proof["inspection"],
            if op == Op::Ci { "pr" } else { "candidate" },
        )?;
        let evidence: Record<EvidenceSet> = decode(proof["evidence"].clone())?;
        let inputs = self.inputs(op)?;
        let processor_log = if let Some(suite) = &self.profile.body.selected.toolchain.processors {
            use clade_engine::project::processor::{CheckGrant, Observation};
            let grant: CheckGrant = decode(request["verification_grant"].clone())?;
            if let Some(digest) = &grant.black_box {
                require(
                    proof["black_box"] == *digest
                        && self.dev["scope"]["model_permit"]["experiment"]["suite"] == *digest,
                    "wrong_check_suite",
                )?;
            }
            let observed: Observation =
                decode(proof["observation"].clone()).map_err(|_| invalid("missing_observation"))?;
            let log = proof["processor_log_hex"]
                .as_str()
                .ok_or_else(|| invalid("invalid_provenance"))?;
            require(
                !log.is_empty()
                    && log.len() <= 2 * (suite.limits.log_bytes + 4170)
                    && log.len().is_multiple_of(2)
                    && log
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
                "invalid_provenance",
            )?;
            let raw = (0..log.len())
                .step_by(2)
                .map(|i| {
                    u8::from_str_radix(&log[i..i + 2], 16)
                        .map_err(|_| invalid("invalid_provenance"))
                })
                .collect::<Result<Vec<_>>>()?;
            if grant.black_box.is_some() {
                require(
                    clade_engine::device::context::agent::v2::experiment::suite_ran(&raw, true),
                    "black_box_missing",
                )?;
            }
            clade_engine::project::processor::LogHeader::validate(
                &raw,
                &observed,
                suite.limits.log_bytes,
            )
            .map_err(invalid)?;
            let statement = &evidence.body.statement;
            require(
                observed.verifies(&grant, suite)
                    && observed.log_sha256 == hash(&raw)
                    && observed.started >= statement.started_ms
                    && observed.ended <= statement.finished_ms
                    && statement.results.iter().any(|r| {
                        r.check_ref == suite.test.component()
                            && r.exit == observed.exit
                            && r.log_ref.as_str() == observed.log_ref
                            && r.log_sha256 == observed.log_sha256
                    }),
                "invalid_observation",
            )?;
            Some((observed.log_ref, observed.log_sha256))
        } else {
            None
        };
        let attestation = Attestation {
            processor_log,
            statement: text(&proof["statement"])?.into(),
            id: decode(proof["attestation"].clone())?,
            logs: &proof["logs"],
        };
        let statement = &evidence.body.statement;
        require(
            statement.started_ms >= decode(request["started_ms"].clone())?,
            "evidence_expired",
        )?;
        let excluded = vec![
            decode(self.dev["author"].clone())?,
            decode(self.change["body"]["device"].clone())?,
            decode(self.fact(Op::Review)?["reviewer"].clone())?,
        ];
        Verification {
            registry: &self.reg,
            profile: &self.profile,
            spec: &self.spec,
            expected: &inputs,
            excluded_principals: &excluded,
            now_ms: now,
            deadline_ms: decode(request["expires_ms"].clone())?,
        }
        .verify(&evidence, &attestation)
        .map_err(invalid)?;
        let mut result = json!({"record":evidence,"proof":sum("evidence_proof",&reply)?,"valid_until_ms":statement.valid_until_ms,"signature":hex(&raw)});
        if op == Op::Ci {
            require(
                proof["check_id"].as_u64().is_some_and(|n| n > 0)
                    && proof["app"] == self.binding.hosted()?.check_app,
                "untrusted_check",
            )?;
            result["check_id"] = proof["check_id"].clone();
        }
        Ok(result)
    }
}

#[test]
#[ignore = "temporary keys from CLADE_DELIVERY_VECTOR in a6.test.cjs"]
fn signed_delivery_interop() {
    let v = interop_vector();
    let verify = text(&v["record"]["permit"]["delivery"]["authority"]["verifier"]).unwrap();
    let ci = text(&v["ciKey"]).unwrap();
    verify_independent(verify, &v["evidence"], false).unwrap();
    verify_independent(ci, &v["ci"], true).unwrap();
    assert!(verify_independent(verify, &v["ci"], true).is_err());
    assert!(verify_independent(ci, &v["ci"], false).is_err());
    let mut altered = v["evidence"].clone();
    altered["statement"] = json!("tampered");
    assert!(verify_independent(verify, &altered, false).is_err());
}
