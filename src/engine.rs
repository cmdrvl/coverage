//! The evaluation: observed rows, claimed universes and a spec in; metrics
//! and bands out. No files, clock, randomness or hash-map order: the result
//! is a pure function of the arguments, and does not depend on row order.

use std::collections::{BTreeMap, BTreeSet};

use cmdrvl_core::exact_decimal::ExactDecimal;
use serde_json::{Value, json};

use crate::decimal::{NumberError, Ratio, parse_number, weight_shape};
use crate::refusal::{Refusal, RefusalCode, refuse};
use crate::report::{
    AgreementBand, AgreementPair, FieldBand, FieldMetrics, IdentityBand, IdentityMetrics, KeyOut,
    Metrics, ObservedStratum, Outcome, RosterMetrics, SampleBand, SampleMetrics, Signals,
    StratumBand, StratumCoverage, StratumMetrics, UniverseBand, UniverseMetrics, UniverseStrata,
};
use crate::spec::{Columns, Spec};

/// A cell: `None` is null, `Some` is non-empty bytes.
pub type Cell = Option<Vec<u8>>;

/// A table held in memory. Every row has one cell per header.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    pub headers: Vec<Vec<u8>>,
    pub rows: Vec<Vec<Cell>>,
}

/// A claimed universe roster and the name it was bound under.
#[derive(Debug, Clone)]
pub struct Universe {
    pub name: String,
    pub table: Table,
}

pub struct Request<'a> {
    pub spec: &'a Spec,
    /// The spec's columns with any command-line overrides applied.
    pub columns: &'a Columns,
    /// Key columns in the universe files; empty means "the same as `key`".
    pub universe_key: &'a [String],
    pub observed: &'a Table,
    pub universes: &'a [Universe],
    pub declared_total: Option<&'a ExactDecimal>,
    /// How many named keys each sample list may carry.
    pub sample_limit: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Evaluation {
    pub outcome: Outcome,
    pub metrics: Metrics,
    pub missing_sample: Vec<KeyOut>,
    pub signals: Signals,
}

type Key = Vec<Vec<u8>>;
pub(crate) type ClaimOrigins = BTreeMap<Vec<u8>, Vec<Vec<u8>>>;

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn key_out(key: &Key) -> KeyOut {
    match key.as_slice() {
        [only] => KeyOut::One(text(only)),
        parts => KeyOut::Many(parts.iter().map(|part| text(part)).collect()),
    }
}

fn key_json(key: &Key) -> Value {
    serde_json::to_value(key_out(key)).unwrap_or(Value::Null)
}

fn sample<'a>(keys: impl Iterator<Item = &'a Key>, limit: usize) -> Vec<KeyOut> {
    keys.take(limit).map(key_out).collect()
}

fn bad_spec(problem: &str) -> Refusal {
    refuse(RefusalCode::BadSpec, json!({ "problem": problem }))
}

/// Index of the one column called `name`.
fn column(table: &Table, input: &str, role: &str, name: &str) -> Result<usize, Refusal> {
    let mut found = table
        .headers
        .iter()
        .enumerate()
        .filter(|(_, header)| header.as_slice() == name.as_bytes())
        .map(|(index, _)| index);
    match (found.next(), found.next()) {
        (Some(index), None) => Ok(index),
        (first, _) => Err(refuse(
            RefusalCode::MissingColumn,
            json!({
                "input": input,
                "role": role,
                "column": name,
                "problem": if first.is_some() { "more than one column has this name" } else { "no column has this name" },
                "available": table.headers.iter().map(|header| text(header)).collect::<Vec<_>>(),
            }),
        )),
    }
}

