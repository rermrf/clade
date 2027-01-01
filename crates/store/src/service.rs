//! Consumer-side v2 protocol. The local contract harness can never acquire a
//! production route. Live senders and product storage belong to M5.5.7.
use clade_engine::project::{Origin, candidate::hash, service::*};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
};
type Result<T = ()> = std::result::Result<T, &'static str>;
pub mod gateway;
pub mod local;
pub mod meter;

/// A bounded append-only transaction store for a disposable service pair.
/// Independent high-water witness stays outside a restored ledger copy.
/// Either a torn append or a lagging restore makes the book check-only.
/// No request, model, or candidate can pick a file name.
pub struct Journal {
    data: PathBuf,
    witness: PathBuf,
    root: String,
}
impl Journal {
    pub fn create(data: &Path, witness: &Path) -> Result<Self> {
        std::fs::create_dir(data).map_err(|_| "journal_exists")?;
        let mut f = File::create_new(witness).map_err(|_| "witness_exists")?;
        f.write_all(digest("journal_root", &uuid::Uuid::new_v4().to_string())?.as_bytes())
            .and_then(|_| f.sync_all())
            .map_err(|_| "witness_error")?;
        Self::open(data, witness)
    }
    pub fn open(data: &Path, witness: &Path) -> Result<Self> {
        ensure(data.is_dir() && witness.is_file(), "missing_history")?;
        let mut root = [0u8; 64];
        File::open(witness)
            .and_then(|mut f| f.read_exact(&mut root))
            .map_err(|_| "history_gap")?;
        let root = std::str::from_utf8(&root)
            .map_err(|_| "history_gap")?
            .to_owned();
        ensure(hashes([&root]), "history_gap")?;
        Ok(Self {
            root,
            data: data.into(),
            witness: witness.into(),
        })
    }
    pub fn root(&self) -> &str {
        &self.root
    }
    fn transact<T: Default + Serialize + DeserializeOwned, R>(
        &self,
        change: impl FnOnce(&mut T) -> Result<R>,
    ) -> Result<R> {
        let mut lock = File::options()
            .read(true)
            .write(true)
            .open(&self.witness)
            .map_err(|_| "missing_history")?;
        lock.try_lock().map_err(|_| "busy")?;
        let mut water = Vec::new();
        (&mut lock)
            .take(4096 * 64 + 1)
            .read_to_end(&mut water)
            .map_err(|_| "missing_history")?;
        ensure(water.starts_with(self.root.as_bytes()), "history_gap")?;
        ensure(
            water.len() >= 64 && water.len() % 64 == 0 && water.len() <= 64 * 4096,
            "history_gap",
        )?;
        let n = water.len() / 64 - 1;
        let next = self.data.join(n.to_string());
        ensure(!next.exists(), "history_gap")?;
        let mut state = if n == 0 {
            T::default()
        } else {
            let mut bytes = vec![];
            File::open(self.data.join((n - 1).to_string()))
                .and_then(|f| f.take(4194305).read_to_end(&mut bytes))
                .map_err(|_| "history_gap")?;
            ensure(bytes.len() <= 4194304, "history_gap")?;
            ensure(hash(&bytes).as_bytes() == &water[64 * n..], "history_gap")?;
            serde_json::from_slice(&bytes).map_err(|_| "history_gap")?
        };
        let before = serde_json::to_vec(&state).map_err(|_| "journal_error")?;
        let result = change(&mut state)?;
        let bytes = serde_json::to_vec(&state).map_err(|_| "journal_error")?;
        if before != bytes {
            ensure(n < 4095 && bytes.len() <= 4194304, "journal_full")?;
            let mut f = File::create_new(next).map_err(|_| "history_gap")?;
            f.write_all(&bytes)
                .and_then(|_| f.sync_all())
                .map_err(|_| "journal_error")?;
            lock.write_all(hash(&bytes).as_bytes())
                .and_then(|_| lock.sync_all())
                .map_err(|_| "witness_error")?;
        }
        Ok(result)
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Dispatches {
    entries: BTreeMap<String, Attempt>,
    hooks: BTreeMap<String, String>,
}
#[derive(Serialize, Deserialize)]
struct Attempt {
    check: Check,
    sent: u64,
    observations: Vec<Signed<Receipt>>,
    frozen: bool,
}
/// A route is provided out of band. No network address or bearer material
/// comes from the wire. Check is signed by a separate read-only principal.
pub trait Transport {
    fn send(&self, wire: &[u8]) -> Result<Vec<u8>>;
    fn check(&self, wire: &[u8]) -> Result<Vec<u8>>;
}
pub struct Client<'a> {
    pub journal: &'a Journal,
    pub binding: &'a ServiceBinding,
    pub controller: &'a Key,
    pub reader: &'a Key,
}
impl Client<'_> {
    /// Closure re-reads authorization/fence and the clock under the marker lock.
    /// A replay can only return existing facts. Independent checks use reconcile.
    pub fn issue(
        &self,
        r: &Request,
        issuer: &Key,
        route: &impl Transport,
        current: impl FnOnce() -> Result<u64>,
    ) -> Result<Signed<Receipt>> {
        let b = self.binding;
        ensure(
            b.origin != Origin::Live && !matches!(r.action, Target::Inference(_)),
            "unsupported_capability",
        )?;
        ensure(
            b.reference()? == r.service_binding_ref
                && issuer.fingerprint() == b.role(r.action.actor())?.fingerprint,
            "wrong_service",
        )?;
        let msg = encode(&self.controller.sign(b, Role::Controller, r)?)?;
        let check = r.lookup()?;
        let cached = self.journal.transact(|d: &mut Dispatches| {
            if let Some(a) = d.entries.get(&r.intent) {
                ensure(a.check == check && !a.frozen, "conflict")?;
                return a
                    .observations
                    .last()
                    .cloned()
                    .map(Some)
                    .ok_or("possibly_sent");
            }
            let now = current()?;
            r.check(b, now)?;
            d.entries.insert(
                r.intent.clone(),
                Attempt {
                    check,
                    sent: now,
                    observations: vec![],
                    frozen: false,
                },
            );
            Ok(None)
        })?;
        if let Some(f) = cached {
            return Ok(f);
        }
        let reply = route.send(&msg).map_err(|_| "possibly_sent")?;
        self.accept(r, issuer, &reply)
    }
    pub fn reconcile(
        &self,
        r: &Request,
        issuer: &Key,
        route: &impl Transport,
    ) -> Result<Signed<Receipt>> {
        let check = r.lookup()?;
        ensure(
            self.binding.origin != Origin::Live && check.binding_ref == self.binding.reference()?,
            "unsupported_capability",
        )?;
        self.journal.transact(|d: &mut Dispatches| {
            ensure(
                d.entries.get(&r.intent).is_some_and(|a| a.check == check),
                "not_pending",
            )
        })?;
        let reply = route
            .check(&encode(&self.reader.sign(
                self.binding,
                Role::Read,
                check,
            )?)?)
            .map_err(|_| "possibly_sent")?;
        self.accept(r, issuer, &reply)
    }
    /// A separately retained, controller-signed dispatch is a recovery key,
    /// never authority to send, insert a missing marker, or release a hold.
    pub fn investigate(
        &self,
        original: &Signed<Request>,
        issuer: &Key,
        route: &impl Transport,
    ) -> Result<Signed<Receipt>> {
        let b = self.binding;
        ensure(b.origin != Origin::Live, "unsupported_capability")?;
        original.authenticate(b, Role::Controller, self.controller)?;
        let r = &original.body;
        r.check(b, r.not_before)?;
        let query = self.reader.sign(b, Role::Read, r.lookup()?)?;
        let f: Signed<Receipt> = decode(&route.check(&encode(&query)?)?)?;
        f.verify(b, issuer, r, r.not_before, clock()?)?;
        Ok(f)
    }
    fn accept(&self, r: &Request, issuer: &Key, reply: &[u8]) -> Result<Signed<Receipt>> {
        let receipt: Signed<Receipt> = decode(reply)?;
        self.journal.transact(|d: &mut Dispatches| {
            let a = d.entries.get_mut(&r.intent).ok_or("not_pending")?;
            receipt.verify(self.binding, issuer, r, a.sent, clock()?)?;
            if a.observations.contains(&receipt) {
                return Ok(if a.frozen {
                    Err("conflict")
                } else {
                    Ok(receipt)
                });
            }
            if let Some(last) = a.observations.last()
                && !matches!(last.body.result, Outcome::Pending)
                && last.body.result != receipt.body.result
            {
                a.frozen = true
            }
            a.frozen |= matches!(receipt.body.result, Outcome::Conflict);
            ensure(a.observations.len() < 64, "observation_limit")?;
            a.observations.push(receipt.clone());
            Ok(if a.frozen {
                Err("conflict")
            } else {
                Ok(receipt)
            })
        })?
    }
}
pub fn clock() -> Result<u64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| "clock")?
        .as_millis()
        .try_into()
        .map_err(|_| "clock")
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hint {
    pub installation: u64,
    pub repository_id: i64,
    pub number: i64,
    pub head: clade_engine::project::GitOid,
}
impl Client<'_> {
    pub fn notification(
        &self,
        delivery: &str,
        raw: &[u8],
        signature: &str,
        key: &Key,
        p: &hosted::Proposal,
    ) -> Result<bool> {
        let b = self.binding;
        ensure(
            b.origin != Origin::Live
                && b.role(Role::Hook)?.fingerprint == key.fingerprint()
                && raw.len() <= 65536,
            "denied",
        )?;
        key.verify_hook(raw, signature)?;
        let id = uuid::Uuid::parse_str(delivery)
            .map_err(|_| "invalid_delivery")?
            .to_string();
        let h: Hint = decode(raw)?;
        p.validate(b)?;
        ensure(
            h.installation == p.mapping.installation
                && h.repository_id == p.mapping.repository_id
                && h.number == p.number
                && h.head == p.local.head,
            "target_mismatch",
        )?;
        self.journal.transact(|d: &mut Dispatches| {
            if let Some(old) = d.hooks.get(&id) {
                ensure(*old == hash(raw), "conflict")?;
                return Ok(false);
            }
            d.hooks.insert(id, hash(raw));
            Ok(true)
        })
    }
}
