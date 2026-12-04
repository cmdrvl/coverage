#![cfg(feature = "cli")]

use std::{fs, process::Command};

use coverage::memory::{CsvInput, CsvOptions, CsvRequest, CsvUniverse, evaluate_csv_bytes};
use serde_json::Value;

const MASS_SPEC: &[u8] = include_bytes!("fixtures/pari_passu_whole_loan.coverage.yaml");
const NOTES: &[u8] = include_bytes!("fixtures/observed_notes.csv");
const SAMPLE_SPEC: &[u8] = b"schema_version: 1
spec_id: market
claim_type: inventory_list
columns:
  key: id
  origin: origin
thresholds:
  universe:
    complete_min: 0.95
    partial_min: 0.5
  sample_adequacy:
    min_n_indep_adequate: 1
";

#[test]
fn native_cli_and_portable_csv_reports_match_byte_for_byte() {
    for (spec, observed, roster, total, outcome, band) in [
        (
            MASS_SPEC,
            NOTES,
            None,
            Some("310000000"),
            "ADEQUATE",
            Some("COMPLETE"),
        ),
        (
            MASS_SPEC,
            NOTES,
            None,
            Some("450000000"),
            "PARTIAL",
            Some("PARTIAL_KNOWN_MISSING"),
        ),
        (
            MASS_SPEC,
            NOTES,
            None,
            Some("190000000"),
            "INADEQUATE",
            Some("OVER_COVERAGE"),
        ),
        (
            SAMPLE_SPEC,
            b"id,origin\na,filing1\nb,filing1\n".as_slice(),
            None,
            None,
            "INADEQUATE",
            Some("UNKNOWN_UNIVERSE"),
        ),
        (
            SAMPLE_SPEC,
            b"\xef\xbb\xbfid,origin\r\n\"a,b\",\"origin\"\"one\"\r\nc,\"origin\"\"one\"\r\n"
                .as_slice(),
            Some(b"id\n\"a,b\"\nc\nd\n".as_slice()),
            None,
            "PARTIAL",
            Some("PARTIAL_KNOWN_MISSING"),
        ),
        (
            SAMPLE_SPEC,
            b"id,origin\na,f1\na,f2\n".as_slice(),
            None,
            None,
            "REFUSAL",
            None,
        ),
        (
            SAMPLE_SPEC,
            b"id,origin\n".as_slice(),
            None,
            None,
            "REFUSAL",
            None,
        ),
    ] {
        let scratch = tempfile::tempdir().unwrap();
        let obs = scratch.path().join("observed.csv");
        let spec_path = scratch.path().join("spec.yaml");
        let roster_path = scratch.path().join("roster.csv");
        fs::write(&obs, observed).unwrap();
        fs::write(&spec_path, spec).unwrap();
        let mut cli = Command::new(env!("CARGO_BIN_EXE_coverage"));
        cli.env("HOME", scratch.path())
            .env("EPISTEMIC_WITNESS", scratch.path().join("ledger.jsonl"))
            .arg(&obs)
            .arg("--spec")
            .arg(&spec_path)
            .args(["--json", "--no-witness"]);
        let mut universes = Vec::new();
        let roster_label = roster_path.to_string_lossy();
        if let Some(roster) = roster {
            fs::write(&roster_path, roster).unwrap();
            cli.arg("--universe").arg(format!("claimed={roster_label}"));
            universes.push(CsvUniverse {
                name: "claimed",
                input: CsvInput {
                    source: &roster_label,
                    bytes: roster,
                },
            });
        }
        if let Some(total) = total {
            cli.args(["--declared-total", total]);
        }
        let portable = evaluate_csv_bytes(&CsvRequest {
            observed: CsvInput {
                source: &obs.to_string_lossy(),
                bytes: observed,
            },
            spec,
            universes: &universes,
            options: CsvOptions {
                declared_total: total,
                ..CsvOptions::default()
            },
        });
        let output = cli.output().unwrap();
        assert_eq!(
            output.status.code(),
            Some(i32::from(portable.outcome.exit_code()))
        );
        assert!(
            output.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            output.stdout,
            format!("{}\n", serde_json::to_string(&portable).unwrap()).as_bytes()
        );
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["outcome"], outcome);
        if let Some(band) = band {
            assert_eq!(report["policy_signals"]["universe_band"], band);
        }
        if roster.is_some() {
            // Two distinct matched keys out of three, both sourced to one filing.
            assert_eq!(report["metrics"]["universe"]["matched_entities"], 2);
            assert_eq!(report["metrics"]["sample_adequacy"]["n_indep"], 1);
            assert_eq!(report["missing_sample"], serde_json::json!(["d"]));
        }
    }
}
