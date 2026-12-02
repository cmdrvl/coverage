//! Properties of the evaluation that must hold for any input, checked on
//! generated tables. These go through `coverage::evaluate` directly: no
//! files, no ledger.

use coverage::engine::{Cell, Request, Table, Universe, evaluate};
use coverage::spec::Spec;
use proptest::prelude::*;
use serde_json::Value;

const SPEC: &str = "\
schema_version: 1
spec_id: invariants.v1
claim_type: weighted_average
columns:
  key: id
  value: v
  weight: w
  canon_status: status
  origin: origin
  stratify_by: stratum
thresholds:
  universe:
    complete_min: 0.9
    partial_min: 0.5
    over_coverage_max: 1.01
    universe_agreement_min: 0.8
  field_completeness:
    complete_min: 0.9
    partial_min: 0.5
  sample_adequacy:
    min_n_adequate: 8
    min_n_thin: 3
    min_n_eff_adequate: 4
    min_n_eff_thin: 2
    min_n_indep_adequate: 4
    min_n_indep_thin: 2
    max_top_1_share: 0.6
  stratum_balance:
    min_stratum_coverage: 0.5
";

#[derive(Debug, Clone)]
struct Row {
    has_value: bool,
    /// Weight in hundredths, so sums in floats would drift.
    cents: u32,
    unresolved: bool,
    origins: Vec<u8>,
    stratum: u8,
}

fn rows() -> impl Strategy<Value = Vec<Row>> {
    prop::collection::vec(
        (
            prop::bool::weighted(0.8),
            1u32..5_000_000,
            prop::bool::weighted(0.15),
            prop::collection::vec(0u8..6, 0..3),
            0u8..3,
        )
            .prop_map(|(has_value, cents, unresolved, origins, stratum)| Row {
                has_value,
                cents,
                unresolved,
                origins,
                stratum,
            }),
        1..40,
    )
}

fn cell(text: impl Into<String>) -> Cell {
    let text = text.into();
    (!text.is_empty()).then(|| text.into_bytes())
}

fn observed(rows: &[Row], order: &[usize], scale: u32) -> Table {
    let headers = ["id", "v", "w", "status", "origin", "stratum"]
        .iter()
        .map(|name| name.as_bytes().to_vec())
        .collect();
    let rows = order
        .iter()
        .map(|&index| {
            let row = &rows[index];
            let cents = u64::from(row.cents) * u64::from(scale);
            vec![
                cell(format!("E{index:03}")),
                cell(if row.has_value { "1.5" } else { "" }),
                cell(format!("{}.{:02}", cents / 100, cents % 100)),
                cell(if row.unresolved {
                    "unresolved"
                } else {
                    "resolved"
                }),
                cell(
                    row.origins
                        .iter()
                        .map(|origin| format!("f{origin}"))
                        .collect::<Vec<_>>()
                        .join("|"),
                ),
                cell(format!("s{}", row.stratum)),
            ]
        })
        .collect();
    Table { headers, rows }
}

/// A roster of the first `claimed` observed ids plus `absent` ids nobody
/// observed.
fn roster(name: &str, claimed: usize, absent: usize) -> Universe {
    let headers = vec![b"id".to_vec(), b"stratum".to_vec()];
    let rows = (0..claimed)
        .map(|index| {
            vec![
                cell(format!("E{index:03}")),
                cell(format!("s{}", index % 3)),
            ]
        })
        .chain((0..absent).map(|index| vec![cell(format!("X{index:03}")), cell("s9")]))
        .collect();
    Universe {
        name: name.to_owned(),
        table: Table { headers, rows },
    }
}

