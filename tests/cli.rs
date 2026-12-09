//! End-to-end tests of the `coverage` binary.
//!
//! Every run here gets a scratch `HOME` and a scratch witness ledger, so no
//! test reads or writes the developer's real `~/.cmdrvl`.
//!
//! The first four tests are the worked examples from `docs/PLAN_COVERAGE.md`.
//! Their expected figures were worked out by hand, not copied from output.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::{Value, json};
use tempfile::TempDir;

const MARKET_SPEC: &str = "tests/fixtures/market_weighted_avg.coverage.yaml";
const PARI_PASSU_SPEC: &str = "tests/fixtures/pari_passu_whole_loan.coverage.yaml";
const NOTES: &str = "tests/fixtures/observed_notes.csv";

struct Sandbox {
    dir: TempDir,
}

impl Sandbox {
    fn new() -> Self {
        Sandbox {
            dir: TempDir::new().expect("create scratch directory"),
        }
    }

    fn ledger(&self) -> PathBuf {
        self.dir.path().join("witness.jsonl")
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_coverage"));
        command
            .env("HOME", self.dir.path())
            .env("EPISTEMIC_WITNESS", self.ledger())
            .env_remove("SOURCE_DATE_EPOCH");
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command().args(args).output().expect("run coverage")
    }

    fn write(&self, name: &str, contents: impl AsRef<[u8]>) -> String {
        let path = self.dir.path().join(name);
        std::fs::write(&path, contents).expect("write scratch file");
        path.to_string_lossy().into_owned()
    }

    fn ledger_records(&self) -> Vec<Value> {
        match std::fs::read_to_string(self.ledger()) {
            Ok(text) => text
                .lines()
                .map(|line| serde_json::from_str(line).expect("ledger line is JSON"))
                .collect(),
            Err(_) => Vec::new(),
        }
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("stdout is UTF-8")
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).expect("stderr is UTF-8")
}

fn assert_matches_schema(report: &Value) {
    let schema: Value =
        serde_json::from_str(include_str!("../docs/coverage.report.v0.schema.json")).unwrap();
    let validator = jsonschema::validator_for(&schema).expect("schema compiles");
    let errors: Vec<String> = validator
        .iter_errors(report)
        .map(|error| format!("{} at {}", error, error.instance_path()))
        .collect();
    assert!(errors.is_empty(), "report violates the schema: {errors:#?}");
}

/// Parse the one JSON object on stdout and check it against the schema.
fn json(output: &Output) -> Value {
    let text = stdout(output);
    assert_eq!(text.lines().count(), 1, "one line of JSON: {text}");
    let report: Value = serde_json::from_str(&text).expect("stdout is one JSON object");
    assert_matches_schema(&report);
    report
}

fn exit(output: &Output) -> i32 {
    output.status.code().expect("exit code")
}

fn signal<'a>(report: &'a Value, name: &str) -> &'a str {
    report["policy_signals"][name]
        .as_str()
        .unwrap_or("<absent>")
}

/// A spec with only what a test needs.
fn spec_yaml(columns: &str, thresholds: &str) -> String {
    format!(
        "schema_version: 1\nspec_id: test.v1\nclaim_type: market_estimate\ncolumns:\n{columns}thresholds:\n{thresholds}"
    )
}

/// Produce a native Pack manifest and materialize the original member bytes.
fn sealed_pack(sandbox: &Sandbox, files: &[(&str, &[u8])]) -> (String, Value) {
    let directory = sandbox.dir.path().join("pack");
    std::fs::create_dir_all(&directory).unwrap();
    let tar = pack::seal::seal_to_tar_bytes(files, "2026-12-04T00:00:00Z", None).unwrap();
    let size =
        usize::from_str_radix(std::str::from_utf8(&tar[124..135]).unwrap().trim(), 8).unwrap();
    let manifest = &tar[512..512 + size];
    std::fs::write(directory.join("manifest.json"), manifest).unwrap();
    for (path, bytes) in files {
        let member = directory.join(path);
        std::fs::create_dir_all(member.parent().unwrap()).unwrap();
        std::fs::write(member, bytes).unwrap();
    }
    (
        directory.to_string_lossy().into_owned(),
        serde_json::from_slice(manifest).unwrap(),
    )
}

#[test]
fn verified_pack_inputs_emit_provenance_for_every_input_and_in_witness() {
    // a = 100, b = 200; claimed total 400 and roster a,b,c. Both dimensions are partial.
    let sandbox = Sandbox::new();
    let (pack, manifest) = sealed_pack(
        &sandbox,
        &[
            ("observed.csv", b"id,w\na,100\nb,200\n"),
            ("roster.csv", b"id\na\nb\nc\n"),
            ("declared.json", br#"{"declared_total":"400"}"#),
        ],
    );
    let spec = sandbox.write("spec.yaml", spec_yaml(
        "  key: id\n  weight: w\n",
        "  universe:\n    complete_min: 0.95\n    partial_min: 0.5\n    over_coverage_max: 1.005\n",
    ));
    let observed = format!("{pack}#observed.csv");
    let roster = format!("claimed={pack}#roster.csv");
    let declared = format!("{pack}#declared.json");
    let args = [
        &observed,
        "--spec",
        &spec,
        "--universe",
        &roster,
        "--declared",
        &declared,
    ];
    let output = sandbox.run(&[&args[..], &["--json"]].concat());
    assert_eq!(exit(&output), 1, "{}", stderr(&output));
    let report = json(&output);
    assert_eq!(signal(&report, "universe_band"), "PARTIAL_KNOWN_MISSING");
    assert_eq!(report["metrics"]["universe"]["matched_entities"], 2);
    assert_eq!(report["metrics"]["universe"]["mass_coverage_ratio"], 0.75);
    for (input, member) in [
        (&report["inputs"]["observed"], "observed.csv"),
        (&report["inputs"]["universes"][0], "roster.csv"),
        (&report["inputs"]["declared_source"], "declared.json"),
    ] {
        assert_eq!(
            input["pack"],
            json!({"pack_id":manifest["pack_id"],"member":member})
        );
    }
    let human = sandbox.run(&[&args[..], &["--no-witness"]].concat());
    assert!(stdout(&human).contains(manifest["pack_id"].as_str().unwrap()));
    let records = sandbox.ledger_records();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record["params"]["packs"].as_array().unwrap().len(), 3);
    let files = record["inputs"].as_array().unwrap();
    let manifest_input: Vec<_> = files
        .iter()
        .filter(|file| {
            file["path"].as_str().is_some_and(|path| {
                path.ends_with("/manifest.json") || path.ends_with("\\manifest.json")
            })
        })
        .collect();
    assert_eq!(manifest_input.len(), 1);
    let bytes = std::fs::read(std::path::Path::new(&pack).join("manifest.json")).unwrap();
    assert!(
        manifest_input[0]
            .to_string()
            .contains(&cmdrvl_core::hash::hash_bytes(
                cmdrvl_core::hash::Algorithm::Blake3,
                &bytes
            ))
    );
}

#[test]
fn verified_packs_support_differently_named_composite_roster_keys() {
    let sandbox = Sandbox::new();
    let second = Sandbox::new();
    let (first_pack, _) = sealed_pack(&sandbox, &[("roster.csv", b"x,y\na,1\nb,2\n")]);
    let (second_pack, _) = sealed_pack(&second, &[("roster.csv", b"p,q\nb,2\nc,3\n")]);
    let observed = sandbox.write("observed.csv", "trust,loan\na,1\nb,2\n");
    let left = format!("left={first_pack}#roster.csv");
    let right = format!("right={second_pack}#roster.csv");
    let spec = sandbox.write("spec.yaml", spec_yaml(
        "  key: [trust, loan]\n",
        "  universe:\n    complete_min: 1\n    partial_min: 0.5\n    over_coverage_max: 1.005\n    universe_agreement_min: 0.4\n",
    ));
    let base: &[&str] = &[
        &observed,
        "--spec",
        &spec,
        "--universe",
        &left,
        "--universe",
        &right,
        "--json",
    ];
    for left_key in ["left=x,y", "x,y"] {
        let output = sandbox.run(
            &[
                base,
                &["--universe-key", left_key, "--universe-key", "right=p,q"],
            ]
            .concat(),
        );
        let report = json(&output);
        assert_eq!(exit(&output), 1, "{report:#}");
        assert_eq!(signal(&report, "universe_agreement_band"), "CONFLICTED");
        // Left matches 2/2; right matches 1/2. Intersection {b,2}, union has 3.
        assert_eq!(
            report["metrics"]["rosters"][0]["entity_coverage_ratio"],
            1.0
        );
        assert_eq!(
            report["metrics"]["rosters"][1]["entity_coverage_ratio"],
            0.5
        );
        assert_eq!(
            report["metrics"]["universe_agreement"][0]["jaccard"],
            0.333333
        );
        assert_eq!(report["missing_sample"], json!([["c", "3"]]));
        assert_eq!(
            report["metrics"]["rosters"][1]["extra_sample"],
            json!([["a", "1"]])
        );
        assert_eq!(
            report["inputs"]["universes"][1]["key_columns"],
            json!(["p", "q"])
        );
        if left_key == "x,y" {
            assert_eq!(
                report["inputs"]["columns"]["universe_key"],
                json!(["x", "y"])
            );
            assert!(
                report["inputs"]["universes"][0]
                    .get("key_columns")
                    .is_none()
            );
        }
    }
    for flags in [
        &["--universe-key", "unknown=x,y"][..],
        &["--universe-key", "=x,y"],
        &["--universe-key", "left="],
        &["--universe-key", "left=x"],
        &["--universe-key", "left=x,"],
        &["--universe-key", "left=x,y", "--universe-key", "left=x,y"],
        &["--universe-key", "x,y", "--universe-key", "x,y"],
    ] {
        let output = sandbox.run(&[base, flags].concat());
        assert_eq!(exit(&output), 2);
        assert_eq!(json(&output)["refusal"]["code"], "E_BAD_SPEC");
    }
}

