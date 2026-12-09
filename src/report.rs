//! The `coverage.report.v0` report. Field order here is the order in the
//! JSON, and it is part of the contract.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::refusal::Refusal;

pub const TOOL: &str = "coverage";
pub const REPORT_VERSION: &str = "coverage.report.v0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Outcome {
    Adequate,
    Partial,
    Inadequate,
    Refusal,
}

impl Outcome {
    pub const fn as_str(self) -> &'static str {
        match self {
            Outcome::Adequate => "ADEQUATE",
            Outcome::Partial => "PARTIAL",
            Outcome::Inadequate => "INADEQUATE",
            Outcome::Refusal => "REFUSAL",
        }
    }

    pub const fn exit_code(self) -> u8 {
        match self {
            Outcome::Adequate => 0,
            Outcome::Partial | Outcome::Inadequate => 1,
            Outcome::Refusal => 2,
        }
    }
}

macro_rules! band {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
        pub enum $name {
            $(#[serde(rename = $text)] $variant),+
        }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub const fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $text),+
                }
            }
        }
    };
}

band!(
    /// How much of the claimed population the observed records are.
    UniverseBand {
        Complete => "COMPLETE",
        PartialKnownMissing => "PARTIAL_KNOWN_MISSING",
        Insufficient => "INSUFFICIENT",
        OverCoverage => "OVER_COVERAGE",
        UnknownUniverse => "UNKNOWN_UNIVERSE",
    }
);

band!(
    /// Whether several claimed universes describe the same population.
    AgreementBand {
        Agreed => "AGREED",
        Conflicted => "CONFLICTED",
        SingleUniverse => "SINGLE_UNIVERSE",
        NotApplicable => "NOT_APPLICABLE",
    }
);

band!(
    /// How many observed entities carry the value being claimed.
    FieldBand {
        Complete => "COMPLETE",
        Partial => "PARTIAL",
        Sparse => "SPARSE",
        NotApplicable => "NOT_APPLICABLE",
    }
);

band!(
    /// Whether the sample is large, independent and spread enough.
    SampleBand {
        Adequate => "ADEQUATE",
        ThinSample => "THIN_SAMPLE",
        Concentrated => "CONCENTRATED",
        Insufficient => "INSUFFICIENT",
        NotApplicable => "NOT_APPLICABLE",
    }
);

band!(
    /// Whether every stratum of the universe is represented.
    StratumBand {
        Balanced => "BALANCED",
        Skewed => "SKEWED",
        StratumMissing => "STRATUM_MISSING",
        NotEvaluated => "NOT_EVALUATED",
    }
);

band!(
    /// Whether every observed record has a settled identity.
    IdentityBand {
        Clean => "CLEAN",
        UnresolvedPresent => "UNRESOLVED_PRESENT",
        NotEvaluated => "NOT_EVALUATED",
    }
);

/// The six bands `assess` matches on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signals {
    pub universe: UniverseBand,
    pub universe_agreement: AgreementBand,
    pub field_completeness: FieldBand,
    pub sample_adequacy: SampleBand,
    pub stratum_balance: StratumBand,
    pub identity_resolution: IdentityBand,
}

impl Signals {
    pub fn to_map(self) -> BTreeMap<&'static str, &'static str> {
        BTreeMap::from([
            ("universe_band", self.universe.as_str()),
            ("universe_agreement_band", self.universe_agreement.as_str()),
            ("field_completeness_band", self.field_completeness.as_str()),
            ("sample_adequacy_band", self.sample_adequacy.as_str()),
            ("stratum_balance_band", self.stratum_balance.as_str()),
            (
                "identity_resolution_band",
                self.identity_resolution.as_str(),
            ),
        ])
    }