fn bad_cell(input: &str, role: &str, name: &str, row: usize, problem: &str) -> Refusal {
    refuse(
        RefusalCode::BadCell,
        json!({ "input": input, "role": role, "column": name, "row": row + 1, "problem": problem }),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Resolved,
    Unresolved,
    Ambiguous,
}

struct Entity {
    key: Option<Key>,
    status: Status,
    weight: Option<ExactDecimal>,
    sum_value: Option<ExactDecimal>,
    has_value: bool,
    origins: Vec<Vec<u8>>,
    stratum: Option<Vec<u8>>,
}

/// Origin ids in one cell: a JSON array of strings, or ids separated by `|`
/// or `;`.
fn origins(cell: &[u8]) -> Option<Vec<Vec<u8>>> {
    let trimmed = cell.trim_ascii();
    let ids: Vec<Vec<u8>> = if trimmed.starts_with(b"[") {
        serde_json::from_slice::<Vec<String>>(trimmed)
            .ok()?
            .into_iter()
            .map(String::into_bytes)
            .collect()
    } else {
        trimmed
            .split(|&byte| byte == b'|' || byte == b';')
            .map(|id| id.trim_ascii().to_vec())
            .collect()
    };
    Some(ids.into_iter().filter(|id| !id.is_empty()).collect())
}

fn read_observed(
    table: &Table,
    columns: &Columns,
    scope: &BTreeSet<&[u8]>,
    ancestry: Option<&ClaimOrigins>,
) -> Result<Vec<Entity>, Refusal> {
    const INPUT: &str = "observed";
    fn find<'a>(
        table: &Table,
        role: &str,
        name: &'a Option<String>,
    ) -> Result<Option<(usize, &'a str)>, Refusal> {
        name.as_deref()
            .map(|name| column(table, INPUT, role, name).map(|index| (index, name)))
            .transpose()
    }
    let key_columns = columns
        .key
        .iter()
        .map(|name| column(table, INPUT, "key", name))
        .collect::<Result<Vec<_>, _>>()?;
    let value = find(table, "value", &columns.value)?;
    let weight = find(table, "weight", &columns.weight)?;
    let sum_column = find(table, "sum", &columns.sum)?;
    let status = find(table, "canon_status", &columns.canon_status)?;
    let origin = find(table, "origin", &columns.origin)?;
    let claim_id = find(table, "decoding_claim_id", &columns.decoding_claim_id)?;
    let stratum = match columns.stratify_by.as_deref() {
        Some(name)
            if scope.is_empty() || table.headers.iter().any(|header| header == name.as_bytes()) =>
        {
            Some((column(table, INPUT, "stratify_by", name)?, name))
        }
        _ => None,
    };

    let mut seen: BTreeMap<Key, usize> = BTreeMap::new();
    let mut entities = Vec::with_capacity(table.rows.len());
    for (row, cells) in table.rows.iter().enumerate() {
        if let Some((index, name)) = stratum
            && !scope.is_empty()
            && !cells[index]
                .as_deref()
                .is_some_and(|cell| scope.contains(cell))
        {
            return Err(bad_cell(
                INPUT,
                "stratify_by",
                name,
                row,
                "observed row is outside the requested strata",
            ));
        }
        let entity_status = match status {
            None => Status::Resolved,
            Some((index, name)) => match cells[index].as_deref() {
                Some(b"resolved") => Status::Resolved,
                Some(b"unresolved") => Status::Unresolved,
                Some(b"ambiguous") => Status::Ambiguous,
                _ => {
                    return Err(bad_cell(
                        INPUT,
                        "canon_status",
                        name,
                        row,
                        "expected resolved, unresolved or ambiguous",
                    ));
                }
            },
        };

        let key: Option<Key> = key_columns
            .iter()
            .map(|&index| cells[index].clone())
            .collect();
        match &key {
            Some(key) => {
                if let Some(first) = seen.insert(key.clone(), row) {
                    return Err(refuse(
                        RefusalCode::DuplicateKey,
                        json!({ "input": INPUT, "key": key_json(key), "rows": [first + 1, row + 1] }),
                    ));
                }
            }
            // A record canon could not resolve may have no canonical id yet.
            None if entity_status != Status::Resolved => {}
            None => {
                return Err(bad_cell(
                    INPUT,
                    "key",
                    &columns.key.join(","),
                    row,
                    "a key cell is null",
                ));
            }
        }

        let entity_weight = match weight {
            None => None,
            Some((index, name)) => {
                let cell = cells[index]
                    .as_deref()
                    .ok_or_else(|| bad_cell(INPUT, "weight", name, row, "the weight is null"))?;
                let parsed = parse_number(cell).map_err(|error| match error {
                    NumberError::NonFinite => refuse(
                        RefusalCode::NonFiniteValue,
                        json!({ "input": INPUT, "role": "weight", "column": name, "row": row + 1 }),
                    ),
                    NumberError::NotANumber => bad_cell(
                        INPUT,
                        "weight",
                        name,
                        row,
                        "the weight is not a plain decimal number",
                    ),
                })?;
                if parsed.is_negative() {
                    return Err(refuse(
                        RefusalCode::NegativeWeight,
                        json!({ "input": INPUT, "column": name, "row": row + 1 }),
                    ));
                }
                Some(parsed)
            }
        };

        let sum_value = sum_column
            .map(|(index, name)| {
                let cell = cells[index]
                    .as_deref()
                    .ok_or_else(|| bad_cell(INPUT, "sum", name, row, "the sum cell is null"))?;
                parse_number(cell).map_err(|error| match error {
                    NumberError::NonFinite => refuse(
                        RefusalCode::NonFiniteValue,
                        json!({ "input": INPUT, "role": "sum", "column": name, "row": row + 1 }),
                    ),
                    NumberError::NotANumber => bad_cell(
                        INPUT,
                        "sum",
                        name,
                        row,
                        "the sum cell is not a plain decimal number",
                    ),
                })
            })
            .transpose()?;

        let has_value = match value {
            None => true,
            Some((index, name)) => match cells[index].as_deref() {
                None => false,
                Some(cell) => {
                    if parse_number(cell) == Err(NumberError::NonFinite) {
                        return Err(refuse(
                            RefusalCode::NonFiniteValue,
                            json!({ "input": INPUT, "role": "value", "column": name, "row": row + 1 }),
                        ));
                    }
                    true
                }
            },
        };

        let entity_origins = match (origin, claim_id, ancestry) {
            (_, Some((index, _)), Some(ancestry)) => cells[index]
                .as_deref()
                .and_then(|id| ancestry.get(id))
                .cloned()
                .unwrap_or_default(),
            (Some((index, name)), _, _) => match cells[index].as_deref() {
                None => Vec::new(),
                Some(cell) => origins(cell).ok_or_else(|| {
                    bad_cell(
                        INPUT,
                        "origin",
                        name,
                        row,
                        "expected a JSON array of strings, or ids separated by | or ;",
                    )
                })?,
            },
            _ => Vec::new(),
        };

        entities.push(Entity {
            key,
            status: entity_status,
            weight: entity_weight,
            sum_value,
            has_value,
            origins: entity_origins,
            stratum: stratum.and_then(|(index, _)| cells[index].clone()),
        });
    }
    Ok(entities)
}

