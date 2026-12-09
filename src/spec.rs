//! `coverage.spec.v0`: the sufficiency standard a run is judged against.
//!
//! A spec is YAML that a person reviews. It names the columns and the
//! thresholds. Each `thresholds` section that is present is evaluated; a
//! section that is absent leaves its band at `NOT_APPLICABLE` /
//! `NOT_EVALUATED`.

use cmdrvl_core::exact_decimal::ExactDecimal;
use serde::Deserialize;
use serde_json::json;

use crate::decimal::parse_number;
use crate::refusal::{Refusal, RefusalCode, refuse};

pub const CLAIM_TYPES: [&str; 4] = [
    "exact_sum",
    "weighted_average",
    "market_estimate",
    "inventory_list",
];

#[derive(Debug, Clone)]
pub struct Spec {
    pub spec_id: String,
    pub claim_type: String,
    pub columns: Columns,
    pub universe: Option<UniverseThresholds>,
    pub field_completeness: Option<FieldThresholds>,
    pub sample_adequacy: Option<SampleThresholds>,
    pub stratum_balance: Option<StratumThresholds>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Columns {
    pub key: Vec<String>,
    pub value: Option<String>,
    pub weight: Option<String>,
    pub sum: Option<String>,
    pub canon_status: Option<String>,
    pub origin: Option<String>,
    pub decoding_claim_id: Option<String>,
    pub stratify_by: Option<String>,
    pub stratum_filter: Vec<String>,
}

impl Columns {
    pub(crate) fn sorted_strata(&self) -> Vec<String> {
        let mut strata = self.stratum_filter.clone();
        strata.sort();
        strata.dedup();
        strata
    }
}

#[derive(Debug, Clone)]
pub struct UniverseThresholds {
    pub complete_min: ExactDecimal,
    pub partial_min: ExactDecimal,
    pub over_coverage_max: Option<ExactDecimal>,
    pub universe_agreement_min: Option<ExactDecimal>,
    pub allow_unknown_universe: bool,
}

#[derive(Debug, Clone)]
pub struct FieldThresholds {
    pub complete_min: ExactDecimal,
    pub partial_min: ExactDecimal,
}

#[derive(Debug, Clone)]
pub struct SampleThresholds {
    pub min_n_adequate: Option<u64>,
    pub min_n_thin: Option<u64>,
    pub min_n_eff_adequate: Option<ExactDecimal>,
    pub min_n_eff_thin: Option<ExactDecimal>,
    pub min_n_indep_adequate: Option<u64>,
    pub min_n_indep_thin: Option<u64>,
    pub max_top_1_share: Option<ExactDecimal>,
    pub require_ancestry: bool,
}

impl SampleThresholds {
    pub fn needs_weight(&self) -> bool {
        self.min_n_eff_adequate.is_some()
            || self.min_n_eff_thin.is_some()
            || self.max_top_1_share.is_some()
    }

