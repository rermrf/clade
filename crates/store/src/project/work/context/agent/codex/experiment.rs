//! The device has neither approval key nor gateway receipt key.
use super::*;
use clade_engine::project::service::inference::Usage as ProviderUsage;
use ring::signature::{ED25519, UnparsedPublicKey};

fn read(name: &str, limit: u64) -> Result<Vec<u8>> {
    let path = std::path::PathBuf::from(
        std::env::var_os("CLADE_MODEL_PERMITS").ok_or(Error::Configuration)?,
    )
    .join(name);
    let deny = |_| invalid("model_capability_denied");
    let meta = path.symlink_metadata().map_err(deny)?;
    ensure(
        meta.is_file() && meta.len() <= limit,
        "model_capability_denied",
    )?;
    std::fs::read(path).map_err(deny)
}
fn unhex(s: &str, n: usize) -> Result<Vec<u8>> {
    ensure(s.is_ascii() && s.len() == 2 * n, "model_capability_denied")?;
    (0..n)
        .map(|i| {
            u8::from_str_radix(&s[2 * i..2 * i + 2], 16)
                .map_err(|_| invalid("model_capability_denied"))
        })
        .collect()
}
pub(super) fn approvals(record: &Value, mut expected: Value, id: &str) -> Result<bool> {
    let dev = key(&expected["development"])?;
    let digest = key(&expected["scope_digest"])?;
    ensure(
        sha256(id) && sha256(dev) && sha256(digest),
        "model_capability_denied",
    )?;
    let x = v2::experiment::binding(&expected["permit"]);
    let delivery = expected["permit"].get("delivery").is_some();
    let domain = if delivery { "delivery" } else { "a6" };
    let active = if delivery {
        format!("active-{id}.json")
    } else {
        "active.json".into()
    };
    let status: Value = serde_json::from_slice(&read(&active, 1024)?)
        .map_err(|_| invalid("model_capability_denied"))?;
    ensure(
        status == json!({"policy":id,"generation":x["generation"],"suite":x["suite"]})
            && (delivery || hash(&read("black-box.rs", 16384)?) == x["suite"]),
        "model_capability_denied",
    )?;
    let mut keys = vec![];
    for role in ["B1", "B2"] {
        let public = read(&format!("{role}.pub"), 32)?;
        ensure(
            public.len() == 32
                && !keys.contains(&public)
                && (!delivery
                    || x["authority"][role.to_lowercase()]
                        == clade_engine::project::candidate::hex(&public))
                && x["reviewer"] != clade_engine::project::candidate::hex(&public),
            "model_capability_denied",
        )?;
        let message = format!("clade/{domain}/{role}/v1\n{id}\n{dev}\n{digest}");
        let signature = unhex(
            key(&record[role]).map_err(|_| invalid("model_capability_denied"))?,
            64,
        )?;
        UnparsedPublicKey::new(&ED25519, &public)
            .verify(message.as_bytes(), &signature)
            .map_err(|_| invalid("model_capability_denied"))?;
        keys.push(public);
    }
    expected["B1"] = record["B1"].clone();
    expected["B2"] = record["B2"].clone();
    Ok(*record == expected)
}
pub(super) fn binding(mark: &Value) -> Value {
    json!({"order":mark["development"],"fence":mark["fence"],"context":mark["experiment"],"stop_ms":mark["stop_ms"],"wire":mark["wire_sha256"]})
}
pub(super) fn approval_current(scope: &Value, grant: &str, digest: &Value) -> Result<()> {
    let id = key(&scope["model_policy_ref"])?;
    ensure(sha256(id), "invalid_receipt")?;
    let record: Value = serde_json::from_slice(&read(&format!("{id}.json"), 16383)?)
        .map_err(|_| invalid("model_capability_denied"))?;
    ensure(
        super::approval(&record, scope, grant, digest)?,
        "model_capability_denied",
    )
}
pub(super) fn recheck(mark: &Value) -> Result<()> {
    let id = key(&mark["permit"])?;
    ensure(sha256(id), "model_capability_denied")?;
    let record: Value = serde_json::from_slice(&read(&format!("{id}.json"), 16383)?)
        .map_err(|_| invalid("model_capability_denied"))?;
    let p = &record["permit"];
    ensure(
        proof(v2::experiment::domain(p), p)? == id
            && v2::experiment::Policy::parse(p).is_ok()
            && *v2::experiment::binding(p) == mark["experiment"]["policy"]
            && approvals(
                &record,
                json!({"permit":p,"scope_digest":mark["experiment"]["scope"],"development":mark["development"]}),
                id,
            )?,
        "model_capability_denied",
    )
}
// An accounting receipt authenticated by the gateway is necessary, but
// insufficient to carry Local work into a hosted installation. This signature
// belongs to the independent reconciliation seat, never the gateway.
pub(super) fn verify_witness(public: &str, policy: &str, fact: &Value) -> Result<String> {
    let digest = key(&fact["body_sha256"])?;
    ensure(sha256(digest) && sha256(policy), "invalid_receipt")?;
    let root = std::path::PathBuf::from(
        std::env::var_os("CLADE_DELIVERY_RECONCILIATIONS").ok_or(Error::Configuration)?,
    );
    ensure(root.is_absolute(), "invalid_provider_witness")?;
    let path = root.join(format!("{policy}-{digest}.json"));
    let missing = |_| invalid("missing_provider_witness");
    let meta = path.symlink_metadata().map_err(missing)?;
    ensure(
        meta.is_file() && meta.len() <= 1024,
        "invalid_provider_witness",
    )?;
    let cert: Value = serde_json::from_slice(&std::fs::read(path).map_err(missing)?)
        .map_err(|_| invalid("invalid_provider_witness"))?;
    let record = key(&cert["provider_record"])?;
    ensure(
        sha256(record) && cert == json!({"provider_record":record,"signature":cert["signature"]}),
        "invalid_provider_witness",
    )?;
    let data = clade_engine::project::canonical(
        "delivery_usage",
        &json!({"permit":policy,"fact":fact,"provider_record":record}),
    )
    .map_err(invalid)?;
    UnparsedPublicKey::new(&ED25519, unhex(public, 32)?)
        .verify(&data, &unhex(key(&cert["signature"])?, 64)?)
        .map_err(|_| invalid("invalid_provider_witness"))?;
    Ok(record.to_owned())
}
pub(super) fn validate(mark: &Value, receipt: &Value, output: usize) -> Result<Value> {
    let f = &receipt["fact"];
    let p: v2::experiment::Policy = decode(mark["experiment"]["policy"].clone())?;
    let policy = key(&mark["permit"])?;
    let usage: ProviderUsage = decode(f["usage"].clone())?;
    let amount = p.price.charge(&usage).map_err(invalid)?;
    let client = format!("clade-{}", key(&mark["call_id"])?);
    let expected = json!({"call_id":mark["call_id"],"client_request":client,"request":f["request"],"response":f["response"],"item":f["item"],
        "body_sha256":mark["body_sha256"],"reply_sha256":f["reply_sha256"],"input_bytes":mark["input_bytes"],"output_bytes":output,
        "physical_thread":mark["physical_thread"],"physical_turn":mark["physical_turn"],"process":mark["process"],
        "source":p.source,"status":f["status"],"fee_micros":amount,"meter":v2::experiment::METER,
        "binding":hash(binding(mark).to_string().as_bytes()),"identity":p.identity,"project":p.project,"model":p.model,"tier":p.tier,
        "price":p.price.version,"usage":usage,"observed_ms":f["observed_ms"]});
    let observed: u64 = decode(f["observed_ms"].clone())?;
    ensure(
        *f == expected
            && f["reply_sha256"].as_str().is_some_and(sha256)
            && observed >= decode(mark["marked_ms"].clone())?
            && output <= v2::OUTPUT
            && usage.input > 0
            && usage.input <= p.input
            && usage.output <= p.output
            && amount <= p.hold().map_err(invalid)?
            && ["request", "response"]
                .iter()
                .all(|k| v2::id(&f[*k]).is_ok())
            && (p.chat() || key(&f["response"])?.starts_with("resp_"))
            && (f["status"] == "discarded"
                || (f["status"] == "completed"
                    && usage.output > 0
                    && output > 0
                    && v2::id(&f["item"]).is_ok_and(|i| {
                        if p.chat() {
                            i == "choice_0"
                        } else {
                            i.starts_with("msg_")
                        }
                    }))),
        "invalid_receipt",
    )?;
    agent::verify(
        &secret(policy, &mark["proxy_key"])?,
        policy,
        key(&mark["body_sha256"])?,
        f,
        output,
        key(&receipt["tag"])?,
    )
    .map_err(invalid)?;
    Ok(f.clone())
}