#[test]
fn declared_selectors_read_exact_totals_from_verified_packs() {
    let sandbox = Sandbox::new();
    let (pack, manifest) = sealed_pack(&sandbox, &[
        ("summary.json", br#"{"metrics":{"whole/loan":"400","frac":400.25,"invalid":0,"integer":400,"large":18446744073709551616}}"#),
        ("series.csv", b"date,total\n2026-11-01,400\n2026-12-01,700\n2026-12-01,800\n"),
    ]);
    let observed = sandbox.write("observed.csv", "id,w\na,100\nb,200\n");
    let spec = sandbox.write("spec.yaml", spec_yaml(
        "  key: id\n  weight: w\n",
        "  universe:\n    complete_min: 1\n    partial_min: 0.5\n    over_coverage_max: 1.005\n",
    ));
    let summary = format!("{pack}#summary.json");
    let series = format!("{pack}#series.csv");
    let base: &[&str] = &[&observed, "--spec", &spec, "--json"];
    for (path, selector, row) in [
        (&summary, "/metrics/whole~1loan", &[][..]),
        (&summary, "/metrics/integer", &[][..]),
        (&series, "total", &["--declared-row", "date=2026-11-01"][..]),
    ] {
        let output = sandbox.run(
            &[
                base,
                &["--declared", path, "--declared-field", selector],
                row,
            ]
            .concat(),
        );
        assert_eq!(exit(&output), 1);
        let report = json(&output);
        // (100 + 200)/400 = 0.75, with a gap of 100.
        assert_eq!(report["metrics"]["universe"]["mass_coverage_ratio"], 0.75);
        assert_eq!(report["metrics"]["universe"]["unexplained_gap"], "100");
        assert_eq!(
            report["inputs"]["declared_source"]["pack"]["pack_id"],
            manifest["pack_id"]
        );
        assert_eq!(report["inputs"]["declared_source"]["field"], selector);
        assert_eq!(
            report["inputs"]["declared_source"]["row_selector"].as_str(),
            row.last().copied()
        );
    }
    let large = json(
        &sandbox.run(
            &[
                base,
                &["--declared", &summary, "--declared-field", "/metrics/large"],
            ]
            .concat(),
        ),
    );
    assert_eq!(large["inputs"]["declared_total"], "18446744073709551616");
    for flags in [
        &["--declared", &summary, "--declared-field", "/metrics/frac"][..],
        &[
            "--declared",
            &summary,
            "--declared-field",
            "/metrics/invalid",
        ],
        &[
            "--declared",
            &summary,
            "--declared-field",
            "/metrics/missing",
        ],
        &[
            "--declared",
            &summary,
            "--declared-field",
            "/metrics/whole~2loan",
        ],
        &["--declared", &summary, "--declared-row", "date=2026-11-01"],
        &[
            "--declared",
            &series,
            "--declared-field",
            "total",
            "--declared-row",
            "date=2026-12-01",
        ],
        &[
            "--declared",
            &series,
            "--declared-field",
            "total",
            "--declared-row",
            "date=absent",
        ],
    ] {
        let output = sandbox.run(&[base, flags].concat());
        assert_eq!(exit(&output), 2);
        assert_eq!(json(&output)["refusal"]["code"], "E_BAD_DENOMINATOR");
    }
    let no_source = sandbox.run(&[base, &["--declared-field", "total"]].concat());
    assert_eq!(exit(&no_source), 2);
    assert_eq!(json(&no_source)["refusal"]["code"], "E_BAD_SPEC");
}

#[test]
fn verified_pack_workbook_and_literal_hash_paths() {
    let sandbox = Sandbox::new();
    // Shared reader's MIT fixture sample.xlsx at tabular 11c7520. Sheet "loans" has IDs 1, 2, 3.
    let (directory, manifest) = sealed_pack(
        &sandbox,
        &[(
            "nested/tape.xlsx",
            include_bytes!("fixtures/two-sheets.xlsx"),
        )],
    );
    let spec = sandbox.write(
        "spec.yaml",
        spec_yaml(
            "  key: id\n",
            "  universe:\n    complete_min: 0.95\n    partial_min: 0.5\n",
        ),
    );
    let observed = sandbox.write("literal#name.csv", b"id\n1\n2\n3\n");
    let roster = format!("loans={directory}#nested/tape.xlsx#loans");
    let output = sandbox.run(&[
        &observed,
        "--spec",
        &spec,
        "--universe",
        &roster,
        "--json",
        "--no-witness",
    ]);
    assert_eq!(exit(&output), 0, "{}", stdout(&output));
    let report = json(&output);
    assert_eq!(
        report["metrics"]["universe"]["claimed_universe_entities"],
        3
    );
    assert_eq!(
        report["inputs"]["universes"][0]["pack"]["member"],
        "nested/tape.xlsx"
    );
    assert_eq!(
        report["inputs"]["universes"][0]["pack"]["pack_id"],
        manifest["pack_id"]
    );
    assert!(report["inputs"]["observed"].get("pack").is_none());
}

#[test]
fn bad_pack_members_and_manifests_fail_before_evaluation() {
    let sandbox = Sandbox::new();
    let (pack, manifest) = sealed_pack(&sandbox, &[("data.csv", b"id\na\n")]);
    let spec = sandbox.write(
        "spec.yaml",
        spec_yaml(
            "  key: id\n",
            "  universe:\n    complete_min: 0.95\n    partial_min: 0.5\n",
        ),
    );
    let run = |input: &str| {
        let output = sandbox.run(&[input, "--spec", &spec, "--json", "--no-witness"]);
        assert_eq!(exit(&output), 2, "{}", stdout(&output));
        let report = json(&output);
        assert!(report["metrics"].is_null());
        report
    };
    assert_eq!(
        run(&format!("{pack}#missing.csv"))["refusal"]["code"],
        "E_INPUT_NOT_LOCKED"
    );
    assert_eq!(
        run(&format!("{pack}#../outside.csv"))["refusal"]["code"],
        "E_BAD_SPEC"
    );
    assert_eq!(
        run(&format!("{pack}#..\\outside.csv"))["refusal"]["code"],
        "E_BAD_SPEC"
    );
    assert!(
        run(&pack)["refusal"]["detail"]["problem"]
            .as_str()
            .unwrap()
            .contains("PACK_DIR#MEMBER")
    );
    let member = std::path::Path::new(&pack).join("data.csv");
    std::fs::write(&member, b"id\nb\n").unwrap();
    let address = format!("{pack}#data.csv");
    let refusal = run(&address);
    assert_eq!(refusal["refusal"]["code"], "E_INPUT_DRIFT");
    assert_eq!(refusal["refusal"]["detail"]["member"], "data.csv");
    assert_ne!(
        refusal["refusal"]["detail"]["expected_hash"],
        refusal["refusal"]["detail"]["actual_hash"]
    );
    std::fs::write(&member, b"id\na\n").unwrap();
    let manifest_file = std::path::Path::new(&pack).join("manifest.json");
    for (key, value) in [
        ("note", json!("changed")),
        ("member_count", json!(2)),
        ("unexpected_metadata", json!("changed")),
    ] {
        let mut changed = manifest.clone();
        changed[key] = value;
        std::fs::write(&manifest_file, changed.to_string()).unwrap();
        assert_eq!(run(&address)["refusal"]["code"], "E_INPUT_DRIFT");
    }
    #[cfg(unix)]
    {
        std::fs::write(&manifest_file, manifest.to_string()).unwrap();
        let outside = sandbox.write("outside.csv", b"id\na\n");
        std::fs::rename(&member, sandbox.dir.path().join("original.csv")).unwrap();
        std::os::unix::fs::symlink(outside, &member).unwrap();
        // Even bytes with the expected digest cannot be reached through the symlink.
        assert_eq!(run(&address)["refusal"]["code"], "E_BAD_SPEC");
    }
}

#[test]
fn explicit_loose_locks_coexist_with_pack_pins_and_enforce_conflicts() {
    use cmdrvl_core::hash::{Algorithm, hash_bytes};
    let sandbox = Sandbox::new();
    let observed_bytes = b"id\na\n";
    let observed = sandbox.write("observed.csv", observed_bytes);
    let (pack, _) = sealed_pack(&sandbox, &[("universe.csv", b"id\na\n")]);
    let spec = sandbox.write(
        "spec.yaml",
        spec_yaml(
            "  key: id\n",
            "  universe:\n    complete_min: 0.95\n    partial_min: 0.5\n",
        ),
    );
    let roster = format!("claimed={pack}#universe.csv");
    let hash = hash_bytes(Algorithm::Sha256, observed_bytes);
    let lock = |members: Value| {
        sandbox.write(
            "evidence.lock.json",
            json!({"version":"lock.v0","members":members}).to_string(),
        )
    };
    let pinned = lock(json!([{"path":"observed.csv","bytes_hash":hash}]));
    let run = |lock: &str| {
        let output = sandbox.run(&[
            &observed,
            "--spec",
            &spec,
            "--universe",
            &roster,
            "--lock",
            lock,
            "--json",
            "--no-witness",
        ]);
        (exit(&output), json(&output))
    };
    let (code, report) = run(&pinned);
    assert_eq!(code, 0);
    assert!(report["inputs"]["universes"][0].get("pack").is_some());
    assert_eq!(report["inputs"]["locks"].as_array().unwrap().len(), 1);
    let unrelated = lock(json!([{"path":"unrelated.csv","bytes_hash":hash}]));
    assert_eq!(run(&unrelated).1["refusal"]["code"], "E_INPUT_NOT_LOCKED");
    let wrong_hash = hash_bytes(Algorithm::Sha256, b"id\nb\n");
    let conflicting = lock(json!([
        {"path":"observed.csv","bytes_hash":hash},
        {"path":"universe.csv","bytes_hash":hash},
        {"path":"universe.csv","bytes_hash":wrong_hash},
    ]));
    assert_eq!(run(&conflicting).1["refusal"]["code"], "E_INPUT_DRIFT");
    let manifest = format!("{pack}/manifest.json");
    let refusal = run(&manifest).1;
    assert_eq!(refusal["refusal"]["code"], "E_IO");
    assert!(
        refusal["refusal"]["detail"]["error"]
            .as_str()
            .unwrap()
            .contains("PACK_DIR#MEMBER")
    );
}

const UNIVERSE: &str = "  universe:\n    complete_min: 0.98\n    partial_min: 0.70\n    over_coverage_max: 1.005\n    universe_agreement_min: 0.95\n";

// ── The worked examples ─────────────────────────────────────────────────

#[test]
fn example_1_partial_whole_loan_is_known_partial_never_complete() {
    let sandbox = Sandbox::new();
    // Three trusts hold 125M + 110M + 75M = 310M of a declared 450M loan.
    let output = sandbox.run(&[
        NOTES,
        "--spec",
        PARI_PASSU_SPEC,
        "--declared-total",
        "450000000",
        "--json",
    ]);
    assert_eq!(exit(&output), 1, "{}", stderr(&output));
    let report = json(&output);
    assert_eq!(report["tool"], "coverage");
    assert_eq!(report["version"], "coverage.report.v0");
    assert_eq!(report["outcome"], "PARTIAL");
    assert_eq!(signal(&report, "universe_band"), "PARTIAL_KNOWN_MISSING");
    assert_eq!(signal(&report, "sample_adequacy_band"), "NOT_APPLICABLE");
    assert_eq!(signal(&report, "universe_agreement_band"), "NOT_APPLICABLE");
    let universe = &report["metrics"]["universe"];
    assert_eq!(universe["basis"], "mass");
    assert_eq!(universe["observed_mass"], "310000000");
    assert_eq!(universe["declared_mass"], "450000000");
    // 310 / 450 = 0.68888...
    assert_eq!(universe["mass_coverage_ratio"], 0.688889);
    assert_eq!(universe["unexplained_gap"], "140000000");
    assert_eq!(universe["over_coverage_delta"], Value::Null);
    assert_eq!(report["spec"]["id"], "cmbs.pari_passu.whole_loan.v1");
    assert_eq!(report["inputs"]["observed"]["rows"], 3);
}

#[test]
fn example_1_double_counted_notes_are_over_coverage() {
    let sandbox = Sandbox::new();
    // The same three notes pulled twice under different local keys: 620M.
    let doubled = sandbox.write(
        "doubled.csv",
        "canon_note_id,cut_off_balance\nA-1,125000000.00\nA-2,110000000.00\nA-3,75000000.00\n\
         T1-A1,125000000.00\nT2-A2,110000000.00\nT3-A3,75000000.00\n",
    );
    let output = sandbox.run(&[
        &doubled,
        "--spec",
        PARI_PASSU_SPEC,
        "--declared-total",
        "450000000",
        "--json",
    ]);
    assert_eq!(exit(&output), 1);
    let report = json(&output);
    assert_eq!(report["outcome"], "INADEQUATE");
    assert_eq!(signal(&report, "universe_band"), "OVER_COVERAGE");
    let universe = &report["metrics"]["universe"];
    // 620 / 450 = 1.37777...
    assert_eq!(universe["mass_coverage_ratio"], 1.377778);
    assert_eq!(universe["over_coverage_delta"], "170000000");
    assert_eq!(universe["unexplained_gap"], "0");
}

#[test]
fn signed_reconciliation_preserves_weights_and_reports_exact_residuals() {
    let sandbox = Sandbox::new();
    let spec = sandbox.write(
        "ledger.yaml",
        spec_yaml(
            "  key: id\n  weight: w\n  value: label\n  sum: s\n",
            "  universe:\n    complete_min: 1\n    partial_min: 0.5\n    over_coverage_max: 1.01\n",
        )
        .replace("market_estimate", "exact_sum"),
    );
    for (declared, a, b, observed, delta, ratio, gap, over, band) in [
        (
            "100",
            "120",
            "-20",
            "100",
            "0",
            json!(1.0),
            "0",
            "0",
            "COMPLETE",
        ),
        (
            "100",
            "120",
            "-25",
            "95",
            "-5",
            json!(0.95),
            "5",
            "0",
            "PARTIAL_KNOWN_MISSING",
        ),
        (
            "0",
            "50",
            "-50",
            "0",
            "0",
            Value::Null,
            "0",
            "0",
            "COMPLETE",
        ),
        (
            "0",
            "50",
            "-40",
            "10",
            "10",
            Value::Null,
            "10",
            "0",
            "INSUFFICIENT",
        ),
        (
            "-100",
            "-120",
            "20",
            "-100",
            "0",
            json!(1.0),
            "0",
            "0",
            "COMPLETE",
        ),
        (
            "-100",
            "-120",
            "25",
            "-95",
            "5",
            json!(0.95),
            "5",
            "0",
            "PARTIAL_KNOWN_MISSING",
        ),
        (
            "-100",
            "-120",
            "15",
            "-105",
            "-5",
            json!(1.05),
            "0",
            "5",
            "OVER_COVERAGE",
        ),
        (
            "-100",
            "10",
            "40",
            "50",
            "150",
            json!(-0.5),
            "150",
            "0",
            "INSUFFICIENT",
        ),
    ] {
        let rows = sandbox.write(
            "ledger.csv",
            format!("id,w,label,s\na,120,descriptive,{a}\nb,20,,{b}\n"),
        );
        let output = sandbox.run(&[
            &rows,
            "--spec",
            &spec,
            "--declared-total",
            declared,
            "--json",
            "--no-witness",
        ]);
        let report = json(&output);
        let universe = &report["metrics"]["universe"];
        assert_eq!(signal(&report, "universe_band"), band);
        assert_eq!(universe["observed_mass"], "140");
        assert_eq!(universe["observed_sum"], observed);
        assert_eq!(universe["declared_sum"], declared);
        assert_eq!(universe["signed_delta"], delta);
        assert_eq!(universe["mass_coverage_ratio"], ratio);
        assert_eq!(universe["unexplained_gap"], gap);
        assert_eq!(universe["over_coverage_delta"], over);
        assert_eq!(exit(&output), i32::from(band != "COMPLETE"));
    }
}

#[test]
fn signed_column_override_refuses_invalid_cells_and_negative_weights() {
    let sandbox = Sandbox::new();
    let spec = sandbox.write(
        "ledger.yaml",
        spec_yaml(
            "  key: id\n  weight: w\n",
            "  universe:\n    complete_min: 1\n    partial_min: 0.5\n    over_coverage_max: 1.01\n",
        ),
    );
    for (weight, value, code) in [
        ("1", "", "E_BAD_CELL"),
        ("1", "oops", "E_BAD_CELL"),
        ("1", "NaN", "E_NON_FINITE_VALUE"),
        ("-1", "-1", "E_NEGATIVE_WEIGHT"),
    ] {
        let rows = sandbox.write("ledger.csv", format!("id,w,s\na,{weight},{value}\n"));
        let output = sandbox.run(&[
            &rows,
            "--spec",
            &spec,
            "--sum-column",
            "s",
            "--declared-total",
            "-1",
            "--json",
            "--no-witness",
        ]);
        assert_eq!(exit(&output), 2);
        assert_eq!(json(&output)["refusal"]["code"], code);
    }
}

#[test]
fn example_1_complete_reconstruction_is_adequate() {
    let sandbox = Sandbox::new();
    let whole = sandbox.write(
        "whole.csv",
        "canon_note_id,cut_off_balance\nA-1,125000000.00\nA-2,110000000.00\nA-3,75000000.00\nB-1,140000000.00\n",
    );
    for declared in ["450000000", "450000000.00", "4.5e8"] {
        let output = sandbox.run(&[
            &whole,
            "--spec",
            PARI_PASSU_SPEC,
            "--declared-total",
            declared,
            "--json",
        ]);
        assert_eq!(exit(&output), 0, "{declared}: {}", stdout(&output));
        let report = json(&output);
        assert_eq!(report["outcome"], "ADEQUATE");
        assert_eq!(signal(&report, "universe_band"), "COMPLETE");
        assert_eq!(report["metrics"]["universe"]["mass_coverage_ratio"], 1.0);
        assert_eq!(report["metrics"]["universe"]["unexplained_gap"], "0");
    }
    // 0.4% short is still within complete_min 0.995; 0.6% short is not.
    for (declared, band) in [
        ("451800000", "COMPLETE"),
        ("452800000", "PARTIAL_KNOWN_MISSING"),
    ] {
        let output = sandbox.run(&[
            &whole,
            "--spec",
            PARI_PASSU_SPEC,
            "--declared-total",
            declared,
            "--json",
        ]);
        assert_eq!(signal(&json(&output), "universe_band"), band, "{declared}");
    }
}

/// A 300-loan market roster, LN-0001 to LN-0300.
fn market_roster() -> String {
    let mut roster = String::from("canon_loan_id,property_type\n");
    for loan in 1..=300 {
        let kind = ["office", "retail", "multifamily"][loan % 3];
        roster.push_str(&format!("LN-{loan:04},{kind}\n"));
    }
    roster
}

#[test]
fn example_2_three_of_three_hundred_loans_cannot_carry_a_market_average() {
    let sandbox = Sandbox::new();
    let observed = sandbox.write(
        "observed_dscr.csv",
        "canon_loan_id,dscr,current_balance,canon_resolution_status,origin_filing_ids,property_type\n\
         LN-0001,1.38,26000000.00,resolved,filing-a,retail\n\
         LN-0002,1.51,12200000.00,resolved,filing-b,multifamily\n\
         LN-0003,1.40,10000000.00,resolved,filing-c,office\n",
    );
    let roster = sandbox.write("all_300_loans.csv", market_roster());
    let output = sandbox.run(&[
        &observed,
        "--spec",
        MARKET_SPEC,
        "--universe",
        &format!("market={roster}"),
        "--json",
    ]);
    assert_eq!(exit(&output), 1, "{}", stdout(&output));
    let report = json(&output);
    assert_eq!(report["outcome"], "INADEQUATE");
    assert_eq!(signal(&report, "universe_band"), "INSUFFICIENT");
    assert_eq!(signal(&report, "sample_adequacy_band"), "INSUFFICIENT");
    assert_eq!(
        signal(&report, "universe_agreement_band"),
        "SINGLE_UNIVERSE"
    );
    assert_eq!(signal(&report, "field_completeness_band"), "COMPLETE");
    assert_eq!(signal(&report, "identity_resolution_band"), "CLEAN");
    // 297 of the roster's 300 strata members are unmatched but each of the
    // three strata has one matched loan: 1/100 is below min 0.50.
    assert_eq!(signal(&report, "stratum_balance_band"), "SKEWED");

    let universe = &report["metrics"]["universe"];
    assert_eq!(universe["basis"], "roster");
    assert_eq!(universe["governing_universe"], "market");
    assert_eq!(universe["observed_entities"], 3);
    assert_eq!(universe["claimed_universe_entities"], 300);
    assert_eq!(universe["matched_entities"], 3);
    assert_eq!(universe["missing_entities"], 297);
    assert_eq!(universe["extra_entities"], 0);
    assert_eq!(universe["entity_coverage_ratio"], 0.01);
    assert_eq!(universe["entity_coverage_interval"], json!([0.01, 0.01]));
    assert_eq!(universe["observed_mass"], "48200000");

    let sample = &report["metrics"]["sample_adequacy"];
    assert_eq!(sample["n"], 3);
    assert_eq!(sample["n_indep"], 3);
    // (26 + 12.2 + 10)^2 / (26^2 + 12.2^2 + 10^2) = 2323.24 / 924.84
    assert_eq!(sample["n_eff"], 2.512045);
    // 26 / 48.2
    assert_eq!(sample["top_1_weight_share"], 0.539419);
    assert_eq!(sample["top_3_weight_share"], 1.0);

    // The first 25 missing keys, in key order, and the full count above.
    let missing = report["missing_sample"].as_array().unwrap();
    assert_eq!(missing.len(), 25);
    assert_eq!(missing[0], "LN-0004");
    assert_eq!(missing[24], "LN-0028");
}

#[test]
fn example_3_one_trophy_loan_makes_forty_loans_concentrated() {
    let sandbox = Sandbox::new();
    let mut observed = String::from("loan,dscr,balance\nTROPHY,1.9,850000000\n");
    for loan in 1..=39 {
        observed.push_str(&format!("L{loan:02},1.3,4000000\n"));
    }
    let observed = sandbox.write("forty.csv", observed);
    let spec = sandbox.write(
        "spec.yaml",
        spec_yaml(
            "  key: loan\n  value: dscr\n  weight: balance\n",
            "  universe:\n    complete_min: 0.98\n    partial_min: 0.7\n    allow_unknown_universe: true\n  sample_adequacy:\n    min_n_adequate: 30\n    min_n_thin: 10\n    max_top_1_share: 0.25\n",
        ),
    );
    let output = sandbox.run(&[&observed, "--spec", &spec, "--json"]);
    assert_eq!(exit(&output), 1);
    let report = json(&output);
    assert_eq!(signal(&report, "sample_adequacy_band"), "CONCENTRATED");
    assert_eq!(signal(&report, "universe_band"), "UNKNOWN_UNIVERSE");
    assert_eq!(report["outcome"], "INADEQUATE");
    let sample = &report["metrics"]["sample_adequacy"];
    assert_eq!(sample["n"], 40);
    // 850 / (850 + 39 * 4) = 850 / 1006
    assert_eq!(sample["top_1_weight_share"], 0.84493);
    // 1006^2 / (850^2 + 39 * 4^2) = 1012036 / 723124
    assert_eq!(sample["n_eff"], 1.399533);
    assert_eq!(sample["n_indep"], Value::Null);
}

#[test]
fn example_3_fifteen_rows_from_two_filings_are_two_independent_observations() {
    let sandbox = Sandbox::new();
    let mut observed = String::from("row_id,value,origin\n");
    for row in 1..=15 {
        // Rows 1-8 descend from filing X, 9-15 from filing Y; row 8 cites both
        // spellings of X's id list, which must not create a third origin.
        let origin = match row {
            8 => "[\"filing-x\"]",
            1..=7 => "filing-x",
            _ => "filing-y | filing-y",
        };
        observed.push_str(&format!(
            "V{row:02},1.0,\"{}\"\n",
            origin.replace('"', "\"\"")
        ));
    }
    let observed = sandbox.write("vendor.csv", observed);
    let spec = sandbox.write(
        "spec.yaml",
        spec_yaml(
            "  key: row_id\n  value: value\n  origin: origin\n",
            "  universe:\n    complete_min: 0.98\n    partial_min: 0.7\n    allow_unknown_universe: true\n  sample_adequacy:\n    min_n_adequate: 10\n    min_n_indep_adequate: 10\n    min_n_indep_thin: 3\n",
        ),
    );
    let output = sandbox.run(&[&observed, "--spec", &spec, "--json"]);
    let report = json(&output);
    let sample = &report["metrics"]["sample_adequacy"];
    assert_eq!(sample["n"], 15);
    assert_eq!(sample["n_indep"], 2);
    assert_eq!(sample["origin_missing_entities"], 0);
    assert_eq!(signal(&report, "sample_adequacy_band"), "INSUFFICIENT");
    assert_eq!(exit(&output), 1);
}

#[test]
fn example_4_two_rosters_and_unresolved_names_give_an_interval() {
    let sandbox = Sandbox::new();
    // edgar lists funds 1-47; dira lists the same 47 plus fund 48.
    let roster = |last: u32| {
        let mut text = String::from("canon_fund_id\n");
        for fund in 1..=last {
            text.push_str(&format!("BDC-{fund:02}\n"));
        }
        text
    };
    let edgar = sandbox.write("edgar_bdcs_canon.csv", roster(47));
    let dira = sandbox.write("dira_bdcs_canon.csv", roster(48));
    // 44 funds resolved (1-44), 2 filings canon could not resolve. Each fund
    // holds 7.1105B, so 46 rows are 327.083B of a declared 340B (0.962009).
    let mut observed = String::from("canon_fund_id,canon_status,total_assets\n");
    for fund in 1..=44 {
        observed.push_str(&format!("BDC-{fund:02},resolved,7110500000\n"));
    }
    observed.push_str(",unresolved,7110500000\n,ambiguous,7110500000\n");
    let observed = sandbox.write("bdc_observed_canon.csv", observed);
    let spec = sandbox.write(
        "bdc_lookthrough.coverage.yaml",
        "schema_version: 1\nspec_id: bdc.lookthrough.v1\nclaim_type: inventory_list\ncolumns:\n  weight: total_assets\nthresholds:\n  universe:\n    complete_min: 0.98\n    partial_min: 0.70\n    over_coverage_max: 1.005\n    universe_agreement_min: 0.95\n",
    );
    let output = sandbox.run(&[
        &observed,
        "--spec",
        &spec,
        "--key",
        "canon_fund_id",
        "--canon-status-col",
        "canon_status",
        "--universe",
        &format!("edgar={edgar}"),
        "--universe",
        &format!("dira={dira}"),
        "--declared-total",
        "340000000000",
        "--json",
    ]);
    assert_eq!(exit(&output), 1, "{}", stdout(&output));
    let report = json(&output);
    assert_eq!(report["outcome"], "PARTIAL");
    assert_eq!(signal(&report, "universe_band"), "PARTIAL_KNOWN_MISSING");
    assert_eq!(signal(&report, "universe_agreement_band"), "AGREED");
    assert_eq!(
        signal(&report, "identity_resolution_band"),
        "UNRESOLVED_PRESENT"
    );

    let rosters = report["metrics"]["rosters"].as_array().unwrap();
    assert_eq!(rosters[0]["name"], "edgar");
    assert_eq!(rosters[0]["matched_entities"], 44);
    assert_eq!(rosters[0]["missing_entities"], 3);
    // [44/47, 46/47]
    assert_eq!(
        rosters[0]["entity_coverage_interval"],
        json!([0.93617, 0.978723])
    );
    assert_eq!(
        rosters[0]["missing_sample"],
        json!(["BDC-45", "BDC-46", "BDC-47"])
    );
    assert_eq!(rosters[1]["name"], "dira");
    // [44/48, 46/48]
    assert_eq!(
        rosters[1]["entity_coverage_interval"],
        json!([0.916667, 0.958333])
    );
    assert_eq!(rosters[1]["missing_entities"], 4);

    let pair = &report["metrics"]["universe_agreement"][0];
    assert_eq!(
        (pair["a"].as_str(), pair["b"].as_str()),
        (Some("edgar"), Some("dira"))
    );
    assert_eq!(pair["shared_entities"], 47);
    assert_eq!(pair["only_in_a"], 0);
    assert_eq!(pair["only_in_b"], 1);
    assert_eq!(pair["only_in_b_sample"], json!(["BDC-48"]));
    // 47 / 48
    assert_eq!(pair["jaccard"], 0.979167);

    let universe = &report["metrics"]["universe"];
    assert_eq!(universe["basis"], "roster+mass");
    // The lower of the two rosters governs the headline.
    assert_eq!(universe["governing_universe"], "dira");
    assert_eq!(universe["entity_coverage_ratio"], 0.916667);
    assert_eq!(universe["observed_mass"], "327083000000");
    assert_eq!(universe["mass_coverage_ratio"], 0.962009);
    assert_eq!(universe["unexplained_gap"], "12917000000");
    assert_eq!(universe["universe_agreement_jaccard"], 0.979167);

    let identity = &report["metrics"]["identity_resolution"];
    assert_eq!(identity["resolved_entities"], 44);
    assert_eq!(identity["unresolved_entities"], 1);
    assert_eq!(identity["ambiguous_entities"], 1);
    assert_eq!(report["inputs"]["universes"][1]["rows"], 48);
}

// ── Bands ───────────────────────────────────────────────────────────────

#[test]
fn no_denominator_is_unknown_universe_never_complete() {
    let sandbox = Sandbox::new();
    let observed = sandbox.write("o.csv", "id,v\na,1\nb,2\n");
    for (allow, outcome, code) in [(false, "INADEQUATE", 1), (true, "ADEQUATE", 0)] {
        let spec = sandbox.write(
            "spec.yaml",
            spec_yaml(
                "  key: id\n",
                &format!("  universe:\n    complete_min: 0.9\n    partial_min: 0.5\n    allow_unknown_universe: {allow}\n"),
            ),
        );
        let output = sandbox.run(&[&observed, "--spec", &spec, "--json"]);
        let report = json(&output);
        assert_eq!(signal(&report, "universe_band"), "UNKNOWN_UNIVERSE");
        assert_eq!(report["metrics"]["universe"]["basis"], "unknown");
        assert_eq!(
            report["metrics"]["universe"]["entity_coverage_ratio"],
            Value::Null
        );
        assert_eq!(report["outcome"], outcome);
        assert_eq!(exit(&output), code);
    }
    // A spec that says nothing about the universe does not allow it either.
    let silent = sandbox.write(
        "silent.yaml",
        "schema_version: 1\nspec_id: s\nclaim_type: exact_sum\ncolumns:\n  key: id\n",
    );
    let output = sandbox.run(&[&observed, "--spec", &silent, "--json"]);
    assert_eq!(json(&output)["outcome"], "INADEQUATE");
}

#[test]
fn roster_bands_turn_exactly_at_the_thresholds() {
    let sandbox = Sandbox::new();
    let mut roster = String::from("id\n");
    for id in 1..=100 {
        roster.push_str(&format!("{id:03}\n"));
    }
    let roster = sandbox.write("roster.csv", roster);
    let spec = sandbox.write("spec.yaml", spec_yaml("  key: id\n", UNIVERSE));
    for (observed_count, band, outcome) in [
        (100, "COMPLETE", "ADEQUATE"),
        (98, "COMPLETE", "ADEQUATE"),
        (97, "PARTIAL_KNOWN_MISSING", "PARTIAL"),
        (70, "PARTIAL_KNOWN_MISSING", "PARTIAL"),
        (69, "INSUFFICIENT", "INADEQUATE"),
    ] {
        let mut observed = String::from("id\n");
        for id in 1..=observed_count {
            observed.push_str(&format!("{id:03}\n"));
        }
        let observed = sandbox.write("observed.csv", observed);
        let output = sandbox.run(&[
            &observed,
            "--spec",
            &spec,
            "--universe",
            &format!("r={roster}"),
            "--json",
        ]);
        let report = json(&output);
        assert_eq!(signal(&report, "universe_band"), band, "{observed_count}");
        assert_eq!(report["outcome"], outcome, "{observed_count}");
    }
}

#[test]
fn extras_are_named_and_do_not_raise_coverage() {
    let sandbox = Sandbox::new();
    let observed = sandbox.write("o.csv", "id\na\nb\nzz\nyy\n");
    let roster = sandbox.write("r.csv", "id\na\nb\nc\nd\n");
    let spec = sandbox.write("spec.yaml", spec_yaml("  key: id\n", UNIVERSE));
    let output = sandbox.run(&[
        &observed,
        "--spec",
        &spec,
        "--universe",
        &format!("r={roster}"),
        "--json",
    ]);
    let report = json(&output);
    let roster = &report["metrics"]["rosters"][0];
    assert_eq!(roster["matched_entities"], 2);
    assert_eq!(roster["extra_entities"], 2);
    assert_eq!(roster["entity_coverage_ratio"], 0.5);
    assert_eq!(roster["extra_sample"], json!(["yy", "zz"]));
    assert_eq!(roster["missing_sample"], json!(["c", "d"]));
    assert_eq!(roster["band"], "INSUFFICIENT");
}

#[test]
fn rosters_that_disagree_are_conflicted() {
    let sandbox = Sandbox::new();
    let observed = sandbox.write("o.csv", "id\na\nb\nc\nd\n");
    let first = sandbox.write("first.csv", "id\na\nb\nc\nd\n");
    let second = sandbox.write("second.csv", "id\na\nb\nc\nd\ne\nf\n");
    let spec = sandbox.write("spec.yaml", spec_yaml("  key: id\n", UNIVERSE));
    let output = sandbox.run(&[
        &observed,
        "--spec",
        &spec,
        "--universe",
        &format!("first={first}"),
        "--universe",
        &format!("second={second}"),
        "--json",
    ]);
    let report = json(&output);
    // Jaccard 4/6 is below 0.95.
    assert_eq!(signal(&report, "universe_agreement_band"), "CONFLICTED");
    assert_eq!(
        report["metrics"]["universe"]["universe_agreement_jaccard"],
        0.666667
    );
    assert_eq!(
        report["metrics"]["universe"]["governing_universe"],
        "second"
    );
    assert_eq!(report["outcome"], "INADEQUATE");
}

#[test]
fn composite_keys_and_a_differently_named_universe_key() {
    let sandbox = Sandbox::new();
    let observed = sandbox.write("o.csv", "deal,loan\nD1,1\nD1,2\nD2,1\n");
    let roster = sandbox.write("r.csv", "deal_id,loan_no\nD1,1\nD1,2\nD2,1\nD2,2\n");
    let spec = sandbox.write("spec.yaml", spec_yaml("  key: [deal, loan]\n", UNIVERSE));
    let output = sandbox.run(&[
        &observed,
        "--spec",
        &spec,
        "--universe",
        &format!("r={roster}"),
        "--universe-key",
        "deal_id,loan_no",
        "--json",
    ]);
    let report = json(&output);
    assert_eq!(report["metrics"]["universe"]["matched_entities"], 3);
    // A composite key is an array of its cells, not a joined string.
    assert_eq!(report["missing_sample"], json!([["D2", "2"]]));
    assert_eq!(
        report["inputs"]["columns"]["universe_key"],
        json!(["deal_id", "loan_no"])
    );
}

#[test]
fn field_completeness_takes_the_worse_of_count_and_mass() {
    let sandbox = Sandbox::new();
    // 9 of 10 rows have a value (0.9 by count), but the row without one
    // holds 910 of 1000 by weight, so only 0.09 of the mass has a value.
    let mut observed = String::from("id,v,w\nbig,,910\n");
    for id in 1..=9 {
        observed.push_str(&format!("s{id},1.0,10\n"));
    }
    let observed = sandbox.write("o.csv", observed);
    let thresholds = "  universe:\n    complete_min: 0.9\n    partial_min: 0.5\n    allow_unknown_universe: true\n  field_completeness:\n    complete_min: 0.95\n    partial_min: 0.75\n";
    let weighted = sandbox.write(
        "weighted.yaml",
        spec_yaml("  key: id\n  value: v\n  weight: w\n", thresholds),
    );
    let report = json(&sandbox.run(&[&observed, "--spec", &weighted, "--json"]));
    let field = &report["metrics"]["field_completeness"];
    assert_eq!(field["non_null_count"], 9);
    assert_eq!(field["count_ratio"], 0.9);
    assert_eq!(field["mass_ratio"], 0.09);
    assert_eq!(signal(&report, "field_completeness_band"), "SPARSE");
    assert_eq!(report["outcome"], "INADEQUATE");
    // `n` counts only the entities that carry the value.
    assert_eq!(report["metrics"]["sample_adequacy"]["n"], 9);

    let unweighted = sandbox.write(
        "unweighted.yaml",
        spec_yaml("  key: id\n  value: v\n", thresholds),
    );
    let report = json(&sandbox.run(&[&observed, "--spec", &unweighted, "--json"]));
    assert_eq!(
        report["metrics"]["field_completeness"]["mass_ratio"],
        Value::Null
    );
    assert_eq!(signal(&report, "field_completeness_band"), "PARTIAL");
    assert_eq!(report["outcome"], "PARTIAL");
}

#[test]
fn no_row_carrying_the_value_is_a_finding_not_a_refusal() {
    let sandbox = Sandbox::new();
    // Three loans with balances 100, 200, 300 and no DSCR on any of them:
    // 0 of 3 by count, 0 of 600 by mass, n = 0.
    let observed = sandbox.write("o.csv", "id,v,w\na,,100\nb,,200\nc,,300\n");
    let thresholds = "  universe:\n    complete_min: 0.9\n    partial_min: 0.5\n    allow_unknown_universe: true\n  field_completeness:\n    complete_min: 0.95\n    partial_min: 0.75\n  sample_adequacy:\n    max_top_1_share: 0.9\n";
    let spec = sandbox.write(
        "s.yaml",
        spec_yaml("  key: id\n  value: v\n  weight: w\n", thresholds),
    );
    let output = sandbox.run(&[&observed, "--spec", &spec, "--json"]);
    assert_eq!(exit(&output), 1);
    let report = json(&output);
    let field = &report["metrics"]["field_completeness"];
    assert_eq!(field["non_null_count"], 0);
    assert_eq!(field["count_ratio"], 0.0);
    assert_eq!(field["mass_ratio"], 0.0);
    assert_eq!(signal(&report, "field_completeness_band"), "SPARSE");
    let sample = &report["metrics"]["sample_adequacy"];
    assert_eq!(sample["n"], 0);
    assert_eq!(sample["n_eff"], Value::Null);
    // No floor on n is named; an empty sample is INSUFFICIENT all the same.
    assert_eq!(signal(&report, "sample_adequacy_band"), "INSUFFICIENT");
    assert_eq!(report["outcome"], "INADEQUATE");

    // Weights that sum to zero still refuse, with or without a value column.
    let zero = sandbox.write("zero.csv", "id,v,w\na,,0\nb,,0\n");
    refused(&sandbox, &[&zero, "--spec", &spec], "E_ZERO_TOTAL_WEIGHT");
    let no_value = sandbox.write(
        "no_value.yaml",
        spec_yaml(
            "  key: id\n  weight: w\n",
            "  universe:\n    complete_min: 0.9\n    partial_min: 0.5\n    allow_unknown_universe: true\n",
        ),
    );
    refused(
        &sandbox,
        &[&zero, "--spec", &no_value],
        "E_ZERO_TOTAL_WEIGHT",
    );
}

#[test]
fn decoding_claim_ids_join_exactly_and_unknown_ancestry_adds_no_independence() {
    let sandbox = Sandbox::new();
    let spec = sandbox.write(
        "s.yaml",
        spec_yaml(
            "  key: id\n  decoding_claim_id: claim\n",
            "  universe:\n    complete_min: 0.9\n    partial_min: 0.5\n    allow_unknown_universe: true\n  sample_adequacy:\n    require_ancestry: true\n",
        ),
    );
    let ids = ['1', '2', '3', '4'].map(|digit| format!("sha256:{}", digit.to_string().repeat(64)));
    let claim = |id: &str, status: &str, origins: &[&str]| {
        json!({
            "event": "claim.v0", "claim_id": id,
            "source": { "kind": "repo_scan", "scanner": "test",
                "artifact_id": id, "locator": { "kind": "file_range", "value": "source.txt#L1" } },
            "subject": { "kind": "report", "id": "report" }, "property_type": "exists",
            "value": true, "confidence": 1.0,
            "context": { "period": "2026" },
            "ancestry": { "status": status, "origin_source_ids": origins },
        })
    };
    let claims = sandbox.write(
        "claims.jsonl",
        format!(
            "{}\n{}\n{}\n",
            claim(&ids[0], "known", &["source-a"]),
            claim(&ids[1], "known", &["source-a", "source-b"]),
            claim(&ids[2], "unknown", &["unverified"]),
        ),
    );
    let observed = sandbox.write(
        "observed.csv",
        format!(
            "id,claim\na,{}\nb,{}\nc,{}\nd,{}\ne,\n",
            ids[0], ids[1], ids[2], ids[3]
        ),
    );
    let output = sandbox.run(&[&observed, "--spec", &spec, "--decoding", &claims, "--json"]);
    let report = json(&output);
    let sample = &report["metrics"]["sample_adequacy"];
    assert_eq!(sample["n_indep"], 1);
    assert_eq!(sample["origin_missing_entities"], 3);
    assert_eq!(signal(&report, "sample_adequacy_band"), "INSUFFICIENT");
    assert_eq!(report["inputs"]["decoding"]["source"], claims);
    assert_eq!(report["inputs"]["columns"]["decoding_claim_id"], "claim");
    let malformed = sandbox.write("wrong.jsonl", "{\"event\":\"convergence.v0\"}\n");
    refused(
        &sandbox,
        &[&observed, "--spec", &spec, "--decoding", &malformed],
        "E_BAD_CELL",
    );
}

#[test]
fn required_ancestry_missing_on_a_row_is_insufficient() {
    let sandbox = Sandbox::new();
    let thresholds = "  universe:\n    complete_min: 0.9\n    partial_min: 0.5\n    allow_unknown_universe: true\n  sample_adequacy:\n    require_ancestry: true\n";
    let spec = sandbox.write(
        "s.yaml",
        spec_yaml("  key: id\n  value: v\n  origin: origin\n", thresholds),
    );
    let run = |name: &str, rows: &str| {
        let observed = sandbox.write(name, format!("id,v,origin\n{rows}"));
        let output = sandbox.run(&[&observed, "--spec", &spec, "--json"]);
        (exit(&output), json(&output))
    };

    // b carries a value and no origin.
    let (code, report) = run("one_blank.csv", "a,1,f1\nb,2,\nc,3,f3\n");
    assert_eq!(
        report["metrics"]["sample_adequacy"]["origin_missing_entities"], 1,
        "{report}"
    );
    assert_eq!(signal(&report, "sample_adequacy_band"), "INSUFFICIENT");
    assert_eq!(report["outcome"], "INADEQUATE");
    assert_eq!(code, 1);

    let (_, report) = run("all_blank.csv", "a,1,\nb,2,\nc,3,\n");
    assert_eq!(
        report["metrics"]["sample_adequacy"]["origin_missing_entities"],
        3
    );
    assert_eq!(signal(&report, "sample_adequacy_band"), "INSUFFICIENT");

    // Every value-bearing row has an origin; b has neither value nor origin
    // and is outside the sample.
    let (code, report) = run("complete.csv", "a,1,f1\nb,,\nc,3,f3\n");
    assert_eq!(
        report["metrics"]["sample_adequacy"]["origin_missing_entities"],
        0
    );
    assert_eq!(signal(&report, "sample_adequacy_band"), "ADEQUATE");
    assert_eq!(report["outcome"], "ADEQUATE");
    assert_eq!(code, 0);

    // Without require_ancestry a blank origin does not lower the band.
    let lax = sandbox.write(
        "lax.yaml",
        spec_yaml(
            "  key: id\n  value: v\n  origin: origin\n",
            "  universe:\n    complete_min: 0.9\n    partial_min: 0.5\n    allow_unknown_universe: true\n  sample_adequacy:\n    min_n_thin: 1\n    require_ancestry: false\n",
        ),
    );
    let observed = sandbox.write("lax.csv", "id,v,origin\na,1,f1\nb,2,\n");
    let report = json(&sandbox.run(&[&observed, "--spec", &lax, "--json"]));
    assert_eq!(signal(&report, "sample_adequacy_band"), "ADEQUATE");
}

#[test]
fn sample_bands_follow_n_and_n_eff() {
    let sandbox = Sandbox::new();
    let thresholds = "  universe:\n    complete_min: 0.9\n    partial_min: 0.5\n    allow_unknown_universe: true\n  sample_adequacy:\n    min_n_adequate: 30\n    min_n_thin: 10\n    min_n_eff_adequate: 15.0\n    min_n_eff_thin: 5.0\n";
    let spec = sandbox.write(
        "spec.yaml",
        spec_yaml("  key: id\n  weight: w\n", thresholds),
    );
    for (rows, band, code) in [
        (9, "INSUFFICIENT", 1),
        (10, "THIN_SAMPLE", 1),
        (29, "THIN_SAMPLE", 1),
        (30, "ADEQUATE", 0),
    ] {
        let mut observed = String::from("id,w\n");
        for id in 0..rows {
            observed.push_str(&format!("{id},5\n"));
        }
        let observed = sandbox.write("o.csv", observed);
        let output = sandbox.run(&[&observed, "--spec", &spec, "--json"]);
        let report = json(&output);
        assert_eq!(signal(&report, "sample_adequacy_band"), band, "{rows}");
        // Equal weights: n_eff is n.
        assert_eq!(
            report["metrics"]["sample_adequacy"]["n_eff"],
            f64::from(rows)
        );
        assert_eq!(exit(&output), code);
    }
}

#[test]
fn rows_with_no_origin_are_one_group_not_independent_observations() {
    let sandbox = Sandbox::new();
    // a-b share f1; c-d share f2 and d also cites f1, joining both groups;
    // e and f have no origin; g stands alone on f9.
    let observed = sandbox.write(
        "o.csv",
        "id,origin\na,f1\nb,f1\nc,f2\nd,f2;f1\ne,\nf,\ng,f9\n",
    );
    let spec = sandbox.write(
        "spec.yaml",
        spec_yaml(
            "  key: id\n  origin: origin\n",
            "  universe:\n    complete_min: 0.9\n    partial_min: 0.5\n    allow_unknown_universe: true\n  sample_adequacy:\n    min_n_indep_adequate: 3\n",
        ),
    );
    let report = json(&sandbox.run(&[&observed, "--spec", &spec, "--json"]));
    let sample = &report["metrics"]["sample_adequacy"];
    assert_eq!(sample["n"], 7);
    assert_eq!(sample["n_indep"], 3);
    assert_eq!(sample["origin_missing_entities"], 2);
    assert_eq!(signal(&report, "sample_adequacy_band"), "ADEQUATE");
}

#[test]
fn exact_stratum_scope_preserves_pack_identity_and_checks_observed_rows() {
    let sandbox = Sandbox::new();
    let mut rows = String::from("id,asset_bucket\n");
    for (kind, count) in [("RMBS", 40), ("CMBS", 20), ("Auto", 7), ("Other", 25)] {
        for index in 1..=count {
            rows.push_str(&format!("{kind}-{index},{kind}\n"));
        }
    }
    let (pack, manifest) = sealed_pack(&sandbox, &[("filings.csv", rows.as_bytes())]);
    let observed = sandbox.write(
        "observed.csv",
        format!(
            "id\n{}",
            (1..=18).map(|i| format!("CMBS-{i}\n")).collect::<String>()
        ),
    );
    let spec = sandbox.write("scope.yaml", spec_yaml(
        "  key: id\n  stratify_by: asset_bucket\n  stratum_filter: [CMBS]\n",
        "  universe:\n    complete_min: 1\n    partial_min: 0.5\n  stratum_balance:\n    min_stratum_coverage: 0.5\n",
    ));
    let roster = format!("sec={pack}#filings.csv");
    let args = [
        observed.as_str(),
        "--spec",
        &spec,
        "--universe",
        &roster,
        "--no-witness",
    ];
    let output = sandbox.run(&[&args[..], &["--json"]].concat());
    assert_eq!(exit(&output), 1, "{}", stdout(&output));
    let report = json(&output);
    assert_eq!(report["inputs"]["stratum_filter"], json!(["CMBS"]));
    let input = &report["inputs"]["universes"][0];
    assert_eq!(input["rows"], 92);
    assert_eq!(input["pack"]["pack_id"], manifest["pack_id"]);
    assert_eq!(input["pack"]["member"], "filings.csv");
    assert_eq!(
        input["content_hash"],
        cmdrvl_core::hash::hash_bytes(cmdrvl_core::hash::Algorithm::Sha256, rows.as_bytes())
    );
    assert_eq!(
        report["metrics"]["universe"]["claimed_universe_entities"],
        20
    );
    assert_eq!(report["metrics"]["universe"]["matched_entities"], 18);
    assert_eq!(report["metrics"]["universe"]["entity_coverage_ratio"], 0.9);
    assert_eq!(signal(&report, "universe_band"), "PARTIAL_KNOWN_MISSING");
    assert!(stdout(&sandbox.run(&args)).contains("scope (asset_bucket): [\"CMBS\"]"));

    let union = json(
        &sandbox.run(
            &[
                &args[..],
                &[
                    "--stratum",
                    "RMBS",
                    "--stratum",
                    "CMBS",
                    "--stratum",
                    "RMBS",
                    "--json",
                ],
            ]
            .concat(),
        ),
    );
    assert_eq!(union["inputs"]["stratum_filter"], json!(["CMBS", "RMBS"]));
    assert_eq!(
        union["metrics"]["universe"]["claimed_universe_entities"],
        60
    );
    assert_eq!(signal(&union, "stratum_balance_band"), "STRATUM_MISSING");
    let typo = sandbox.run(&[&args[..], &["--stratum", "cmbs", "--json"]].concat());
    assert_eq!(exit(&typo), 2);
    assert_eq!(json(&typo)["refusal"]["code"], "E_EMPTY_INPUT");

    sandbox.write("observed.csv", "id\nCMBS-1\nRMBS-1\n");
    let extra = json(&sandbox.run(&[&args[..], &["--json"]].concat()));
    assert_eq!(extra["metrics"]["universe"]["extra_entities"], 1);
    sandbox.write(
        "observed.csv",
        "id,asset_bucket\nCMBS-1,CMBS\nRMBS-1,RMBS\n",
    );
    let leakage = sandbox.run(&[&args[..], &["--json"]].concat());
    assert_eq!(exit(&leakage), 2);
    assert_eq!(json(&leakage)["refusal"]["code"], "E_BAD_CELL");
}

#[test]
fn a_stratum_with_no_coverage_is_missing_even_when_overall_coverage_is_high() {
    let sandbox = Sandbox::new();
    let mut roster = String::from("id,vintage\n");
    let mut observed = String::from("id,vintage\n");
    for id in 1..=90 {
        roster.push_str(&format!("{id:03},2021\n"));
        observed.push_str(&format!("{id:03},2021\n"));
    }
    for id in 91..=100 {
        roster.push_str(&format!("{id:03},2019\n"));
    }
    let roster = sandbox.write("r.csv", roster);
    let thresholds = "  universe:\n    complete_min: 0.9\n    partial_min: 0.5\n  stratum_balance:\n    min_stratum_coverage: 0.5\n";
    let spec = sandbox.write(
        "spec.yaml",
        spec_yaml("  key: id\n  stratify_by: vintage\n", thresholds),
    );
    let observed_path = sandbox.write("o.csv", &observed);
    let args = |observed: &str| {
        vec![
            observed.to_owned(),
            "--spec".to_owned(),
            spec.clone(),
            "--universe".to_owned(),
            format!("r={roster}"),
            "--json".to_owned(),
        ]
    };
    let run = |observed: &str| {
        let args = args(observed);
        json(&sandbox.run(&args.iter().map(String::as_str).collect::<Vec<_>>()))
    };

    let report = run(&observed_path);
    // 90% overall is COMPLETE by this spec, and still the 2019 vintage is absent.
    assert_eq!(signal(&report, "universe_band"), "COMPLETE");
    assert_eq!(signal(&report, "stratum_balance_band"), "STRATUM_MISSING");
    assert_eq!(report["outcome"], "INADEQUATE");
    let strata = &report["metrics"]["stratum_balance"];
    assert_eq!(strata["zero_coverage_strata"], 1);
    assert_eq!(
        strata["universes"][0]["strata"],
        json!([
            { "stratum": "2019", "universe_entities": 10, "matched_entities": 0, "coverage_ratio": 0.0 },
            { "stratum": "2021", "universe_entities": 90, "matched_entities": 90, "coverage_ratio": 1.0 },
        ])
    );

    // Four of the ten 2019 loans: present but below 0.5.
    let skewed = sandbox.write(
        "skewed.csv",
        format!("{observed}091,2019\n092,2019\n093,2019\n094,2019\n"),
    );
    assert_eq!(signal(&run(&skewed), "stratum_balance_band"), "SKEWED");
    // Five of ten meets the floor.
    let balanced = sandbox.write(
        "balanced.csv",
        format!("{observed}091,2019\n092,2019\n093,2019\n094,2019\n095,2019\n"),
    );
    let report = run(&balanced);
    assert_eq!(signal(&report, "stratum_balance_band"), "BALANCED");
    assert_eq!(report["outcome"], "ADEQUATE");

    // Without a roster, dropout cannot be seen: not evaluated, never balanced.
    let lone = sandbox.write(
        "lone.yaml",
        spec_yaml(
            "  key: id\n  stratify_by: vintage\n",
            "  universe:\n    complete_min: 0.9\n    partial_min: 0.5\n    allow_unknown_universe: true\n  stratum_balance:\n    min_stratum_coverage: 0.5\n",
        ),
    );
    let report = json(&sandbox.run(&[&observed_path, "--spec", &lone, "--json"]));
    assert_eq!(signal(&report, "stratum_balance_band"), "NOT_EVALUATED");
    assert_eq!(
        report["metrics"]["stratum_balance"]["zero_coverage_strata"],
        Value::Null
    );
    assert_eq!(
        report["metrics"]["stratum_balance"]["observed"][0]["observed_entities"],
        90
    );
}

// ── Determinism and formats ─────────────────────────────────────────────

#[test]
fn row_order_and_file_format_do_not_change_the_metrics() {
    let sandbox = Sandbox::new();
    let roster = sandbox.write("all_300_loans.csv", market_roster());
    let rows = [
        ("LN-0010", "1.2", "0.1", "resolved", "f1", "retail"),
        ("LN-0020", "1.3", "0.2", "resolved", "f2", "office"),
        ("LN-0030", "", "0.3", "resolved", "f1;f3", "office"),
        ("LN-0040", "1.5", "0.7", "unresolved", "", "multifamily"),
        ("ZZ-9999", "0.9", "1e2", "resolved", "f4", "retail"),
    ];
    let csv = |order: &[usize]| {
        let mut text = String::from(
            "canon_loan_id,dscr,current_balance,canon_resolution_status,origin_filing_ids,property_type\n",
        );
        for &row in order {
            let (id, dscr, balance, status, origin, kind) = rows[row];
            text.push_str(&format!("{id},{dscr},{balance},{status},{origin},{kind}\n"));
        }
        text
    };
    let jsonl: String = rows
        .iter()
        .map(|(id, dscr, balance, status, origin, kind)| {
            let cell = |text: &str| if text.is_empty() { Value::Null } else { json!(text) };
            format!(
                "{}\n",
                json!({
                    "canon_loan_id": id, "dscr": cell(dscr), "current_balance": balance,
                    "canon_resolution_status": status, "origin_filing_ids": cell(origin), "property_type": kind,
                })
            )
        })
        .collect();

    let run = |observed: &str| {
        let output = sandbox.run(&[
            observed,
            "--spec",
            MARKET_SPEC,
            "--universe",
            &format!("market={roster}"),
            "--json",
        ]);
        let report = json(&output);
        (
            report["metrics"].clone(),
            report["policy_signals"].clone(),
            report["missing_sample"].clone(),
        )
    };
    let forward = run(&sandbox.write("forward.csv", csv(&[0, 1, 2, 3, 4])));
    // 0.1 + 0.2 + 0.3 + 0.7 + 100 summed in floats depends on the order; here it must not.
    assert_eq!(forward.0["universe"]["observed_mass"], "101.3");
    assert_eq!(
        forward,
        run(&sandbox.write("reverse.csv", csv(&[4, 3, 2, 1, 0])))
    );
    assert_eq!(
        forward,
        run(&sandbox.write("mixed.csv", csv(&[2, 4, 0, 3, 1])))
    );
    assert_eq!(forward, run(&sandbox.write("rows.jsonl", jsonl)));
}

#[test]
fn the_same_inputs_give_the_same_bytes() {
    let sandbox = Sandbox::new();
    let args = [
        NOTES,
        "--spec",
        PARI_PASSU_SPEC,
        "--declared-total",
        "450000000",
        "--json",
    ];
    let first = sandbox.run(&args);
    let second = sandbox.run(&args);
    assert_eq!(first.stdout, second.stdout);
    // The spec is identified by the SHA-256 of its raw bytes.
    let report = json(&first);
    let expected = Command::new("shasum")
        .args(["-a", "256", PARI_PASSU_SPEC])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| stdout(&output));
    if let Some(expected) = expected {
        let digest = expected.split_whitespace().next().unwrap().to_owned();
        assert_eq!(report["spec"]["sha256"], format!("sha256:{digest}"));
    }
    assert_eq!(report["spec"]["sha256"].as_str().unwrap().len(), 7 + 64);
}