struct Roster {
    name: String,
    /// Each claimed key and, when strata are in use, its stratum.
    members: BTreeMap<Key, Option<Vec<u8>>>,
}

fn read_universe(
    universe: &Universe,
    key_names: &[String],
    stratify_by: Option<&str>,
    scope: &BTreeSet<&[u8]>,
) -> Result<Roster, Refusal> {
    let input = format!("universe:{}", universe.name);
    let table = &universe.table;
    let key_columns = key_names
        .iter()
        .map(|name| column(table, &input, "key", name))
        .collect::<Result<Vec<_>, _>>()?;
    let stratum = stratify_by
        .map(|name| column(table, &input, "stratify_by", name))
        .transpose()?;

    let mut members = BTreeMap::new();
    let mut rows: BTreeMap<Key, usize> = BTreeMap::new();
    for (row, cells) in table.rows.iter().enumerate() {
        let stratum = stratum.and_then(|index| cells[index].as_deref());
        if !scope.is_empty() && !stratum.is_some_and(|cell| scope.contains(cell)) {
            continue;
        }
        let key: Key = key_columns
            .iter()
            .map(|&index| cells[index].clone())
            .collect::<Option<Key>>()
            .ok_or_else(|| {
                bad_cell(
                    &input,
                    "key",
                    &key_names.join(","),
                    row,
                    "a key cell is null",
                )
            })?;
        if let Some(first) = rows.insert(key.clone(), row) {
            return Err(refuse(
                RefusalCode::DuplicateKey,
                json!({ "input": input, "key": key_json(&key), "rows": [first + 1, row + 1] }),
            ));
        }
        members.insert(key, stratum.map(<[u8]>::to_vec));
    }
    if !scope.is_empty() && members.is_empty() {
        return Err(refuse(
            RefusalCode::EmptyInput,
            json!({"input": input, "problem": "no universe rows match the requested strata"}),
        ));
    }
    Ok(Roster {
        name: universe.name.clone(),
        members,
    })
}

fn sum<'a>(
    weights: impl Iterator<Item = &'a ExactDecimal>,
    zero: &ExactDecimal,
) -> Result<ExactDecimal, Refusal> {
    let mut total = zero.clone();
    for weight in weights {
        total = total.checked_add(weight).map_err(|_| {
            refuse(
                RefusalCode::BadCell,
                json!({
                    "input": "observed",
                    "role": "weight",
                    "problem": "the weights sum past what exact arithmetic here can hold",
                }),
            )
        })?;
    }
    Ok(total)
}

/// Number of independent origins among `entities`: connected components
/// where two entities are joined if they share an origin id. Entities with
/// no origin recorded all fall into one component, because nothing shows
/// they are independent of each other.
fn independent_components(entities: &[&Entity]) -> (u64, u64) {
    fn root(parents: &mut [usize], mut node: usize) -> usize {
        while parents[node] != node {
            parents[node] = parents[parents[node]];
            node = parents[node];
        }
        node
    }
    let mut parents: Vec<usize> = (0..entities.len()).collect();
    let mut first_with: BTreeMap<&[u8], usize> = BTreeMap::new();
    let mut first_unknown = None;
    let mut unknown = 0u64;
    for (index, entity) in entities.iter().enumerate() {
        let join = |other: usize, parents: &mut Vec<usize>| {
            let (a, b) = (root(parents, index), root(parents, other));
            // Attach the larger root to the smaller so the result does not
            // depend on anything but the set of links.
            parents[a.max(b)] = a.min(b);
        };
        if entity.origins.is_empty() {
            unknown += 1;
            join(*first_unknown.get_or_insert(index), &mut parents);
        }
        for origin in &entity.origins {
            join(
                *first_with.entry(origin.as_slice()).or_insert(index),
                &mut parents,
            );
        }
    }
    let components = (0..parents.len())
        .filter(|&node| root(&mut parents, node) == node)
        .count() as u64;
    (components, unknown)
}

