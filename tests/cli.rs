use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::{Seek, Write};
use std::path::PathBuf;
use std::process::{Command, Output};

const PAGE: &str = "fixtures/m0/csv-r7.json";
const ALL: &str = "fixtures/m0/csv-r8.json";

fn clade(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_clade"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(args)
        .output()
        .unwrap()
}

fn success(args: &[&str]) -> Vec<u8> {
    let output = clade(args);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stderr.is_empty());
    assert!(output.stdout.ends_with(b"\n"));
    assert_eq!(output.stdout.iter().filter(|&&c| c == b'\n').count(), 1);
    output.stdout
}

fn expect_error(args: &[&str], code: &str) {
    let output = clade(args);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty());
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stderr).unwrap(),
        json!({"schema": "clade.replay.v1", "error": code})
    );
}

#[test]
fn no_args_preserves_package_banner() {
    let banner = format!("{} {}\n", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
    assert_eq!(success(&[]), banner.as_bytes());
}

#[test]
fn online_arguments_are_strict_and_test_approval_is_not_a_cli_command() {
    expect_error(&["approve", "DES-35"], "usage");
    for (profile, code) in [
        ("test", "invalid_configuration"),
        ("production", "invalid_configuration"),
        (
            "simulation",
            if cfg!(feature = "simulation") {
                "invalid_configuration"
            } else {
                "simulation_disabled"
            },
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_clade"))
            .env("CLADE_PROFILE", profile)
            .env_remove("CLADE_WORKSPACE")
            .args(["work", "w1"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(
            serde_json::from_slice::<Value>(&output.stderr).unwrap(),
            json!({"schema":"clade.m1.v1","error":code})
        );
    }
}

#[test]
fn both_csv_histories_match_frozen_reports_and_repeat_byte_for_byte() {
    for (input, golden) in [
        (PAGE, include_str!("../fixtures/m0/csv-r7.expected.json")),
        (ALL, include_str!("../fixtures/m0/csv-r8.expected.json")),
    ] {
        let args = ["replay", input];
        let first = success(&args);
        assert_eq!(success(&args), first);
        assert_eq!(
            serde_json::from_slice::<Value>(&first).unwrap(),
            serde_json::from_str::<Value>(golden).unwrap()
        );
    }
}

#[test]
fn injected_faults_only_affect_the_in_memory_log() {
    let before = fs::read(ALL).unwrap();
    let duplicate: Value =
        serde_json::from_slice(&success(&["replay", ALL, "--duplicate", "3"])).unwrap();
    assert_eq!(duplicate["decisions"][4]["outcome"], json!({"duplicate":3}));
    assert_eq!(duplicate["seq"], 5);
    assert_eq!(duplicate["intents"].as_array().unwrap().len(), 2);
    let delayed: Value =
        serde_json::from_slice(&success(&["replay", ALL, "--delay", "1", "10"])).unwrap();
    assert_eq!(delayed["seq"], 1);
    assert_eq!(delayed["intents"], json!([]));
    assert_eq!(
        delayed["decisions"][1]["outcome"],
        json!({"rejected":"out_of_order"})
    );
    assert_eq!(
        delayed["decisions"][4]["outcome"],
        json!({"rejected":"lease_expired"})
    );
    assert_eq!(fs::read(ALL).unwrap(), before);
}

#[test]
fn out_of_order_confirmation_leaves_the_exact_merge_pending() {
    let args = ["replay", ALL, "--delay", "3", "3"];
    let waiting: Value = serde_json::from_slice(&success(&args)).unwrap();
    let target = json!({"action":"merge-csv-2", "repository":"tasks", "pr":12, "head":"h2"});
    assert_eq!(waiting["decisions"][3]["id"], "found");
    assert_eq!(
        waiting["decisions"][3]["outcome"],
        json!({"rejected":"out_of_order"})
    );
    assert_eq!(waiting["seq"], 4);
    assert_eq!(
        waiting["state"],
        json!({"status":"reconciling", "target":target})
    );
    assert_eq!(waiting["pending"], target);
    assert_eq!(
        waiting["intents"][1],
        json!({"seq":4,"command":{"check_merge":target}})
    );
}

#[test]
fn bad_arguments_and_invalid_injections_are_not_business_refusals() {
    expect_error(&["approve"], "usage");
    expect_error(&["replay"], "usage");
    expect_error(&["replay", ALL, "--duplicate", "-1"], "usage");
    expect_error(&["replay", ALL, "--delay", "1", "0"], "usage");
    expect_error(
        &["replay", ALL, "--duplicate", "1", "--delay", "1", "1"],
        "usage",
    );
    expect_error(&["replay", "."], "read_failed");
    expect_error(&["replay", "fixtures/m0/nonexistent.json"], "read_failed");
    expect_error(&["replay", ALL, "--duplicate", "5"], "invalid_injection");
    for index in ["4294967296", "18446744073709551615"] {
        expect_error(&["replay", ALL, "--duplicate", index], "invalid_injection");
        expect_error(&["replay", ALL, "--delay", index, "1"], "invalid_injection");
    }
    expect_error(
        &["replay", ALL, "--duplicate", "18446744073709551616"],
        "usage",
    );
    expect_error(
        &["replay", ALL, "--delay", "4", "18446744073709551615"],
        "invalid_injection",
    );
}

#[test]
fn log_errors_are_bounded_and_do_not_echo_input() {
    struct TempLog(PathBuf);
    impl Drop for TempLog {
        fn drop(&mut self) {
            fs::remove_file(&self.0).expect("remove temporary fixture");
        }
    }
    let path = std::env::temp_dir().join(format!("clade-m0-{}.json", std::process::id()));
    let cleanup;
    let mut file = File::create_new(&path).unwrap();
    cleanup = TempLog(path);
    let args = ["replay", cleanup.0.to_str().unwrap()];
    let sample = include_str!("../fixtures/m0/csv-r8.json");
    file.write_all(sample.as_bytes()).unwrap();
    file.write_all(&vec![b' '; 1024 * 1024 - sample.len()])
        .unwrap();
    success(&args);
    file.write_all(b" ").unwrap();
    expect_error(&args, "input_too_large");
    let raw: Value = serde_json::from_str(sample).unwrap();
    let mut positional = raw.clone();
    positional["manifest"]["design"] = json!(["DES-35", 8]);
    let mut role = raw.clone();
    role["events"][0]["role"] = json!({"executor":null});
    for (text, code) in [
        ("not-json".to_owned(), "invalid_log"),
        (
            json!([raw["schema"], raw["manifest"], raw["events"]]).to_string(),
            "invalid_log",
        ),
        (positional.to_string(), "invalid_log"),
        (role.to_string(), "invalid_log"),
        (
            sample.replace("\"attempt\": 2", "\"attempt\": 3, \"attempt\": 2"),
            "invalid_log",
        ),
        (
            sample.replace("clade.replay.v1", "clade.replay.v9"),
            "unsupported_version",
        ),
        (sample.replace("PLAN-9", "DES-35"), "invalid_manifest"),
        (
            sample.replace("\"at\": 20", "\"at\": 9"),
            "clock_regression",
        ),
    ] {
        file.rewind().unwrap();
        file.set_len(0).unwrap();
        file.write_all(text.as_bytes()).unwrap();
        expect_error(&args, code);
    }
}