    pub fn needs_origin(&self) -> bool {
        self.require_ancestry
            || self.min_n_indep_adequate.is_some()
            || self.min_n_indep_thin.is_some()
    }
}

#[derive(Debug, Clone)]
pub struct StratumThresholds {
    pub min_stratum_coverage: ExactDecimal,
}

// ── The file as written ────────────────────────────────────────────────

/// A YAML number or a quoted number. Kept as the text YAML printed so the
/// threshold is the decimal the author wrote, not a rounded binary float.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum RawNumber {
    Number(serde_yaml::Number),
    Text(String),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSpec {
    schema_version: u64,
    spec_id: String,
    claim_type: String,
    #[serde(default)]
    #[allow(dead_code)]
    description: Option<String>,
    #[serde(default)]
    columns: RawColumns,
    #[serde(default)]
    thresholds: RawThresholds,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawColumns {
    key: Option<OneOrMany>,
    value: Option<String>,
    weight: Option<String>,
    sum: Option<String>,
    canon_status: Option<String>,
    origin: Option<String>,
    decoding_claim_id: Option<String>,
    stratify_by: Option<String>,
    #[serde(default)]
    stratum_filter: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawThresholds {
    universe: Option<RawUniverse>,
    field_completeness: Option<RawField>,
    sample_adequacy: Option<RawSample>,
    stratum_balance: Option<RawStratum>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawUniverse {
    complete_min: RawNumber,
    partial_min: RawNumber,
    over_coverage_max: Option<RawNumber>,
    universe_agreement_min: Option<RawNumber>,
    #[serde(default)]
    allow_unknown_universe: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawField {
    complete_min: RawNumber,
    partial_min: RawNumber,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSample {
    min_n_adequate: Option<u64>,
    min_n_thin: Option<u64>,
    min_n_eff_adequate: Option<RawNumber>,
    min_n_eff_thin: Option<RawNumber>,
    min_n_indep_adequate: Option<u64>,
    min_n_indep_thin: Option<u64>,
    max_top_1_share: Option<RawNumber>,
    #[serde(default)]
    require_ancestry: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStratum {
    min_stratum_coverage: RawNumber,
}

fn bad(problem: impl Into<String>) -> Refusal {
    refuse(RefusalCode::BadSpec, json!({ "problem": problem.into() }))
}

fn number(field: &str, raw: &RawNumber) -> Result<ExactDecimal, Refusal> {
    let text = match raw {
        RawNumber::Number(number) => number.to_string(),
        RawNumber::Text(text) => text.clone(),
    };
    let value = parse_number(text.as_bytes())
        .map_err(|_| bad(format!("{field}: `{text}` is not a plain decimal number")))?;
    if value.is_negative() {
        return Err(bad(format!("{field} must not be negative")));
    }
    Ok(value)
}

fn optional(field: &str, raw: &Option<RawNumber>) -> Result<Option<ExactDecimal>, Refusal> {
    raw.as_ref().map(|raw| number(field, raw)).transpose()
}

fn one() -> ExactDecimal {
    ExactDecimal::parse("1").expect("1 is a decimal")
}

/// A share of a whole: within `[0, 1]`.
fn share(field: &str, raw: &RawNumber) -> Result<ExactDecimal, Refusal> {
    let value = number(field, raw)?;
    if value > one() {
        return Err(bad(format!("{field} must be between 0 and 1")));
    }
    Ok(value)
}

fn name(field: &str, raw: Option<String>) -> Result<Option<String>, Refusal> {
    match raw {
        Some(text) if text.is_empty() => Err(bad(format!("columns.{field} is empty"))),
        other => Ok(other),
    }
}

impl Spec {
    /// Parse and check the raw bytes of a spec file.
    pub fn parse(bytes: &[u8]) -> Result<Spec, Refusal> {
        let raw: RawSpec = serde_yaml::from_slice(bytes).map_err(|error| bad(error.to_string()))?;
        if raw.schema_version != 1 {
            return Err(bad(format!(
                "schema_version {} is not supported; this release reads schema_version 1",
                raw.schema_version
            )));
        }
        if raw.spec_id.trim().is_empty() {
            return Err(bad("spec_id is empty"));
        }
        if !CLAIM_TYPES.contains(&raw.claim_type.as_str()) {
            return Err(bad(format!(
                "claim_type `{}` is not one of {}",
                raw.claim_type,
                CLAIM_TYPES.join(", ")
            )));
        }

        let key = match raw.columns.key {
            None => Vec::new(),
            Some(OneOrMany::One(column)) => vec![column],
            Some(OneOrMany::Many(columns)) => columns,
        };
        if key.iter().any(String::is_empty) {
            return Err(bad("columns.key names an empty column"));
        }
        let columns = Columns {
            key,
            value: name("value", raw.columns.value)?,
            weight: name("weight", raw.columns.weight)?,
            sum: name("sum", raw.columns.sum)?,
            canon_status: name("canon_status", raw.columns.canon_status)?,
            origin: name("origin", raw.columns.origin)?,
            decoding_claim_id: name("decoding_claim_id", raw.columns.decoding_claim_id)?,
            stratify_by: name("stratify_by", raw.columns.stratify_by)?,
            stratum_filter: raw.columns.stratum_filter,
        };

        let universe = raw
            .thresholds
            .universe
            .map(|raw| -> Result<_, Refusal> {
                let section = "thresholds.universe";
                let complete_min =
                    share(&format!("{section}.complete_min"), &raw.complete_min)?;
                let partial_min = share(&format!("{section}.partial_min"), &raw.partial_min)?;
                if partial_min > complete_min {
                    return Err(bad(format!(
                        "{section}: partial_min is above complete_min"
                    )));
                }
                let over_coverage_max = optional(
                    &format!("{section}.over_coverage_max"),
                    &raw.over_coverage_max,
                )?;
                if over_coverage_max.as_ref().is_some_and(|max| *max < one()) {
                    return Err(bad(format!(
                        "{section}.over_coverage_max is below 1, so exact coverage would count as over-coverage"
                    )));
                }
                let universe_agreement_min = raw
                    .universe_agreement_min
                    .as_ref()
                    .map(|raw| share(&format!("{section}.universe_agreement_min"), raw))
                    .transpose()?;
                Ok(UniverseThresholds {
                    complete_min,
                    partial_min,
                    over_coverage_max,
                    universe_agreement_min,
                    allow_unknown_universe: raw.allow_unknown_universe,
                })
            })
            .transpose()?;

        let field_completeness = raw
            .thresholds
            .field_completeness
            .map(|raw| -> Result<_, Refusal> {
                let section = "thresholds.field_completeness";
                let complete_min = share(&format!("{section}.complete_min"), &raw.complete_min)?;
                let partial_min = share(&format!("{section}.partial_min"), &raw.partial_min)?;
                if partial_min > complete_min {
                    return Err(bad(format!("{section}: partial_min is above complete_min")));
                }
                Ok(FieldThresholds {
                    complete_min,
                    partial_min,
                })
            })
            .transpose()?;

        let sample_adequacy = raw
            .thresholds
            .sample_adequacy
            .map(|raw| -> Result<_, Refusal> {
                let section = "thresholds.sample_adequacy";
                let thresholds = SampleThresholds {
                    min_n_adequate: raw.min_n_adequate,
                    min_n_thin: raw.min_n_thin,
                    min_n_eff_adequate: optional(
                        &format!("{section}.min_n_eff_adequate"),
                        &raw.min_n_eff_adequate,
                    )?,
                    min_n_eff_thin: optional(
                        &format!("{section}.min_n_eff_thin"),
                        &raw.min_n_eff_thin,
                    )?,
                    min_n_indep_adequate: raw.min_n_indep_adequate,
                    min_n_indep_thin: raw.min_n_indep_thin,
                    max_top_1_share: raw
                        .max_top_1_share
                        .as_ref()
                        .map(|raw| share(&format!("{section}.max_top_1_share"), raw))
                        .transpose()?,
                    require_ancestry: raw.require_ancestry,
                };
                let above = |thin: Option<u64>, adequate: Option<u64>| {
                    matches!((thin, adequate), (Some(thin), Some(adequate)) if thin > adequate)
                };
                if above(thresholds.min_n_thin, thresholds.min_n_adequate)
                    || above(thresholds.min_n_indep_thin, thresholds.min_n_indep_adequate)
                    || matches!(
                        (&thresholds.min_n_eff_thin, &thresholds.min_n_eff_adequate),
                        (Some(thin), Some(adequate)) if thin > adequate
                    )
                {
                    return Err(bad(format!(
                        "{section}: a `thin` floor is above its `adequate` floor"
                    )));
                }
                let declares_a_floor = thresholds.min_n_adequate.is_some()
                    || thresholds.min_n_thin.is_some()
                    || thresholds.needs_weight()
                    || thresholds.min_n_indep_adequate.is_some()
                    || thresholds.min_n_indep_thin.is_some()
                    || thresholds.require_ancestry;
                if !declares_a_floor {
                    return Err(bad(format!("{section} declares no threshold")));
                }
                Ok(thresholds)
            })
            .transpose()?;

        let stratum_balance = raw
            .thresholds
            .stratum_balance
            .map(|raw| -> Result<_, Refusal> {
                Ok(StratumThresholds {
                    min_stratum_coverage: share(
                        "thresholds.stratum_balance.min_stratum_coverage",
                        &raw.min_stratum_coverage,
                    )?,
                })
            })
            .transpose()?;

        Ok(Spec {
            spec_id: raw.spec_id,
            claim_type: raw.claim_type,
            columns,
            universe,
            field_completeness,
            sample_adequacy,
            stratum_balance,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = include_str!("../tests/fixtures/market_weighted_avg.coverage.yaml");

    #[test]
    fn reads_the_spec_from_the_design_document() {
        let spec = Spec::parse(FULL.as_bytes()).unwrap();
        assert_eq!(spec.spec_id, "cmbs.market_weighted_avg.v1");
        assert_eq!(spec.claim_type, "weighted_average");
        assert_eq!(spec.columns.key, ["canon_loan_id"]);
        assert_eq!(spec.columns.weight.as_deref(), Some("current_balance"));
        let universe = spec.universe.unwrap();
        assert_eq!(universe.complete_min.to_key_string(), "0.98");
        assert_eq!(universe.over_coverage_max.unwrap().to_key_string(), "1.005");
        assert!(!universe.allow_unknown_universe);
        let sample = spec.sample_adequacy.unwrap();
        assert_eq!(sample.min_n_adequate, Some(30));
        assert_eq!(sample.min_n_eff_thin.unwrap().to_key_string(), "5");
        assert_eq!(sample.max_top_1_share.unwrap().to_key_string(), "0.25");
    }

    fn problem(yaml: &str) -> String {
        let refusal = Spec::parse(yaml.as_bytes()).unwrap_err();
        assert_eq!(refusal.code, "E_BAD_SPEC");
        refusal.detail["problem"].as_str().unwrap().to_owned()
    }

    #[test]
    fn refuses_specs_that_are_malformed_or_contradict_themselves() {
        let head = "schema_version: 1\nspec_id: a\nclaim_type: exact_sum\n";
        assert!(
            problem("schema_version: 2\nspec_id: a\nclaim_type: exact_sum\n")
                .contains("schema_version 2")
        );
        assert!(
            problem("schema_version: 1\nspec_id: a\nclaim_type: guess\n").contains("claim_type")
        );
        assert!(problem(&format!("{head}colums: {{}}\n")).contains("colums"));
        assert!(
            problem(&format!(
                "{head}thresholds:\n  universe:\n    complete_min: 0.5\n    partial_min: 0.7\n"
            ))
            .contains("partial_min is above")
        );
        assert!(
            problem(&format!(
                "{head}thresholds:\n  universe:\n    complete_min: 1.5\n    partial_min: 0.7\n"
            ))
            .contains("between 0 and 1")
        );
        assert!(problem(&format!(
            "{head}thresholds:\n  universe:\n    complete_min: 0.9\n    partial_min: 0.7\n    over_coverage_max: 0.99\n"
        ))
        .contains("below 1"));
        assert!(
            problem(&format!(
                "{head}thresholds:\n  sample_adequacy:\n    min_n_adequate: 5\n    min_n_thin: 10\n"
            ))
            .contains("thin")
        );
        assert!(
            problem(&format!(
                "{head}thresholds:\n  sample_adequacy:\n    require_ancestry: false\n"
            ))
            .contains("declares no threshold")
        );
        assert!(problem(&format!(
            "{head}thresholds:\n  field_completeness:\n    complete_min: .nan\n    partial_min: 0.1\n"
        ))
        .contains("not a plain decimal"));
        assert!(problem("- not\n- a mapping\n").len() > 3);
    }

    #[test]
    fn a_single_key_may_be_written_without_a_list() {
        let spec = Spec::parse(
            b"schema_version: 1\nspec_id: a\nclaim_type: inventory_list\ncolumns:\n  key: fund_id\n",
        )
        .unwrap();
        assert_eq!(spec.columns.key, ["fund_id"]);
        assert!(spec.universe.is_none());
    }
}
