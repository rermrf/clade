//! Offline sizes only. This constructs no model permit, patch, tool output or receipt.
use super::*;
use clade_engine::{device::context::Part, project::canonical};

fn measure(label: &str, payload: &Value) -> usize {
    let wire = payload.to_string();
    let size = json!(wire).to_string().len()
        + v2::schema().to_string().len()
        + v2::BASE.len()
        + v2::DEV.len()
        + 3072;
    assert_eq!(v2::check_frame(&wire).is_ok(), size <= v2::INPUT);
    let messages=[("developer",v2::BASE),("developer",v2::DEV),("user",&wire)].map(|(role,s)|json!({"type":"message","role":role,"content":[{"type":"input_text","text":s}]}));
    let envelope = json!({"model":"clade-local","stream":true,"input":messages,"tools":[],"tool_choice":"none","parallel_tool_calls":false,"store":false,
        "text":{"format":{"name":"codex_output_schema","type":"json_schema","strict":true,"schema":v2::schema()}},"max_output_tokens":v2::OUTPUT});
    println!(
        "capacity {label}: wire={} guarded={size}/{} normalized={} (before provider policy)",
        wire.len(),
        v2::INPUT,
        envelope.to_string().len()
    );
    size
}

pub(super) fn rehearse(dir: &Path, s: &Value, contract: &Value, t: &Value, design: &str) {
    let rules = json!({"base":s["base"],"rules":s["rules"],"writes":s["writes"],"allowed_reads":s["allowed_reads"],"data_policy":s["data_policy"]});
    let required = s["mandatory"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            let mut reference = r.clone();
            reference["class"] = json!("required");
            let bytes = match text(&r["source"]) {
                "document" => match text(&r["reason"]) {
                    "policy" => text(&t["guide"]),
                    "requirement" => text(&t["requirement"]),
                    "plan" => text(&t["iterations"][0]["body"]),
                    "design" => design,
                    _ => panic!("unbound document"),
                }
                .as_bytes()
                .to_vec(),
                "rules" => canonical("rules", &rules).unwrap(),
                "contract" => canonical("acceptance", contract).unwrap(),
                _ => panic!("unexpected disclosure"),
            };
            assert_eq!(r["sha256"], hash(&bytes));
            assert_eq!(r["byte_range"], json!([0, bytes.len()]));
            Part {
                reference,
                text: String::from_utf8(bytes).unwrap(),
            }
        })
        .collect::<Vec<_>>();
    let z = "0".repeat(64);
    let mut p = json!({"protocol":v2::PROTOCOL,"method":"turn/start","origin":"live","test":s["editor"]["toolchain"]["processors"]["test"]["id"],
        "inputs":required,"available":s["optional"],"files":[],"diagnostic":{},"review":{},"patch":"","instructions":v2::DEV,
        "thread":"0".repeat(36),"call_id":"0".repeat(36),"round":1,"previous":z,"draft":z,"goal":t["requirement"],
        "seq":0,"writes":s["writes"],"issued":[{"path":"src/doctor.rs","range":[0,0],"slice":hash(b""),"before":"absent","reference":"0".repeat(24)}],
        "selected":[],"remaining":{"turns":7,"tests":3,"output_bytes":v2::OUTPUT}});
    let mut admission = json!({"protocol":"clade.agent.v1","method":"turn/start","origin":"live","test":p["test"],"inputs":required,"available":s["optional"],
        "files":[],"diagnostic":{},"review":{},"patch":"","instructions":"Return one structured action: read signed ranges, apply replacements against SHA-256 preimages and test, read the next diff page, confirm its final review hash or stop. No tools."});
    admission["writes"] = s["writes"].clone();
    admission["goal"] = t["requirement"].clone();
    let reserved =
        json!(admission.to_string()).to_string().len() + v2::schema().to_string().len() + 12288;
    println!(
        "mandatory={} parts={} admission estimate={reserved}/{}",
        required.iter().map(|p| p.text.len()).sum::<usize>(),
        required.len(),
        v2::INPUT
    );
    assert!(reserved <= v2::INPUT);
    assert!(measure("initial", &p) <= v2::INPUT);
    let mut selected = p.clone();
    let mut total = 0;
    for path in W {
        let source = s["optional"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["source"]["path"] == path);
        let mut n = 0;
        if let Some(r) = source {
            let file = git(
                dir,
                &["cat-file", "blob", &format!("{}:{path}", text(&t["base"]))],
            );
            assert_eq!(hash(&file), r["sha256"]);
            let file = String::from_utf8(file).unwrap();
            n = file.len();
            total += n;
            let mut start = 0;
            while start < n {
                let mut end = (start + 4096).min(n);
                while !file.is_char_boundary(end) {
                    end -= 1
                }
                let mut reference = r.clone();
                reference["byte_range"] = json!([start, end]);
                let piece = &file[start..end];
                reference["sha256"] = json!(hash(piece.as_bytes()));
                selected["inputs"].as_array_mut().unwrap().push(json!(Part {
                    reference,
                    text: piece.into()
                }));
                selected["issued"].as_array_mut().unwrap().push(json!({"path":path,"range":[start,end],"slice":hash(piece.as_bytes()),"before":r["sha256"],"reference":"0".repeat(24)}));
                if selected["issued"].as_array().unwrap().len() == 2 {
                    measure("first-4KiB", &selected);
                }
                start = end;
            }
        } else {
            assert_eq!(path, "src/doctor.rs");
        }
        // Length stress for metadata only. No proposed edits or target contents.
        let len = n + 4096;
        p["files"]
            .as_array_mut()
            .unwrap()
            .push(json!({"path":path,"bytes":len,"sha256":z}));
        p["available"].as_array_mut().unwrap().push(json!({"source":{"kind":"draft","path":path,"draft_ref":z},"sha256":z,"byte_range":[0,len]}));
    }
    println!(
        "original W bytes={total} slices={}",
        selected["issued"].as_array().unwrap().len() - 1
    );
    assert!(measure("all-existing-W", &selected) > v2::INPUT);
    p["issued"] = json!([]);
    p["seq"] = json!(3);
    p["diagnostic"] = json!({"reason":"compile_failed","invocation":z,"truncated":true,"location":{"path":W[1],"line":999,"column":99,"code":"E0308"}});
    assert!(measure("post-edit", &p) <= v2::INPUT);
    let mut reread = p.clone();
    let part = &selected["inputs"][required.len()];
    reread["selected"] =
        json!([{"index":s["optional"].as_array().unwrap().len(),"offset":0,"text":part["text"]}]);
    reread["issued"] = json!([selected["issued"][1]]);
    measure("post-edit-reread-4KiB", &reread);
    reread["selected"][0]["text"] = json!("\\".repeat(4096));
    assert!(measure("post-edit-max-escaping", &reread) > v2::INPUT);
    p["diagnostic"] = json!({"reason":"pass","invocation":z,"truncated":false});
    p["patch"] = json!("\\".repeat(1024));
    p["review"] = json!({"identity":{"draft":z,"tree":z,"diff":z,"git":z,"patch":z,"tests":z,"pages":3,"page_hashes":[z,z,z]},"page":2,"page_sha256":z,"review":z});
    measure("review-escaped", &p);
    // Only the Add slot can be edited without first issuing a slice.
    // Every subsequent apply needs a new read. Three edits, two reads
    // and three pages cannot fit. With two pages even this lower bound
    // spends the last turn. Editing an existing file first costs a read.
    assert_eq!(v2::rounds(2, 3, 2, 8), Ok(8));
    assert_eq!(v2::rounds(3, 3, 2, 8), Err("context_overflow"));
    println!(
        "reads>=2 edits=3 pages=3 turns>=9/8; 8 turns reserve {} input bytes, {} output bytes",
        8 * v2::INPUT,
        8 * v2::OUTPUT
    );
    assert_eq!(v2::rounds(2, 3, 3, 8), Err("context_overflow"));
    let suite: Suite =
        serde_json::from_value(s["editor"]["toolchain"]["processors"].clone()).unwrap();
    let floor = 8 * suite.limits.step_ms + 4 * suite.test_ms() + 10000;
    assert_eq!(floor + suite.limits.step_ms, 550000);
    assert_eq!(suite.limits.total_output, 8 * suite.limits.output);
    assert_eq!(floor, 530000);
    let extra = 2 * suite.test_ms() + 12 * 10000 + 30000 + 120000;
    assert!(s["inspection_package"].is_string());
    assert_eq!(floor + extra, 980000);
    assert!(u64::from(floor + extra) > 1000 * s["budget"]["seconds"].as_u64().unwrap());
    println!(
        "inspection reserve={extra}ms, total={}ms exceeds signed ceiling 540000ms",
        floor + extra
    );
    println!(
        "A2 BLOCKED: no grant, no price, no guaranteed diff bound. Worst cold allocation {floor}ms."
    );
}
