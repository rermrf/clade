//! Canonical bytes only for new contracts. Never re-hash a legacy signed value.
use super::Validation;
use crate::{DocumentRef, EventId, RepositoryId, WorkspaceId, delivery::sha256};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fmt::Write;

pub const SAFE_INTEGER: u64 = (1 << 53) - 1;

fn quoted(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\0'..='\u{1f}' => write!(out, "\\u{:04x}", c as u32).expect("string write"),
            _ => out.push(c),
        }
    }
    out.push('"');
}
fn encode(value: &Value, out: &mut String) -> Validation {
    match value {
        Value::Null => return Err("unexpected_null"),
        Value::Bool(x) => out.push_str(if *x { "true" } else { "false" }),
        Value::Number(x) => {
            let n = x
                .as_i64()
                .filter(|v| v.unsigned_abs() <= SAFE_INTEGER)
                .ok_or("invalid_integer")?;
            out.push_str(&n.to_string());
        }
        Value::String(s) => quoted(s, out),
        Value::Object(m) => {
            let mut keys: Vec<_> = m.keys().collect();
            keys.sort_unstable();
            out.push('{');
            for (i, key) in keys.iter().enumerate() {
                if i != 0 {
                    out.push(',')
                }
                quoted(key, out);
                out.push(':');
                encode(&m[*key], out)?;
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i != 0 {
                    out.push(',')
                }
                encode(item, out)?;
            }
            out.push(']');
        }
    }
    Ok(())
}

/// Canonicalize a typed, already decoded value. Sets must be checked by their
/// schema first. Do not use this to accept unvalidated raw JSON.
pub fn canonical<T: Serialize>(kind: &str, value: &T) -> Validation<Vec<u8>> {
    canonical_version(kind, value, 1)
}

pub fn canonical_version<T: Serialize>(kind: &str, value: &T, version: u8) -> Validation<Vec<u8>> {
    if !matches!(version, 1 | 2) {
        return Err("unsupported_version");
    }
    if kind.is_empty() || !kind.bytes().all(|c| c.is_ascii_lowercase() || c == b'_') {
        return Err("invalid_domain");
    }
    let mut s = format!("clade/{kind}/v{version}\n");
    encode(
        &serde_json::to_value(value).map_err(|_| "invalid_record")?,
        &mut s,
    )?;
    Ok(s.into_bytes())
}

pub fn digest<T: Serialize>(kind: &str, value: &T) -> Validation<String> {
    digest_version(kind, value, 1)
}
pub fn digest_version<T: Serialize>(kind: &str, value: &T, version: u8) -> Validation<String> {
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(canonical_version(kind, value, version)?) {
        write!(hex, "{byte:02x}").expect("string write");
    }
    Ok(hex)
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Registry,
    Profile,
    Acceptance,
    Evidence,
}
impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Registry => "registry",
            Self::Profile => "profile",
            Self::Acceptance => "acceptance",
            Self::Evidence => "evidence",
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Fixture,
    Lab,
    Live,
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    pub kind: Kind,
    pub schema: u8,
    pub workspace: WorkspaceId,
    pub repo_id: RepositoryId,
    pub id: EventId,
    pub rev: u64,
    pub digest: String,
}
impl Reference {
    pub fn check(&self, kind: Kind, ws: &WorkspaceId, repo: &RepositoryId) -> Validation {
        if self.kind != kind
            || !(self.schema == 1 || (kind == Kind::Evidence && self.schema == 2))
            || self.workspace != *ws
            || self.repo_id != *repo
            || !(1..=SAFE_INTEGER).contains(&self.rev)
            || !sha256(&self.digest)
        {
            return Err("invalid_reference");
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(remote = "Self", deny_unknown_fields)]
pub struct Record<T> {
    pub kind: Kind,
    pub schema: u8,
    pub workspace: WorkspaceId,
    pub repo_id: RepositoryId,
    pub id: EventId,
    pub rev: u64,
    pub origin: Origin,
    pub body: T,
}
// Apply the same strict round trip to the envelope as to the payload. Do
// not change any legacy decoder or accept serde's positional representation.
impl<T: Serialize> Serialize for Record<T> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        Self::serialize(self, s)
    }
}
impl<'de, T: serde::de::DeserializeOwned + Serialize> Deserialize<'de> for Record<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error as _;
        let raw = Box::<serde_json::value::RawValue>::deserialize(d)?;
        let invalid = || D::Error::custom("invalid_record");
        if raw.get().len() > 1024 * 1024 {
            return Err(invalid());
        }
        let mut parser = serde_json::Deserializer::from_str(raw.get());
        let record = Self::deserialize(&mut parser).map_err(|_| invalid())?;
        let shape: Value = serde_json::from_str(raw.get()).map_err(|_| invalid())?;
        if serde_json::to_value(&record).map_err(|_| invalid())? != shape {
            return Err(invalid());
        }
        Ok(record)
    }
}
impl<T: Serialize> Record<T> {
    pub fn reference(&self) -> Validation<Reference> {
        let r = Reference {
            kind: self.kind,
            schema: self.schema,
            workspace: self.workspace.clone(),
            repo_id: self.repo_id.clone(),
            id: self.id.clone(),
            rev: self.rev,
            digest: digest_version(self.kind.name(), self, self.schema)?,
        };
        r.check(self.kind, &self.workspace, &self.repo_id)?;
        Ok(r)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DocumentRevision {
    pub doc: DocumentRef,
    pub content_digest: String,
    pub generation: u64,
}