// ── Refusals ────────────────────────────────────────────────────────────

/// Run with `--json`, expect a refusal with this code, return its detail.
fn refused(sandbox: &Sandbox, args: &[&str], code: &str) -> Value {
    let mut full: Vec<&str> = args.to_vec();
    full.push("--json");
    let output = sandbox.run(&full);
    let report = json(&output);
    assert_eq!(exit(&output), 2, "{}", stdout(&output));
    assert_eq!(report["outcome"], "REFUSAL");
    assert_eq!(report["refusal"]["code"], code, "{}", stdout(&output));
    assert_eq!(report["metrics"], Value::Null);
    assert_eq!(report["policy_signals"], json!({}));
    assert!(report["refusal"]["detail"]["hint"].is_string());
    report["refusal"]["detail"].clone()
}

#[test]
fn every_refusal_code_is_reachable_and_typed() {
    let sandbox = Sandbox::new();
    let mut seen = BTreeSet::new();
    let mut refuse = |args: &[&str], code: &'static str| {
        seen.insert(code);
        refused(&sandbox, args, code)
    };
    let weighted = sandbox.write(
        "weighted.yaml",
        spec_yaml(
            "  key: id\n  value: v\n  weight: w\n  canon_status: status\n  origin: origin\n",
            UNIVERSE,
        ),
    );
    let plain = sandbox.write("plain.yaml", spec_yaml("  key: id\n", UNIVERSE));
    let header = "id,v,w,status,origin\n";
    let good = sandbox.write(
        "good.csv",
        format!("{header}a,1,10,resolved,f1\nb,2,20,resolved,f2\n"),
    );

    // Grain: twelve monthly rows for one loan are not twelve loans.
    let duplicated = sandbox.write(
        "dup.csv",
        format!("{header}a,1,10,resolved,f1\nb,2,20,resolved,f2\na,3,30,resolved,f3\n"),
    );
    let detail = refuse(&[&duplicated, "--spec", &weighted], "E_DUPLICATE_KEY");
    assert_eq!(detail["key"], "a");
    assert_eq!(detail["rows"], json!([1, 3]));
    let duplicated_roster = sandbox.write("dup_roster.csv", "id\na\na\n");
    let detail = refuse(
        &[
            &good,
            "--spec",
            &weighted,
            "--universe",
            &format!("r={duplicated_roster}"),
        ],
        "E_DUPLICATE_KEY",
    );
    assert_eq!(detail["input"], "universe:r");

    let detail = refuse(
        &[&good, "--spec", &weighted, "--weight", "balance"],
        "E_MISSING_COLUMN",
    );
    assert_eq!(detail["role"], "weight");
    assert_eq!(detail["column"], "balance");
    assert_eq!(
        detail["available"],
        json!(["id", "v", "w", "status", "origin"])
    );
    let twice = sandbox.write("twice.csv", "id,id\na,b\n");
    let detail = refuse(&[&twice, "--spec", &plain], "E_MISSING_COLUMN");
    assert_eq!(detail["problem"], "more than one column has this name");

    let negative = sandbox.write("neg.csv", format!("{header}a,1,-10,resolved,f1\n"));
    assert_eq!(
        refuse(&[&negative, "--spec", &weighted], "E_NEGATIVE_WEIGHT")["row"],
        1
    );

    let weightless = sandbox.write(
        "zero.csv",
        format!("{header}a,1,0,resolved,f1\nb,,50,resolved,f2\n"),
    );
    refuse(&[&weightless, "--spec", &weighted], "E_ZERO_TOTAL_WEIGHT");

    for (name, row) in [
        ("nan_weight.csv", "a,1,NaN,resolved,f1"),
        ("inf_value.csv", "a,-Infinity,10,resolved,f1"),
    ] {
        let path = sandbox.write(name, format!("{header}{row}\n"));
        refuse(&[&path, "--spec", &weighted], "E_NON_FINITE_VALUE");
    }
    refuse(
        &[&good, "--spec", &weighted, "--declared-total", "inf"],
        "E_NON_FINITE_VALUE",
    );

    for (name, row, role) in [
        ("comma.csv", "a,1,\"1,000\",resolved,f1", "weight"),
        ("null_weight.csv", "a,1,,resolved,f1", "weight"),
        ("null_key.csv", ",1,10,resolved,f1", "key"),
        ("status.csv", "a,1,10,RESOLVED,f1", "canon_status"),
        ("origin.csv", "a,1,10,resolved,\"[1, 2]\"", "origin"),
    ] {
        let path = sandbox.write(name, format!("{header}{row}\n"));
        let detail = refuse(&[&path, "--spec", &weighted], "E_BAD_CELL");
        assert_eq!(detail["role"], role, "{name}");
        assert_eq!(detail["row"], 1, "{name}");
    }

    let empty = sandbox.write("empty.csv", header);
    refuse(&[&empty, "--spec", &weighted], "E_EMPTY_INPUT");
    let empty_roster = sandbox.write("empty_roster.csv", "id\n");
    refuse(
        &[
            &good,
            "--spec",
            &weighted,
            "--universe",
            &format!("r={empty_roster}"),
        ],
        "E_EMPTY_INPUT",
    );

    let binary = sandbox.write("binary.parquet", b"not a parquet file at all");
    let detail = refuse(&[&binary, "--spec", &weighted], "E_UNREADABLE_TABLE");
    assert!(detail["reader_code"].as_str().unwrap().starts_with("E_"));

    refuse(&["/nonexistent/observed.csv", "--spec", &weighted], "E_IO");
    refuse(&[&good, "--spec", "/nonexistent/spec.yaml"], "E_IO");

    let bad = sandbox.write(
        "bad.yaml",
        "schema_version: 1\nspec_id: x\nclaim_type: exact_sum\nthreshholds: {}\n",
    );
    refuse(&[&good, "--spec", &bad], "E_BAD_SPEC");
    // A spec that is well formed but does not cover what was bound.
    let no_universe = sandbox.write(
        "no_universe.yaml",
        "schema_version: 1\nspec_id: x\nclaim_type: exact_sum\ncolumns:\n  key: id\n  weight: w\n",
    );
    let detail = refuse(
        &[&good, "--spec", &no_universe, "--declared-total", "100"],
        "E_BAD_SPEC",
    );
    assert!(
        detail["problem"]
            .as_str()
            .unwrap()
            .contains("thresholds.universe")
    );
    let detail = refuse(
        &[&good, "--spec", &plain, "--declared-total", "100"],
        "E_BAD_SPEC",
    );
    assert!(
        detail["problem"]
            .as_str()
            .unwrap()
            .contains("weight column")
    );
    let detail = refuse(
        &[&good, "--spec", &plain, "--universe", "nopath"],
        "E_BAD_SPEC",
    );
    assert!(detail["problem"].as_str().unwrap().contains("NAME=PATH"));
    let no_key = sandbox.write(
        "no_key.yaml",
        "schema_version: 1\nspec_id: x\nclaim_type: exact_sum\n",
    );
    let detail = refuse(&[&good, "--spec", &no_key], "E_BAD_SPEC");
    assert!(detail["problem"].as_str().unwrap().contains("--key"));

    let declared = sandbox.write("declared.json", r#"{"declared_total": "100"}"#);
    refuse(
        &[
            &good,
            "--spec",
            &weighted,
            "--declared-total",
            "100",
            "--declared",
            &declared,
        ],
        "E_AMBIGUOUS_DENOMINATOR",
    );
    for total in ["0", "-5", "1,000", "lots"] {
        refuse(
            &[&good, "--spec", &weighted, "--declared-total", total],
            "E_BAD_DENOMINATOR",
        );
    }
    let fractional = sandbox.write("fractional.json", r#"{"declared_total": 100.5}"#);
    refuse(
        &[&good, "--spec", &weighted, "--declared", &fractional],
        "E_BAD_DENOMINATOR",
    );

    // Locks: a pinned file passes, a changed file drifts, an unlisted file is not locked.
    let sha256 = |path: &str| {
        let report = json(&sandbox.run(&[path, "--spec", &plain, "--json", "--no-witness"]));
        report["inputs"]["observed"]["content_hash"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let lock = |members: Value| {
        sandbox.write(
            "evidence.lock.json",
            json!({ "version": "lock.v0", "lock_hash": "sha256:abc", "members": members })
                .to_string(),
        )
    };
    let pinned = lock(json!([{ "path": "good.csv", "bytes_hash": sha256(&good) }]));
    let output = sandbox.run(&[&good, "--spec", &plain, "--lock", &pinned, "--json"]);
    let report = json(&output);
    assert_ne!(report["outcome"], "REFUSAL", "{}", stdout(&output));
    assert_eq!(
        report["inputs"]["locks"],
        json!([{ "lockfile": pinned, "lock_hash": "sha256:abc" }])
    );

    let other_file = sandbox.write("other.csv", "id\nq\n");
    let stale = lock(json!([{ "path": "good.csv", "bytes_hash": sha256(&other_file) }]));
    let detail = refuse(
        &[&good, "--spec", &plain, "--lock", &stale],
        "E_INPUT_DRIFT",
    );
    assert_eq!(detail["actual_hash"], sha256(&good));
    let other = lock(json!([{ "path": "something_else.csv", "bytes_hash": sha256(&good) }]));
    refuse(
        &[&good, "--spec", &plain, "--lock", &other],
        "E_INPUT_NOT_LOCKED",
    );
    // A lock that pins the observed file but not the bound roster still refuses.
    let roster = sandbox.write("roster.csv", "id\na\nb\n");
    let pinned = lock(json!([{ "path": "good.csv", "bytes_hash": sha256(&good) }]));
    let detail = refuse(
        &[
            &good,
            "--spec",
            &plain,
            "--lock",
            &pinned,
            "--universe",
            &format!("r={roster}"),
        ],
        "E_INPUT_NOT_LOCKED",
    );
    assert_eq!(detail["input"], "universe:r");
    let garbage = sandbox.write("garbage.lock.json", "{not json");
    assert_eq!(
        refuse(&[&good, "--spec", &plain, "--lock", &garbage], "E_IO")["input"],
        "lockfile"
    );

    // Every code the tool declares was produced above, and nothing else.
    let declared: BTreeSet<&str> = coverage::RefusalCode::ALL
        .iter()
        .map(|code| code.as_str())
        .collect();
    assert_eq!(seen, declared);
}

#[test]
fn a_declared_total_may_come_from_a_file() {
    let sandbox = Sandbox::new();
    for (name, contents) in [
        (
            "declared.json",
            r#"{"declared_total": "450000000.00", "source": "annex A-1"}"#,
        ),
        ("whole.json", r#"{"declared_total": 450000000}"#),
        ("declared.csv", "declared_total\n450000000\n"),
    ] {
        let declared = sandbox.write(name, contents);
        let output = sandbox.run(&[
            NOTES,
            "--spec",
            PARI_PASSU_SPEC,
            "--declared",
            &declared,
            "--json",
        ]);
        let report = json(&output);
        assert_eq!(report["inputs"]["declared_total"], "450000000", "{name}");
        assert_eq!(report["inputs"]["declared_source"]["source"], declared);
        assert_eq!(
            report["metrics"]["universe"]["unexplained_gap"],
            "140000000"
        );
    }
}

// ── Output routing ──────────────────────────────────────────────────────

#[test]
fn human_output_names_the_verdict_and_refusals_go_to_stderr() {
    let sandbox = Sandbox::new();
    let output = sandbox.run(&[
        NOTES,
        "--spec",
        PARI_PASSU_SPEC,
        "--declared-total",
        "450000000",
    ]);
    assert_eq!(exit(&output), 1);
    let text = stdout(&output);
    assert!(text.starts_with("COVERAGE\n\nPARTIAL\n"), "{text}");
    assert!(text.contains("Universe: PARTIAL_KNOWN_MISSING"));
    assert!(text.contains("mass: 310000000 of 450000000 declared (68.89%)"));
    assert!(text.contains("unexplained gap: 140000000"));
    assert!(stderr(&output).is_empty());

    let output = sandbox.run(&[NOTES, "--spec", PARI_PASSU_SPEC, "--declared-total", "0"]);
    assert_eq!(exit(&output), 2);
    assert!(stdout(&output).is_empty());
    let text = stderr(&output);
    assert!(
        text.starts_with("COVERAGE\n\nREFUSAL\n\nE_BAD_DENOMINATOR:"),
        "{text}"
    );
    assert!(text.contains("\nNext: "));
}

#[test]
fn out_writes_the_report_to_a_file_instead_of_stdout() {
    let sandbox = Sandbox::new();
    let path = sandbox.dir.path().join("coverage.report.json");
    let output = sandbox.run(&[
        NOTES,
        "--spec",
        PARI_PASSU_SPEC,
        "--declared-total",
        "450000000",
        "--json",
        "--out",
        &path.to_string_lossy(),
    ]);
    assert_eq!(exit(&output), 1);
    assert!(stdout(&output).is_empty());
    let report: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_matches_schema(&report);
    assert_eq!(report["outcome"], "PARTIAL");
}

#[test]
fn sample_missing_caps_the_named_keys_but_not_the_counts() {
    let sandbox = Sandbox::new();
    let observed = sandbox.write("o.csv", "canon_loan_id\nLN-0001\n");
    let roster = sandbox.write("r.csv", market_roster());
    let spec = sandbox.write("spec.yaml", spec_yaml("  key: canon_loan_id\n", UNIVERSE));
    for (limit, named) in [("0", 0), ("3", 3), ("1000", 299)] {
        let report = json(&sandbox.run(&[
            &observed,
            "--spec",
            &spec,
            "--universe",
            &format!("m={roster}"),
            "--sample-missing",
            limit,
            "--json",
        ]));
        assert_eq!(report["missing_sample"].as_array().unwrap().len(), named);
        assert_eq!(report["metrics"]["universe"]["missing_entities"], 299);
    }
}

#[test]
fn usage_errors_exit_2_on_stderr() {
    let sandbox = Sandbox::new();
    for args in [
        &[][..],
        &[NOTES][..],
        &["--spec", PARI_PASSU_SPEC][..],
        &[NOTES, "--spec", PARI_PASSU_SPEC, "--no-such-flag"][..],
        &[NOTES, "--spec", PARI_PASSU_SPEC, "--sample-missing", "many"][..],
    ] {
        let output = sandbox.run(args);
        assert_eq!(exit(&output), 2, "{args:?}");
        assert!(stdout(&output).is_empty(), "{args:?}");
        assert!(!stderr(&output).is_empty(), "{args:?}");
    }
    assert!(sandbox.ledger_records().is_empty());
}

// ── Witness ─────────────────────────────────────────────────────────────

#[test]
fn each_run_appends_one_chained_record() {
    let sandbox = Sandbox::new();
    let args = [
        NOTES,
        "--spec",
        PARI_PASSU_SPEC,
        "--declared-total",
        "450000000",
        "--json",
    ];
    let first = sandbox.run(&args);
    sandbox.run(&[NOTES, "--spec", "/nonexistent/spec.yaml", "--json"]);
    let records = sandbox.ledger_records();
    assert_eq!(records.len(), 2);

    let record = &records[0];
    assert_eq!(record["tool"], "coverage");
    assert_eq!(record["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(record["outcome"], "PARTIAL");
    assert_eq!(record["exit_code"], 1);
    assert_eq!(record["prev"], Value::Null);
    assert!(record["id"].as_str().unwrap().starts_with("blake3:"));
    // The spec and the observed file, by path and BLAKE3.
    let inputs = record["inputs"].as_array().unwrap();
    assert_eq!(inputs.len(), 2);
    assert_eq!(inputs[0]["path"], PARI_PASSU_SPEC);
    assert_eq!(inputs[1]["path"], NOTES);
    assert!(inputs[1]["hash"].as_str().unwrap().starts_with("blake3:"));
    assert_eq!(record["params"]["declared_total"], "450000000");
    assert_eq!(
        record["output_hash"],
        format!("blake3:{}", blake3_hex(&first.stdout))
    );

    assert_eq!(records[1]["outcome"], "REFUSAL");
    assert_eq!(records[1]["exit_code"], 2);
    assert_eq!(records[1]["prev"], record["id"]);
}

/// BLAKE3 through the same library the tool uses for the ledger.
fn blake3_hex(bytes: &[u8]) -> String {
    cmdrvl_core::hash::hash_bytes(cmdrvl_core::hash::Algorithm::Blake3, bytes)
        .trim_start_matches("blake3:")
        .to_owned()
}

#[test]
fn no_witness_leaves_no_ledger_and_the_same_result() {
    let sandbox = Sandbox::new();
    let args = [
        NOTES,
        "--spec",
        PARI_PASSU_SPEC,
        "--declared-total",
        "450000000",
        "--json",
    ];
    let recorded = sandbox.run(&args);
    std::fs::remove_file(sandbox.ledger()).unwrap();
    let mut quiet_args = args.to_vec();
    quiet_args.push("--no-witness");
    let quiet = sandbox.run(&quiet_args);
    assert!(!sandbox.ledger().exists());
    assert_eq!(recorded.stdout, quiet.stdout);
    assert_eq!(exit(&recorded), exit(&quiet));
}

#[test]
fn a_witness_failure_changes_neither_output_nor_exit_code() {
    let sandbox = Sandbox::new();
    let args = [
        NOTES,
        "--spec",
        PARI_PASSU_SPEC,
        "--declared-total",
        "450000000",
        "--json",
    ];
    let normal = sandbox.run(&args);
    // A ledger path under a regular file cannot be created.
    let blocker = sandbox.write("blocker", b"file");
    let output = sandbox
        .command()
        .env("EPISTEMIC_WITNESS", format!("{blocker}/witness.jsonl"))
        .args(args)
        .output()
        .unwrap();
    assert_eq!(output.stdout, normal.stdout);
    assert_eq!(exit(&output), 1);
    assert!(stderr(&output).starts_with("coverage: witness:"));
}

#[test]
fn witness_timestamps_follow_source_date_epoch_and_queries_read_the_ledger() {
    let sandbox = Sandbox::new();
    let output = sandbox
        .command()
        .env("SOURCE_DATE_EPOCH", "1700000000")
        .args([
            NOTES,
            "--spec",
            PARI_PASSU_SPEC,
            "--declared-total",
            "450000000",
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(exit(&output), 1);
    assert_eq!(sandbox.ledger_records()[0]["ts"], "2023-11-14T22:13:20Z");

    let count = sandbox.run(&["witness", "count", "--tool", "coverage", "--json"]);
    assert_eq!(
        serde_json::from_slice::<Value>(&count.stdout).unwrap(),
        json!({ "count": 1 })
    );
    let last: Value =
        serde_json::from_slice(&sandbox.run(&["witness", "last", "--json"]).stdout).unwrap();
    assert_eq!(last["outcome"], "PARTIAL");
    let query = sandbox.run(&["witness", "query", "--outcome", "ADEQUATE", "--json"]);
    assert_eq!(exit(&query), 0);
    assert_eq!(stdout(&query).trim(), "[]");
}

// ── Discovery surfaces ──────────────────────────────────────────────────

#[test]
fn discovery_surfaces_are_read_only_and_consistent() {
    let sandbox = Sandbox::new();
    let describe = sandbox.run(&["--describe"]);
    let capabilities = sandbox.run(&["capabilities", "--json"]);
    assert_eq!(exit(&describe), 0);
    assert_eq!(describe.stdout, capabilities.stdout);
    let contract: Value = serde_json::from_slice(&describe.stdout).unwrap();
    assert_eq!(contract["name"], "coverage");
    assert_eq!(contract["tool_version"], env!("CARGO_PKG_VERSION"));

    assert_eq!(
        stdout(&sandbox.run(&["--version"])),
        format!("coverage {}\n", env!("CARGO_PKG_VERSION"))
    );
    for flag in ["--schema", "--input-schema"] {
        let output = sandbox.run(&[flag]);
        assert_eq!(exit(&output), 0);
        let schema: Value = serde_json::from_slice(&output.stdout).unwrap();
        jsonschema::validator_for(&schema).expect("schema compiles");
    }
    let guide = sandbox.run(&["robot-docs", "guide"]);
    assert_eq!(exit(&guide), 0);
    assert!(stdout(&guide).starts_with("# coverage robot-docs guide"));
    assert_eq!(guide.stdout, sandbox.run(&["doctor", "robot-docs"]).stdout);

    for args in [
        &["doctor", "--json"][..],
        &["doctor", "triage", "--json"],
        &["--robot-triage"],
        &["doctor", "capabilities", "--json"],
    ] {
        let output = sandbox.run(args);
        assert_eq!(exit(&output), 0, "{args:?}");
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["schema_version"], "cmdrvl.doctor.v1");
        assert_eq!(report["healthy"], true);
    }
    assert!(
        !sandbox.ledger().exists(),
        "discovery must not write the ledger"
    );
}

#[test]
fn the_spec_schema_accepts_the_shipped_specs_and_rejects_a_typo() {
    let schema: Value =
        serde_json::from_str(include_str!("../docs/coverage.spec.v0.schema.json")).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    for path in [MARKET_SPEC, PARI_PASSU_SPEC] {
        let spec: Value = serde_yaml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert!(validator.is_valid(&spec), "{path}");
    }
    let typo: Value = serde_yaml::from_str(
        "schema_version: 1\nspec_id: x\nclaim_type: exact_sum\nthresholds:\n  universe:\n    complete_min: 0.9\n    partial_minimum: 0.5\n",
    )
    .unwrap();
    assert!(!validator.is_valid(&typo));
}

#[test]
fn every_refusal_code_and_band_in_the_guide_and_contract_is_real() {
    let sandbox = Sandbox::new();
    let contract: Value = serde_json::from_slice(&sandbox.run(&["--describe"]).stdout).unwrap();
    let guide = stdout(&sandbox.run(&["robot-docs", "guide"]));
    let declared: BTreeSet<String> = contract["refusals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|refusal| refusal["code"].as_str().unwrap().to_owned())
        .collect();
    let real: BTreeSet<String> = coverage::RefusalCode::ALL
        .iter()
        .map(|code| code.as_str().to_owned())
        .collect();
    assert_eq!(declared, real);
    for code in &real {
        assert!(guide.contains(code.as_str()), "guide omits {code}");
    }
    // Anything in the guide that looks like a refusal code must be one.
    for word in guide.split(|c: char| !(c.is_ascii_uppercase() || c == '_')) {
        if word.starts_with("E_") {
            assert!(real.contains(word), "guide names unknown code {word}");
        }
    }

    use coverage::report::{
        AgreementBand, FieldBand, IdentityBand, SampleBand, StratumBand, UniverseBand,
    };
    let bands: [(&str, Vec<&str>); 6] = [
        (
            "universe_band",
            UniverseBand::ALL.iter().map(|band| band.as_str()).collect(),
        ),
        (
            "universe_agreement_band",
            AgreementBand::ALL
                .iter()
                .map(|band| band.as_str())
                .collect(),
        ),
        (
            "field_completeness_band",
            FieldBand::ALL.iter().map(|band| band.as_str()).collect(),
        ),
        (
            "sample_adequacy_band",
            SampleBand::ALL.iter().map(|band| band.as_str()).collect(),
        ),
        (
            "stratum_balance_band",
            StratumBand::ALL.iter().map(|band| band.as_str()).collect(),
        ),
        (
            "identity_resolution_band",
            IdentityBand::ALL.iter().map(|band| band.as_str()).collect(),
        ),
    ];
    let schema: Value = serde_json::from_slice(&sandbox.run(&["--schema"]).stdout).unwrap();
    for (name, values) in bands {
        assert_eq!(
            contract["capabilities"]["policy_signals"][name],
            json!(values),
            "{name} in operator.json"
        );
        assert_eq!(
            schema["properties"]["policy_signals"]["oneOf"][1]["properties"][name]["enum"],
            json!(values),
            "{name} in the report schema"
        );
        assert!(
            guide.contains(&format!("{name}: {}", values.join(" | "))),
            "{name} in the guide"
        );
    }
}

#[test]
fn doctor_reports_an_unusable_ledger_as_unhealthy_exit_1_and_fix_refuses() {
    let sandbox = Sandbox::new();
    let blocker = sandbox.write("blocker", b"file");
    let output = sandbox
        .command()
        .env("EPISTEMIC_WITNESS", format!("{blocker}/witness.jsonl"))
        .args(["doctor", "triage", "--json"])
        .output()
        .unwrap();
    assert_eq!(exit(&output), 1);
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["healthy"], false);
    assert!(!report["next_actions"].as_array().unwrap().is_empty());

    let fix = sandbox.run(&["doctor", "--fix"]);
    assert_eq!(exit(&fix), 2);
    assert!(stdout(&fix).is_empty());
    assert!(stderr(&fix).contains("read-only"));
}

#[test]
fn a_delimiter_can_be_forced_and_an_ambiguous_one_is_refused() {
    let sandbox = Sandbox::new();
    let spec = sandbox.write("spec.yaml", spec_yaml("  key: id\n", UNIVERSE));
    let roster = sandbox.write("r.csv", "id\na\nb\n");
    // Read with commas this is one column called `id;w`; with semicolons, two.
    let observed = sandbox.write("o.csv", "id;w\na;1\nb;2\n");
    let run = |extra: &[&str]| {
        let universe = format!("r={roster}");
        let mut args = vec![
            observed.as_str(),
            "--spec",
            &spec,
            "--universe",
            &universe,
            "--json",
        ];
        args.extend_from_slice(extra);
        sandbox.run(&args)
    };
    for delimiter in ["semicolon", ";", "0x3b"] {
        let report = json(&run(&["--delimiter", delimiter]));
        assert_eq!(
            report["metrics"]["universe"]["matched_entities"], 2,
            "{delimiter}"
        );
    }
    // Forcing the wrong delimiter does not find the key column.
    let report = json(&run(&["--delimiter", "pipe"]));
    assert_eq!(report["refusal"]["code"], "E_MISSING_COLUMN");
    assert_eq!(report["refusal"]["detail"]["available"], json!(["id;w"]));
    let output = run(&["--delimiter", "ab"]);
    assert_eq!(exit(&output), 2);
    assert!(stderr(&output).contains("--delimiter"));

    // Commas and semicolons both split this file into two columns.
    let ambiguous = sandbox.write("ambiguous.csv", "a,b;c\n1,2;3\n4,5;6\n");
    let output = sandbox.run(&[&ambiguous, "--spec", &spec, "--json"]);
    let report = json(&output);
    assert_eq!(report["refusal"]["code"], "E_UNREADABLE_TABLE");
    assert_eq!(report["refusal"]["detail"]["reader_code"], "E_DIALECT");
}

#[test]
fn an_unresolved_record_is_not_matched_even_when_its_key_looks_right() {
    let sandbox = Sandbox::new();
    let roster = sandbox.write("r.csv", "id\na\nb\nc\nd\n");
    // `c` carries a key that is in the roster, but canon has not settled it.
    let observed = sandbox.write("o.csv", "id,status\na,resolved\nb,resolved\nc,unresolved\n");
    let spec = sandbox.write(
        "spec.yaml",
        spec_yaml("  key: id\n  canon_status: status\n", UNIVERSE),
    );
    let report = json(&sandbox.run(&[
        &observed,
        "--spec",
        &spec,
        "--universe",
        &format!("r={roster}"),
        "--json",
    ]));
    let roster = &report["metrics"]["rosters"][0];
    assert_eq!(roster["matched_entities"], 2);
    assert_eq!(roster["extra_entities"], 0);
    // Confirmed 2/4; at most 3/4 if the unresolved record is a missing one.
    assert_eq!(roster["entity_coverage_interval"], json!([0.5, 0.75]));
    assert_eq!(roster["missing_sample"], json!(["c", "d"]));
    assert_eq!(
        signal(&report, "identity_resolution_band"),
        "UNRESOLVED_PRESENT"
    );
    assert_eq!(report["metrics"]["universe"]["observed_entities"], 3);
}