fn run(table: &Table, universes: &[Universe]) -> Value {
    let spec = Spec::parse(SPEC.as_bytes()).unwrap();
    let evaluation = evaluate(&Request {
        spec: &spec,
        columns: &spec.columns,
        universe_key: &[],
        observed: table,
        universes,
        declared_total: None,
        sample_limit: 1000,
    });
    match evaluation {
        Ok(evaluation) => serde_json::json!({
            "outcome": evaluation.outcome,
            "metrics": evaluation.metrics,
            "signals": evaluation.signals.to_map(),
            "missing": evaluation.missing_sample,
        }),
        Err(refusal) => serde_json::json!({ "refusal": refusal.code }),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    /// The report is a function of the set of rows, not their order.
    #[test]
    fn row_order_never_changes_the_result(
        rows in rows(),
        seed in any::<u64>(),
        claimed in 0usize..40,
        absent in 0usize..5,
    ) {
        let forward: Vec<usize> = (0..rows.len()).collect();
        let mut shuffled = forward.clone();
        // A deterministic shuffle from the seed.
        let mut state = seed | 1;
        for index in (1..shuffled.len()).rev() {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            shuffled.swap(index, (state >> 33) as usize % (index + 1));
        }
        let universes = [roster("a", claimed.min(rows.len()).max(1), absent), roster("b", rows.len(), 0)];
        prop_assert_eq!(
            run(&observed(&rows, &forward, 1), &universes),
            run(&observed(&rows, &shuffled, 1), &universes)
        );
    }

    /// Counts add up, ratios stay in range, and the effective and
    /// independent sample sizes never exceed the number of entities.
    #[test]
    fn metrics_stay_within_their_bounds(rows in rows(), claimed in 1usize..40, absent in 0usize..5) {
        let order: Vec<usize> = (0..rows.len()).collect();
        let universes = [roster("a", claimed.min(rows.len()), absent)];
        let report = run(&observed(&rows, &order, 1), &universes);
        // Every generated weight is positive, so nothing here can refuse.
        prop_assert!(report.get("refusal").is_none(), "refused: {}", report);
        let metrics = &report["metrics"];
        let number = |value: &Value| value.as_f64().unwrap();

        let roster = &metrics["rosters"][0];
        let (claimed_total, matched, missing) = (
            roster["claimed_universe_entities"].as_u64().unwrap(),
            roster["matched_entities"].as_u64().unwrap(),
            roster["missing_entities"].as_u64().unwrap(),
        );
        prop_assert_eq!(matched + missing, claimed_total);
        let resolved = rows.iter().filter(|row| !row.unresolved).count() as u64;
        prop_assert_eq!(matched + roster["extra_entities"].as_u64().unwrap(), resolved);
        prop_assert_eq!(roster["missing_sample"].as_array().unwrap().len() as u64, missing);
        let (low, high) = (
            number(&roster["entity_coverage_interval"][0]),
            number(&roster["entity_coverage_interval"][1]),
        );
        prop_assert!((0.0..=1.0).contains(&low) && low <= high && high <= 1.0);
        prop_assert_eq!(low, number(&roster["entity_coverage_ratio"]));
        // With nothing unresolved the interval is a point.
        if resolved == rows.len() as u64 {
            prop_assert_eq!(low, high);
        }

        let sample = &metrics["sample_adequacy"];
        let n = sample["n"].as_u64().unwrap();
        prop_assert_eq!(n, rows.iter().filter(|row| row.has_value).count() as u64);
        if n == 0 {
            // No row carries the value: an empty sample, not a refusal.
            prop_assert!(sample["n_eff"].is_null() && sample["top_1_weight_share"].is_null());
            prop_assert_eq!(sample["n_indep"].as_u64(), Some(0));
            prop_assert_eq!(number(&metrics["field_completeness"]["count_ratio"]), 0.0);
            prop_assert_eq!(number(&metrics["field_completeness"]["mass_ratio"]), 0.0);
            prop_assert_eq!(&report["signals"]["sample_adequacy_band"], "INSUFFICIENT");
            return Ok(());
        }
        let n_eff = number(&sample["n_eff"]);
        prop_assert!(n_eff >= 1.0 && n_eff <= n as f64 + 1e-6, "n_eff {} for n {}", n_eff, n);
        let n_indep = sample["n_indep"].as_u64().unwrap();
        prop_assert!(n_indep >= 1 && n_indep <= n);
        let (top_1, top_3) = (number(&sample["top_1_weight_share"]), number(&sample["top_3_weight_share"]));
        prop_assert!(top_1 > 0.0 && top_1 <= top_3 && top_3 <= 1.0);
        // One entity's share cannot be below an equal split.
        prop_assert!(top_1 + 1e-6 >= 1.0 / n as f64);

        let field = &metrics["field_completeness"];
        prop_assert_eq!(number(&field["count_ratio"]) == 1.0, n == rows.len() as u64);

        // Every stratum's matched count is within its size, and they add up.
        let strata = metrics["stratum_balance"]["universes"][0]["strata"].as_array().unwrap();
        let mut total = 0;
        for stratum in strata {
            let (size, hit) = (
                stratum["universe_entities"].as_u64().unwrap(),
                stratum["matched_entities"].as_u64().unwrap(),
            );
            prop_assert!(hit <= size);
            total += hit;
        }
        prop_assert_eq!(total, matched);
    }

    /// Restating every balance in different units (dollars to hundreds of
    /// dollars) changes the mass and nothing about the shape of the sample.
    #[test]
    fn scaling_every_weight_leaves_shape_and_bands_alone(rows in rows(), scale in 2u32..1000) {
        let order: Vec<usize> = (0..rows.len()).collect();
        let base = run(&observed(&rows, &order, 1), &[]);
        let scaled = run(&observed(&rows, &order, scale), &[]);
        prop_assert_eq!(&base["signals"], &scaled["signals"]);
        prop_assert_eq!(&base["outcome"], &scaled["outcome"]);
        prop_assert_eq!(&base["metrics"]["sample_adequacy"], &scaled["metrics"]["sample_adequacy"]);
        prop_assert_eq!(&base["metrics"]["field_completeness"], &scaled["metrics"]["field_completeness"]);
    }

    /// Adding a row that shares an origin with an existing row never adds an
    /// independent observation.
    #[test]
    fn an_echo_of_an_existing_origin_adds_no_independence(rows in rows()) {
        let Some(source) = rows.iter().find(|row| row.has_value && !row.origins.is_empty()).cloned() else {
            return Ok(());
        };
        let order: Vec<usize> = (0..rows.len()).collect();
        let before = run(&observed(&rows, &order, 1), &[]);
        let mut echoed = rows.clone();
        echoed.push(Row { origins: vec![source.origins[0]], has_value: true, ..source });
        let order: Vec<usize> = (0..echoed.len()).collect();
        let after = run(&observed(&echoed, &order, 1), &[]);
        let n = |report: &Value, field: &str| report["metrics"]["sample_adequacy"][field].as_u64().unwrap();
        prop_assert_eq!(n(&after, "n"), n(&before, "n") + 1);
        prop_assert_eq!(n(&after, "n_indep"), n(&before, "n_indep"));
    }
}