fn roster_band(
    ratio: &Ratio,
    complete_min: &ExactDecimal,
    partial_min: &ExactDecimal,
) -> UniverseBand {
    if *ratio >= Ratio::from_decimal(complete_min) {
        UniverseBand::Complete
    } else if *ratio >= Ratio::from_decimal(partial_min) {
        UniverseBand::PartialKnownMissing
    } else {
        UniverseBand::Insufficient
    }
}

fn severity(band: UniverseBand) -> u8 {
    match band {
        UniverseBand::Complete => 0,
        UniverseBand::PartialKnownMissing => 1,
        UniverseBand::Insufficient => 2,
        UniverseBand::OverCoverage => 3,
        UniverseBand::UnknownUniverse => 4,
    }
}

pub fn evaluate(request: &Request<'_>) -> Result<Evaluation, Refusal> {
    evaluate_with_universe_keys(request, &BTreeMap::new(), None)
}

pub(crate) fn evaluate_with_universe_keys(
    request: &Request<'_>,
    universe_keys: &BTreeMap<String, Vec<String>>,
    ancestry: Option<&ClaimOrigins>,
) -> Result<Evaluation, Refusal> {
    let Request {
        spec,
        columns,
        observed,
        universes,
        declared_total,
        sample_limit,
        ..
    } = *request;

    // ── What the spec and the bindings must agree on ────────────────────
    if columns.decoding_claim_id.is_some() != ancestry.is_some() {
        return Err(bad_spec(
            "Decoding ancestry requires both --decoding and a decoding claim ID column",
        ));
    }
    if ancestry.is_some() && columns.origin.is_some() {
        return Err(bad_spec(
            "Decoding ancestry and an origin column cannot be combined",
        ));
    }
    if columns.key.is_empty() {
        return Err(bad_spec(
            "no entity key: set columns.key in the spec or pass --key",
        ));
    }
    let scope: BTreeSet<_> = columns
        .stratum_filter
        .iter()
        .map(String::as_bytes)
        .collect();
    if !scope.is_empty() {
        if columns.stratify_by.is_none() || universes.is_empty() {
            return Err(bad_spec(
                "a stratum filter requires a stratum column and at least one bound universe",
            ));
        }
        if scope.contains(b"".as_slice()) {
            return Err(bad_spec("stratum values must not be empty"));
        }
    }
    let has_denominator = !universes.is_empty() || declared_total.is_some();
    if has_denominator && spec.universe.is_none() {
        return Err(bad_spec(
            "a universe or declared total is bound, but the spec has no thresholds.universe to judge it by",
        ));
    }
    if let (Some(declared), Some(thresholds)) = (declared_total, &spec.universe) {
        if columns.sum.is_none() && (declared.is_zero() || declared.is_negative()) {
            return Err(crate::memory::bad_denominator(
                "the declared total must be above zero",
                json!(declared.to_key_string()),
            ));
        }
        if columns.weight.is_none() && columns.sum.is_none() {
            return Err(bad_spec(
                "a declared total is bound, but no weight column says what to sum against it",
            ));
        }
        if thresholds.over_coverage_max.is_none() {
            return Err(bad_spec(
                "a declared total is bound, but thresholds.universe.over_coverage_max is not set",
            ));
        }
    }
    if universes.len() > 1
        && spec
            .universe
            .as_ref()
            .is_some_and(|thresholds| thresholds.universe_agreement_min.is_none())
    {
        return Err(bad_spec(
            "several universes are bound, but thresholds.universe.universe_agreement_min is not set",
        ));
    }
    if spec.field_completeness.is_some() && columns.value.is_none() {
        return Err(bad_spec(
            "thresholds.field_completeness is declared, but there is no value column",
        ));
    }
    if let Some(thresholds) = &spec.sample_adequacy {
        if thresholds.needs_weight() && columns.weight.is_none() {
            return Err(bad_spec(
                "thresholds.sample_adequacy uses n_eff or top-1 share, but there is no weight column",
            ));
        }
        if thresholds.needs_origin() && columns.origin.is_none() && ancestry.is_none() {
            return Err(bad_spec(
                "thresholds.sample_adequacy uses n_indep, but there is no origin column",
            ));
        }
    }
    if spec.stratum_balance.is_some() && columns.stratify_by.is_none() {
        return Err(bad_spec(
            "thresholds.stratum_balance is declared, but there is no stratify_by column",
        ));
    }
    {
        let mut names = BTreeSet::new();
        for universe in universes {
            if !names.insert(universe.name.as_str()) {
                return Err(bad_spec("two universes are bound under the same name"));
            }
        }
    }

    // ── Read ────────────────────────────────────────────────────────────
    let entities = read_observed(observed, columns, &scope, ancestry)?;
    let universe_key = if request.universe_key.is_empty() {
        columns.key.as_slice()
    } else {
        request.universe_key
    };
    if universe_key.len() != columns.key.len() {
        return Err(bad_spec(
            "the universe key has a different number of columns from the observed key",
        ));
    }
    let rosters = universes
        .iter()
        .map(|universe| {
            let key = universe_keys
                .get(&universe.name)
                .map_or(universe_key, Vec::as_slice);
            if key.len() != columns.key.len() {
                return Err(bad_spec(&format!(
                    "universe `{}` has a different number of key columns from the observed key",
                    universe.name
                )));
            }
            read_universe(universe, key, columns.stratify_by.as_deref(), &scope)
        })
        .collect::<Result<Vec<_>, _>>()?;

    let zero = ExactDecimal::parse("0").expect("0 is a decimal");
    let bearing: Vec<&Entity> = entities.iter().filter(|entity| entity.has_value).collect();
    let weighted = columns.weight.is_some();
    let observed_mass = weighted
        .then(|| {
            sum(
                entities.iter().filter_map(|entity| entity.weight.as_ref()),
                &zero,
            )
        })
        .transpose()?;
    let observed_sum = columns
        .sum
        .as_ref()
        .map(|column| {
            crate::decimal::algebraic_sum(
                entities
                    .iter()
                    .filter_map(|entity| entity.sum_value.as_ref()),
            )
            .map_err(|_| {
                refuse(
                    RefusalCode::BadCell,
                    json!({
                        "input": "observed", "role": "sum", "column": column,
                        "problem": "the signed total exceeds the exact decimal bounds",
                    }),
                )
            })
        })
        .transpose()?;
    let bearing_mass = weighted
        .then(|| {
            sum(
                bearing.iter().filter_map(|entity| entity.weight.as_ref()),
                &zero,
            )
        })
        .transpose()?;
    // No row carrying a value is a finding (completeness 0, n = 0), not a
    // weight problem, as long as the observed rows themselves have weight.
    let no_weight = |mass: &Option<ExactDecimal>| mass.as_ref().is_some_and(ExactDecimal::is_zero);
    if no_weight(&observed_mass) || (!bearing.is_empty() && no_weight(&bearing_mass)) {
        return Err(refuse(
            RefusalCode::ZeroTotalWeight,
            json!({
                "input": "observed",
                "column": columns.weight,
                "value_bearing_rows": bearing.len(),
            }),
        ));
    }

    // ── Identity ────────────────────────────────────────────────────────
    let count = |status: Status| {
        entities
            .iter()
            .filter(|entity| entity.status == status)
            .count() as u64
    };
    let unsettled = count(Status::Unresolved) + count(Status::Ambiguous);
    let (identity, identity_band) = if columns.canon_status.is_some() {
        (
            Some(IdentityMetrics {
                resolved_entities: count(Status::Resolved),
                unresolved_entities: count(Status::Unresolved),
                ambiguous_entities: count(Status::Ambiguous),
            }),
            if unsettled == 0 {
                IdentityBand::Clean
            } else {
                IdentityBand::UnresolvedPresent
            },
        )
    } else {
        (None, IdentityBand::NotEvaluated)
    };

    // ── Rosters ─────────────────────────────────────────────────────────
    // Only resolved records are matched: an unresolved record's key is not
    // yet known to name the entity it appears to.
    let confirmed: BTreeSet<&Key> = entities
        .iter()
        .filter(|entity| entity.status == Status::Resolved)
        .filter_map(|entity| entity.key.as_ref())
        .collect();

    let mut roster_metrics = Vec::with_capacity(rosters.len());
    let mut governing: Option<(usize, Ratio, UniverseBand)> = None;
    for (index, roster) in rosters.iter().enumerate() {
        let claimed = roster.members.len() as u64;
        let matched = roster
            .members
            .keys()
            .filter(|key| confirmed.contains(key))
            .count() as u64;
        let extra = confirmed.len() as u64 - matched;
        let lower = Ratio::from_counts(matched, claimed);
        let upper = Ratio::from_counts(matched + unsettled, claimed).min(Ratio::one());
        let band = spec
            .universe
            .as_ref()
            .map_or(UniverseBand::UnknownUniverse, |thresholds| {
                roster_band(&lower, &thresholds.complete_min, &thresholds.partial_min)
            });
        roster_metrics.push(RosterMetrics {
            name: roster.name.clone(),
            claimed_universe_entities: claimed,
            matched_entities: matched,
            missing_entities: claimed - matched,
            extra_entities: extra,
            entity_coverage_ratio: lower.rounded(),
            entity_coverage_interval: [lower.rounded(), upper.rounded()],
            band,
            missing_sample: sample(
                roster.members.keys().filter(|key| !confirmed.contains(key)),
                sample_limit,
            ),
            extra_sample: sample(
                confirmed
                    .iter()
                    .copied()
                    .filter(|key| !roster.members.contains_key(*key)),
                sample_limit,
            ),
        });
        if governing
            .as_ref()
            .is_none_or(|(_, lowest, _)| lower < *lowest)
        {
            governing = Some((index, lower, band));
        }
    }

    // ── Agreement between rosters ───────────────────────────────────────
    let mut pairs = Vec::new();
    let mut lowest_jaccard: Option<Ratio> = None;
    for (index, a) in rosters.iter().enumerate() {
        for b in &rosters[index + 1..] {
            let shared = a
                .members
                .keys()
                .filter(|key| b.members.contains_key(*key))
                .count() as u64;
            let only_a = a.members.len() as u64 - shared;
            let only_b = b.members.len() as u64 - shared;
            let jaccard = Ratio::from_counts(shared, shared + only_a + only_b);
            pairs.push(AgreementPair {
                a: a.name.clone(),
                b: b.name.clone(),
                shared_entities: shared,
                only_in_a: only_a,
                only_in_b: only_b,
                jaccard: jaccard.rounded(),
                only_in_a_sample: sample(
                    a.members.keys().filter(|key| !b.members.contains_key(*key)),
                    sample_limit,
                ),
                only_in_b_sample: sample(
                    b.members.keys().filter(|key| !a.members.contains_key(*key)),
                    sample_limit,
                ),
            });
            lowest_jaccard = Some(match lowest_jaccard {
                Some(lowest) => lowest.min(jaccard),
                None => jaccard,
            });
        }
    }
    let agreement_band = match (rosters.len(), &lowest_jaccard) {
        (0, _) => AgreementBand::NotApplicable,
        (1, _) | (_, None) => AgreementBand::SingleUniverse,
        (_, Some(lowest)) => {
            let floor = spec
                .universe
                .as_ref()
                .and_then(|thresholds| thresholds.universe_agreement_min.as_ref());
            match floor {
                Some(floor) if *lowest >= Ratio::from_decimal(floor) => AgreementBand::Agreed,
                _ => AgreementBand::Conflicted,
            }
        }
    };

    // ── Mass ────────────────────────────────────────────────────────────
    let mut mass_band = None;
    let mut mass_ratio = None;
    let mut unexplained_gap = None;
    let mut over_coverage_delta = None;
    let mut signed_delta = None;
    let difference = |a: &ExactDecimal, b: &ExactDecimal| {
        a.checked_sub(b).map_err(|_| {
            refuse(
                RefusalCode::BadDenominator,
                json!({ "problem": "the gap to the declared total is past what exact arithmetic here can hold" }),
            )
        })
    };
    if let (Some(declared), Some(observed), Some(thresholds)) =
        (declared_total, &observed_sum, &spec.universe)
    {
        let delta = difference(observed, declared)?;
        let magnitude = delta.to_key_string().trim_start_matches('-').to_owned();
        signed_delta = Some(delta.to_key_string());
        if declared.is_zero() {
            mass_band = Some(if delta.is_zero() {
                UniverseBand::Complete
            } else {
                UniverseBand::Insufficient
            });
            unexplained_gap = Some(magnitude);
            over_coverage_delta = Some("0".to_owned());
        } else {
            let ratio = Ratio::of(observed, declared);
            mass_band = Some(if ratio < Ratio::from_counts(0, 1) {
                UniverseBand::Insufficient
            } else if thresholds
                .over_coverage_max
                .as_ref()
                .is_some_and(|max| ratio > Ratio::from_decimal(max))
            {
                UniverseBand::OverCoverage
            } else {
                roster_band(&ratio, &thresholds.complete_min, &thresholds.partial_min)
            });
            mass_ratio = Some(ratio.rounded());
            if ratio > Ratio::one() {
                unexplained_gap = Some("0".to_owned());
                over_coverage_delta = Some(magnitude);
            } else {
                unexplained_gap = Some(magnitude);
                over_coverage_delta = Some("0".to_owned());
            }
        }
    } else if let (Some(declared), Some(mass), Some(thresholds)) =
        (declared_total, &observed_mass, &spec.universe)
    {
        let ratio = Ratio::of(mass, declared);
        let over = thresholds
            .over_coverage_max
            .as_ref()
            .is_some_and(|max| ratio > Ratio::from_decimal(max));
        mass_band = Some(if over {
            UniverseBand::OverCoverage
        } else {
            roster_band(&ratio, &thresholds.complete_min, &thresholds.partial_min)
        });
        mass_ratio = Some(ratio.rounded());
        if mass > declared {
            unexplained_gap = Some("0".to_owned());
            over_coverage_delta = Some(difference(mass, declared)?.to_key_string());
        } else {
            unexplained_gap = Some(difference(declared, mass)?.to_key_string());
        }
    }

    let universe_band = governing
        .as_ref()
        .map(|(_, _, band)| *band)
        .into_iter()
        .chain(mass_band)
        .max_by_key(|band| severity(*band))
        .unwrap_or(UniverseBand::UnknownUniverse);

    let governing_metrics = governing
        .as_ref()
        .map(|(index, _, _)| &roster_metrics[*index]);
    let universe_metrics = UniverseMetrics {
        basis: match (rosters.is_empty(), declared_total.is_some()) {
            (false, true) => "roster+mass",
            (false, false) => "roster",
            (true, true) => "mass",
            (true, false) => "unknown",
        },
        observed_entities: entities.len() as u64,
        governing_universe: governing_metrics.map(|roster| roster.name.clone()),
        claimed_universe_entities: governing_metrics.map(|roster| roster.claimed_universe_entities),
        matched_entities: governing_metrics.map(|roster| roster.matched_entities),
        missing_entities: governing_metrics.map(|roster| roster.missing_entities),
        extra_entities: governing_metrics.map(|roster| roster.extra_entities),
        entity_coverage_ratio: governing_metrics.map(|roster| roster.entity_coverage_ratio),
        entity_coverage_interval: governing_metrics.map(|roster| roster.entity_coverage_interval),
        observed_mass: observed_mass.as_ref().map(ExactDecimal::to_key_string),
        declared_mass: declared_total
            .filter(|_| columns.sum.is_none())
            .map(ExactDecimal::to_key_string),
        observed_sum: observed_sum.as_ref().map(ExactDecimal::to_key_string),
        declared_sum: declared_total
            .filter(|_| columns.sum.is_some())
            .map(ExactDecimal::to_key_string),
        signed_delta,
        mass_coverage_ratio: mass_ratio,
        unexplained_gap,
        over_coverage_delta,
        universe_agreement_jaccard: lowest_jaccard.as_ref().map(Ratio::rounded),
    };
    let missing_sample = governing_metrics
        .map(|roster| roster.missing_sample.clone())
        .unwrap_or_default();

    // ── Field completeness ──────────────────────────────────────────────
    let total = entities.len() as u64;
    let n = bearing.len() as u64;
    let (field_metrics, field_band) = match &columns.value {
        None => (None, FieldBand::NotApplicable),
        Some(value_column) => {
            let count_ratio = Ratio::from_counts(n, total);
            // `observed_mass` is positive here; `bearing_mass` is zero only
            // when no row carries the value.
            let mass_ratio = match (&bearing_mass, &observed_mass) {
                (Some(bearing_mass), Some(observed_mass)) => {
                    Some(Ratio::of(bearing_mass, observed_mass))
                }
                _ => None,
            };
            let band =
                spec.field_completeness
                    .as_ref()
                    .map_or(FieldBand::NotApplicable, |thresholds| {
                        let worst = match &mass_ratio {
                            Some(mass_ratio) => count_ratio.clone().min(mass_ratio.clone()),
                            None => count_ratio.clone(),
                        };
                        if worst >= Ratio::from_decimal(&thresholds.complete_min) {
                            FieldBand::Complete
                        } else if worst >= Ratio::from_decimal(&thresholds.partial_min) {
                            FieldBand::Partial
                        } else {
                            FieldBand::Sparse
                        }
                    });
            (
                Some(FieldMetrics {
                    value_column: value_column.clone(),
                    non_null_count: n,
                    count_ratio: count_ratio.rounded(),
                    mass_ratio: mass_ratio.as_ref().map(Ratio::rounded),
                }),
                band,
            )
        }
    };

    // ── Sample adequacy ─────────────────────────────────────────────────
    let shape = weighted
        .then(|| {
            let weights: Vec<&ExactDecimal> = bearing
                .iter()
                .filter_map(|entity| entity.weight.as_ref())
                .collect();
            weight_shape(&weights)
        })
        .flatten();
    let independence = (columns.origin.is_some() || ancestry.is_some()).then(|| {
        let (components, unknown) = independent_components(&bearing);
        let unknown_component = u64::from(ancestry.is_some() && unknown > 0);
        (components - unknown_component, unknown)
    });
    let sample_band = spec.sample_adequacy.as_ref().map_or(SampleBand::NotApplicable, |thresholds| {
        let below_count = |have: Option<u64>, floor: Option<u64>| {
            matches!((have, floor), (Some(have), Some(floor)) if have < floor)
        };
        let below_n_eff = |floor: &Option<ExactDecimal>| match (&shape, floor) {
            (Some(shape), Some(floor)) => shape.n_eff < Ratio::from_decimal(floor),
            // A floor is declared and there is nothing to weigh.
            (None, Some(_)) => true,
            (_, None) => false,
        };
        let n_indep = independence.map(|(components, _)| components);
        let concentrated = match (&shape, &thresholds.max_top_1_share) {
            (Some(shape), Some(max)) => shape.top_1_share > Ratio::from_decimal(max),
            _ => false,
        };
        // Required ancestry that a value-bearing row does not carry cannot
        // support any independence claim, whatever floors are named.
        let ancestry_missing = thresholds.require_ancestry
            && independence.is_some_and(|(_, unknown)| unknown > 0);
        if n == 0
            || ancestry_missing
            || below_count(Some(n), thresholds.min_n_thin)
            || below_n_eff(&thresholds.min_n_eff_thin)
            || below_count(n_indep, thresholds.min_n_indep_thin)
        {
            SampleBand::Insufficient
        } else if concentrated {
            SampleBand::Concentrated
        } else if below_count(Some(n), thresholds.min_n_adequate)
            || below_n_eff(&thresholds.min_n_eff_adequate)
            || below_count(n_indep, thresholds.min_n_indep_adequate)
        {
            SampleBand::ThinSample
        } else {
            SampleBand::Adequate
        }
    });
    let sample_metrics = SampleMetrics {
        n,
        n_indep: independence.map(|(components, _)| components),
        n_eff: shape.as_ref().map(|shape| shape.n_eff.rounded()),
        top_1_weight_share: shape.as_ref().map(|shape| shape.top_1_share.rounded()),
        top_3_weight_share: shape.as_ref().map(|shape| shape.top_3_share.rounded()),
        origin_missing_entities: independence.map(|(_, unknown)| unknown),
    };

    // ── Strata ──────────────────────────────────────────────────────────
    let mut stratum_band = StratumBand::NotEvaluated;
    let stratum_metrics = match &columns.stratify_by {
        None => None,
        Some(stratum_column) => {
            let mut seen: BTreeMap<Option<&[u8]>, (u64, ExactDecimal)> = BTreeMap::new();
            for entity in &entities {
                let slot = seen
                    .entry(entity.stratum.as_deref())
                    .or_insert_with(|| (0, zero.clone()));
                slot.0 += 1;
                if let Some(weight) = &entity.weight {
                    slot.1 = sum([&slot.1, weight].into_iter(), &zero)?;
                }
            }
            let observed_strata = seen
                .into_iter()
                .map(|(stratum, (count, mass))| ObservedStratum {
                    stratum: stratum.map(text),
                    observed_entities: count,
                    observed_mass: weighted.then(|| mass.to_key_string()),
                })
                .collect();

            let mut zero_strata = 0u64;
            let mut skewed = false;
            let mut per_universe = Vec::with_capacity(rosters.len());
            for roster in &rosters {
                let mut strata: BTreeMap<Option<&[u8]>, (u64, u64)> = BTreeMap::new();
                for (key, stratum) in &roster.members {
                    let slot = strata.entry(stratum.as_deref()).or_insert((0, 0));
                    slot.0 += 1;
                    slot.1 += u64::from(confirmed.contains(key));
                }
                let strata = strata
                    .into_iter()
                    .map(|(stratum, (claimed, matched))| {
                        let ratio = Ratio::from_counts(matched, claimed);
                        zero_strata += u64::from(matched == 0);
                        if let Some(thresholds) = &spec.stratum_balance {
                            skewed |= ratio < Ratio::from_decimal(&thresholds.min_stratum_coverage);
                        }
                        StratumCoverage {
                            stratum: stratum.map(text),
                            universe_entities: claimed,
                            matched_entities: matched,
                            coverage_ratio: ratio.rounded(),
                        }
                    })
                    .collect();
                per_universe.push(UniverseStrata {
                    universe: roster.name.clone(),
                    strata,
                });
            }
            if spec.stratum_balance.is_some() && !rosters.is_empty() {
                stratum_band = if zero_strata > 0 {
                    StratumBand::StratumMissing
                } else if skewed {
                    StratumBand::Skewed
                } else {
                    StratumBand::Balanced
                };
            }
            Some(StratumMetrics {
                column: stratum_column.clone(),
                zero_coverage_strata: (!rosters.is_empty()).then_some(zero_strata),
                observed: observed_strata,
                universes: per_universe,
            })
        }
    };

    let signals = Signals {
        universe: universe_band,
        universe_agreement: agreement_band,
        field_completeness: field_band,
        sample_adequacy: sample_band,
        stratum_balance: stratum_band,
        identity_resolution: identity_band,
    };
    let allow_unknown = spec
        .universe
        .as_ref()
        .is_some_and(|thresholds| thresholds.allow_unknown_universe);
    Ok(Evaluation {
        outcome: signals.outcome(allow_unknown),
        metrics: Metrics {
            universe: universe_metrics,
            rosters: roster_metrics,
            universe_agreement: pairs,
            field_completeness: field_metrics,
            sample_adequacy: sample_metrics,
            identity_resolution: identity,
            stratum_balance: stratum_metrics,
        },
        missing_sample,
        signals,
    })
}

#[cfg(test)]
mod tests {
    use super::{Table, Universe, read_universe};
    use std::collections::BTreeSet;

    #[test]
    fn universe_scope_compares_exact_cell_bytes() {
        let table = Table {
            headers: vec![b"id".to_vec(), b"stratum".to_vec()],
            rows: [
                (b"a", Some(b"CMBS".as_slice())),
                (b"b", Some(b"CMBS ".as_slice())),
                (b"c", Some(b"cmbs".as_slice())),
                (b"d", None),
            ]
            .into_iter()
            .map(|(id, stratum)| vec![Some(id.to_vec()), stratum.map(<[u8]>::to_vec)])
            .collect(),
        };
        let roster = read_universe(
            &Universe {
                name: "sec".into(),
                table,
            },
            &["id".into()],
            Some("stratum"),
            &BTreeSet::from([b"CMBS".as_slice()]),
        )
        .unwrap();
        assert_eq!(
            roster.members.into_keys().collect::<Vec<_>>(),
            [vec![b"a".to_vec()]]
        );
    }
}