    /// `allow_unknown_universe` decides whether a missing denominator counts
    /// against the verdict.
    pub fn outcome(self, allow_unknown_universe: bool) -> Outcome {
        let inadequate = matches!(
            self.universe,
            UniverseBand::Insufficient | UniverseBand::OverCoverage
        ) || (self.universe == UniverseBand::UnknownUniverse
            && !allow_unknown_universe)
            || self.universe_agreement == AgreementBand::Conflicted
            || self.field_completeness == FieldBand::Sparse
            || matches!(
                self.sample_adequacy,
                SampleBand::Insufficient | SampleBand::Concentrated
            )
            || self.stratum_balance == StratumBand::StratumMissing;
        let partial = self.universe == UniverseBand::PartialKnownMissing
            || self.field_completeness == FieldBand::Partial
            || self.sample_adequacy == SampleBand::ThinSample
            || self.stratum_balance == StratumBand::Skewed
            || self.identity_resolution == IdentityBand::UnresolvedPresent;
        if inadequate {
            Outcome::Inadequate
        } else if partial {
            Outcome::Partial
        } else {
            Outcome::Adequate
        }
    }
}

/// An entity key as written in the report: the cell text for a one-column
/// key, an array of cell texts for a composite key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum KeyOut {
    One(String),
    Many(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SpecInfo {
    pub id: String,
    pub claim_type: String,
    pub sha256: String,
}

impl SpecInfo {
    pub(crate) fn from_bytes(spec: &crate::Spec, bytes: &[u8]) -> Self {
        use cmdrvl_core::hash::{Algorithm, hash_bytes};

        Self {
            id: spec.spec_id.clone(),
            claim_type: spec.claim_type.clone(),
            sha256: hash_bytes(Algorithm::Sha256, bytes),
        }
    }
}

/// The self-verified Pack and the exact member whose bytes were evaluated.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct PackRef {
    pub pack_id: String,
    pub member: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileInfo {
    pub source: String,
    pub content_hash: String,
    pub rows: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pack: Option<PackRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UniverseInfo {
    pub name: String,
    pub source: String,
    pub content_hash: String,
    pub rows: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pack: Option<PackRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_columns: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeclaredInfo {
    pub source: String,
    pub content_hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pack: Option<PackRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row_selector: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LockInfo {
    pub lockfile: String,
    pub lock_hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ColumnsInfo {
    pub key: Vec<String>,
    pub universe_key: Vec<String>,
    pub value: Option<String>,
    pub weight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sum: Option<String>,
    pub canon_status: Option<String>,
    pub origin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decoding_claim_id: Option<String>,
    pub stratify_by: Option<String>,
}

impl ColumnsInfo {
    pub(crate) fn resolved(columns: &crate::spec::Columns, universe_key: &[String]) -> Self {
        Self {
            universe_key: if universe_key.is_empty() {
                columns.key.clone()
            } else {
                universe_key.to_vec()
            },
            key: columns.key.clone(),
            value: columns.value.clone(),
            weight: columns.weight.clone(),
            sum: columns.sum.clone(),
            canon_status: columns.canon_status.clone(),
            origin: columns.origin.clone(),
            decoding_claim_id: columns.decoding_claim_id.clone(),
            stratify_by: columns.stratify_by.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Inputs {
    pub observed: FileInfo,
    pub universes: Vec<UniverseInfo>,
    pub declared_total: Option<String>,
    pub declared_source: Option<DeclaredInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decoding: Option<FileInfo>,
    pub columns: ColumnsInfo,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stratum_filter: Vec<String>,
    pub locks: Vec<LockInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UniverseMetrics {
    /// `roster`, `mass`, `roster+mass` or `unknown`.
    pub basis: &'static str,
    pub observed_entities: u64,
    /// The bound roster with the lowest confirmed coverage; the roster
    /// figures below are its figures.
    pub governing_universe: Option<String>,
    pub claimed_universe_entities: Option<u64>,
    pub matched_entities: Option<u64>,
    pub missing_entities: Option<u64>,
    pub extra_entities: Option<u64>,
    pub entity_coverage_ratio: Option<f64>,
    pub entity_coverage_interval: Option<[f64; 2]>,
    pub observed_mass: Option<String>,
    pub declared_mass: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_sum: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub declared_sum: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signed_delta: Option<String>,
    pub mass_coverage_ratio: Option<f64>,
    pub unexplained_gap: Option<String>,
    pub over_coverage_delta: Option<String>,
    /// The lowest Jaccard index over all pairs of bound rosters.
    pub universe_agreement_jaccard: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RosterMetrics {
    pub name: String,
    pub claimed_universe_entities: u64,
    pub matched_entities: u64,
    pub missing_entities: u64,
    pub extra_entities: u64,
    pub entity_coverage_ratio: f64,
    pub entity_coverage_interval: [f64; 2],
    pub band: UniverseBand,
    pub missing_sample: Vec<KeyOut>,
    pub extra_sample: Vec<KeyOut>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AgreementPair {
    pub a: String,
    pub b: String,
    pub shared_entities: u64,
    pub only_in_a: u64,
    pub only_in_b: u64,
    pub jaccard: f64,
    pub only_in_a_sample: Vec<KeyOut>,
    pub only_in_b_sample: Vec<KeyOut>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FieldMetrics {
    pub value_column: String,
    pub non_null_count: u64,
    pub count_ratio: f64,
    pub mass_ratio: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SampleMetrics {
    pub n: u64,
    pub n_indep: Option<u64>,
    pub n_eff: Option<f64>,
    pub top_1_weight_share: Option<f64>,
    pub top_3_weight_share: Option<f64>,
    /// Value-bearing entities with no origin recorded. They are counted as
    /// one shared component in `n_indep`, never as independent.
    pub origin_missing_entities: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IdentityMetrics {
    pub resolved_entities: u64,
    pub unresolved_entities: u64,
    pub ambiguous_entities: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ObservedStratum {
    pub stratum: Option<String>,
    pub observed_entities: u64,
    pub observed_mass: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StratumCoverage {
    pub stratum: Option<String>,
    pub universe_entities: u64,
    pub matched_entities: u64,
    pub coverage_ratio: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UniverseStrata {
    pub universe: String,
    pub strata: Vec<StratumCoverage>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StratumMetrics {
    pub column: String,
    /// Strata of a bound roster with no matched entity, over all rosters.
    /// `null` when no roster is bound: dropout cannot be seen from the
    /// observed rows alone.
    pub zero_coverage_strata: Option<u64>,
    pub observed: Vec<ObservedStratum>,
    pub universes: Vec<UniverseStrata>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Metrics {
    pub universe: UniverseMetrics,
    pub rosters: Vec<RosterMetrics>,
    pub universe_agreement: Vec<AgreementPair>,
    pub field_completeness: Option<FieldMetrics>,
    pub sample_adequacy: SampleMetrics,
    pub identity_resolution: Option<IdentityMetrics>,
    pub stratum_balance: Option<StratumMetrics>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    pub tool: &'static str,
    pub version: &'static str,
    pub outcome: Outcome,
    pub spec: Option<SpecInfo>,
    pub inputs: Option<Inputs>,
    pub metrics: Option<Metrics>,
    /// Up to `--sample-missing` keys the governing roster claims and the
    /// observed records lack, in key order.
    pub missing_sample: Vec<KeyOut>,
    pub policy_signals: BTreeMap<&'static str, &'static str>,
    pub refusal: Option<Refusal>,
}

impl Report {
    pub(crate) fn from_evaluation(
        evaluation: crate::engine::Evaluation,
        spec: SpecInfo,
        inputs: Inputs,
    ) -> Self {
        Self {
            tool: TOOL,
            version: REPORT_VERSION,
            outcome: evaluation.outcome,
            spec: Some(spec),
            inputs: Some(inputs),
            metrics: Some(evaluation.metrics),
            missing_sample: evaluation.missing_sample,
            policy_signals: evaluation.signals.to_map(),
            refusal: None,
        }
    }

    pub fn refused(spec: Option<SpecInfo>, refusal: Refusal) -> Self {
        Report {
            tool: TOOL,
            version: REPORT_VERSION,
            outcome: Outcome::Refusal,
            spec,
            inputs: None,
            metrics: None,
            missing_sample: Vec::new(),
            policy_signals: BTreeMap::new(),
            refusal: Some(refusal),
        }
    }
}
