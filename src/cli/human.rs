//! Human-readable output. The wording here is part of the public contract.

use std::fmt::Write;

use crate::refusal::Refusal;
use crate::report::{KeyOut, PackRef, Report};

pub fn render(report: &Report) -> String {
    match &report.refusal {
        Some(refusal) => render_refusal(refusal),
        None => render_verdict(report),
    }
}

fn percent(ratio: f64) -> String {
    format!("{:.2}%", ratio * 100.0)
}

fn key(key: &KeyOut) -> String {
    match key {
        KeyOut::One(text) => text.clone(),
        KeyOut::Many(parts) => parts.join(" / "),
    }
}

fn render_verdict(report: &Report) -> String {
    let mut out = String::new();
    // Writing to a String cannot fail.
    let _ = writeln!(out, "COVERAGE\n\n{}\n", report.outcome.as_str());
    if let Some(spec) = &report.spec {
        let _ = writeln!(out, "Spec: {} ({})", spec.id, spec.claim_type);
    }
    let (Some(inputs), Some(metrics)) = (&report.inputs, &report.metrics) else {
        return out;
    };
    let _ = writeln!(
        out,
        "Observed: {} ({} rows){}",
        inputs.observed.source,
        inputs.observed.rows,
        pack_label(inputs.observed.pack.as_ref())
    );
    let signal = |name: &str| report.policy_signals.get(name).copied().unwrap_or("?");

    let _ = writeln!(out, "\nUniverse: {}", signal("universe_band"));
    if !inputs.stratum_filter.is_empty() {
        let _ = writeln!(
            out,
            "  scope ({}): {}",
            inputs.columns.stratify_by.as_deref().unwrap_or_default(),
            serde_json::json!(inputs.stratum_filter)
        );
    }
    for roster in &metrics.rosters {
        let pack = inputs
            .universes
            .iter()
            .find(|input| input.name == roster.name)
            .and_then(|input| input.pack.as_ref());
        let _ = writeln!(
            out,
            "  {}{}: {} of {} entities ({}), {} missing, {} extra; interval [{}, {}]",
            roster.name,
            pack_label(pack),
            roster.matched_entities,
            roster.claimed_universe_entities,
            percent(roster.entity_coverage_ratio),
            roster.missing_entities,
            roster.extra_entities,
            percent(roster.entity_coverage_interval[0]),
            percent(roster.entity_coverage_interval[1]),
        );
    }
    let universe = &metrics.universe;
    if let (Some(observed), Some(declared), Some(delta)) = (
        &universe.observed_sum,
        &universe.declared_sum,
        &universe.signed_delta,
    ) {
        let _ = writeln!(
            out,
            "  signed sum: {observed} against {declared} declared (delta {delta})"
        );
    }
    if let (Some(observed), Some(declared), Some(ratio)) = (
        &universe.observed_mass,
        &universe.declared_mass,
        universe.mass_coverage_ratio,
    ) {
        let _ = writeln!(
            out,
            "  mass: {observed} of {declared} declared ({})",
            percent(ratio)
        );
        if let Some(pack) = inputs
            .declared_source
            .as_ref()
            .and_then(|source| source.pack.as_ref())
        {
            let _ = writeln!(out, "  declared source:{}", pack_label(Some(pack)));
        }
        match (&universe.over_coverage_delta, &universe.unexplained_gap) {
            (Some(delta), _) => {
                let _ = writeln!(out, "  over the declared total by {delta}");
            }
            (None, Some(gap)) => {
                let _ = writeln!(out, "  unexplained gap: {gap}");
            }
            (None, None) => {}
        }
    }
    if universe.basis == "unknown" {
        let _ = writeln!(
            out,
            "  no universe roster or declared total is bound; coverage is not known"
        );
    }
    if !report.missing_sample.is_empty() {
        let names: Vec<String> = report.missing_sample.iter().map(key).collect();
        let _ = writeln!(
            out,
            "  missing (first {} of {}): {}",
            names.len(),
            universe.missing_entities.unwrap_or(0),
            names.join(", ")
        );
    }

    let _ = writeln!(
        out,
        "Universe agreement: {}",
        signal("universe_agreement_band")
    );
    for pair in &metrics.universe_agreement {
        let _ = writeln!(
            out,
            "  {} vs {}: Jaccard {:.6}, {} only in {}, {} only in {}",
            pair.a, pair.b, pair.jaccard, pair.only_in_a, pair.a, pair.only_in_b, pair.b
        );
    }

    let _ = writeln!(
        out,
        "Field completeness: {}",
        signal("field_completeness_band")
    );
    if let Some(field) = &metrics.field_completeness {
        let mass = field
            .mass_ratio
            .map(|ratio| format!(", {} by mass", percent(ratio)))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "  {}: {} of {} entities have a value ({} by count{mass})",
            field.value_column,
            field.non_null_count,
            universe.observed_entities,
            percent(field.count_ratio),
        );
    }

    let _ = writeln!(out, "Sample adequacy: {}", signal("sample_adequacy_band"));
    let sample = &metrics.sample_adequacy;
    let mut parts = vec![format!("n={}", sample.n)];
    if let Some(n_indep) = sample.n_indep {
        parts.push(format!("n_indep={n_indep}"));
    }
    if let Some(n_eff) = sample.n_eff {
        parts.push(format!("n_eff={n_eff:.2}"));
    }
    if let Some(share) = sample.top_1_weight_share {
        parts.push(format!("top-1 share={}", percent(share)));
    }
    let _ = writeln!(out, "  {}", parts.join(", "));

    let _ = writeln!(out, "Stratum balance: {}", signal("stratum_balance_band"));
    if let Some(strata) = &metrics.stratum_balance
        && let Some(zero) = strata.zero_coverage_strata
    {
        let _ = writeln!(out, "  {}: {zero} strata with no coverage", strata.column);
    }

    let _ = writeln!(
        out,
        "Identity resolution: {}",
        signal("identity_resolution_band")
    );
    if let Some(identity) = &metrics.identity_resolution {
        let _ = writeln!(
            out,
            "  {} resolved, {} unresolved, {} ambiguous",
            identity.resolved_entities, identity.unresolved_entities, identity.ambiguous_entities
        );
    }
    out
}

fn pack_label(pack: Option<&PackRef>) -> String {
    pack.map(|pack| format!(" [pack {}#{}]", pack.pack_id, pack.member))
        .unwrap_or_default()
}

fn render_refusal(refusal: &Refusal) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "COVERAGE\n\nREFUSAL\n");
    let _ = writeln!(out, "{}: {}", refusal.code, refusal.message);
    if let Some(detail) = refusal.detail.as_object() {
        for (name, value) in detail {
            if name == "hint" {
                continue;
            }
            let shown = match value {
                serde_json::Value::String(text) => text.clone(),
                other => other.to_string(),
            };
            let _ = writeln!(out, "  {name}: {shown}");
        }
        if let Some(hint) = detail.get("hint").and_then(serde_json::Value::as_str) {
            let _ = writeln!(out, "\nNext: {hint}");
        }
    }
    out
}
