//! The command-line tool: paths, lock checks, output formatting, witness
//! records and the agent discovery surfaces. The evaluation itself lives in
//! [`crate::engine`].

pub mod args;
mod doctor;
mod human;
mod input;
mod pack_input;
mod witness;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::PathBuf;

use clap::{CommandFactory, FromArgMatches};
use cmdrvl_core::exact_decimal::ExactDecimal;
use serde_json::json;

use crate::engine::{Request, Universe};
use crate::memory::parse_declared_total;
use crate::refusal::{Refusal, RefusalCode, refuse};
use crate::report::{
    ColumnsInfo, DeclaredInfo, FileInfo, Inputs, Outcome, Report, SpecInfo, UniverseInfo,
};
use crate::spec::{Columns, Spec};

use args::{Args, Command, RobotDocsAction};
use input::{Loaded, Locks};

/// The operator contract, compiled in. `--describe` and `capabilities --json`
/// print it verbatim.
pub(crate) const OPERATOR_JSON: &str = include_str!("../../operator.json");

/// JSON Schema for `coverage.report.v0`, compiled in for `--schema`.
const REPORT_SCHEMA: &str = include_str!("../../docs/coverage.report.v0.schema.json");

/// JSON Schema for `coverage.spec.v0`, compiled in for `--input-schema`.
const SPEC_SCHEMA: &str = include_str!("../../docs/coverage.spec.v0.schema.json");

/// Run the tool with the process arguments. Returns the exit code.
pub fn run() -> u8 {
    match dispatch(std::env::args_os().collect()) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("coverage: {error}");
            2
        }
    }
}

fn dispatch(argv: Vec<std::ffi::OsString>) -> std::io::Result<u8> {
    // These work with no other arguments and win over everything else.
    // Everything after a bare `--` is a file name, whatever it looks like.
    let has = |flag: &str| {
        argv.iter()
            .skip(1)
            .take_while(|arg| *arg != "--")
            .any(|arg| arg == flag)
    };
    if has("--version") {
        println!("coverage {}", env!("CARGO_PKG_VERSION"));
        return Ok(0);
    }
    if has("--describe") {
        println!("{OPERATOR_JSON}");
        return Ok(0);
    }
    if has("--schema") {
        print!("{REPORT_SCHEMA}");
        return Ok(0);
    }
    if has("--input-schema") {
        print!("{SPEC_SCHEMA}");
        return Ok(0);
    }

    let mut command = Args::command();
    let no_color = std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty())
        || std::env::var_os("TERM").is_some_and(|value| value == "dumb");
    if no_color {
        command = command.color(clap::ColorChoice::Never);
    }
    let args = match command
        .try_get_matches_from(argv)
        .and_then(|matches| Args::from_arg_matches(&matches))
    {
        Ok(args) => args,
        Err(error) => {
            let code = match error.kind() {
                clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion => 0,
                _ => 2,
            };
            error.print()?;
            return Ok(code);
        }
    };

    if args.robot_triage {
        return doctor::emit_robot_triage();
    }
    match &args.command {
        Some(Command::Witness { action }) => return witness::run(action),
        Some(Command::Capabilities(flag)) => return doctor::emit_capabilities(flag.json),
        Some(Command::RobotDocs { action }) => {
            let (None | Some(RobotDocsAction::Guide)) = action;
            return doctor::emit_robot_docs();
        }
        Some(Command::Doctor(doctor_args)) => return doctor::run(doctor_args),
        None => {}
    }

    let (Some(observed), Some(spec)) = (&args.observed, &args.spec) else {
        eprintln!("error: the following required arguments were not provided:");
        if args.observed.is_none() {
            eprintln!("  <OBSERVED>");
        }
        if args.spec.is_none() {
            eprintln!("  --spec <PATH>");
        }
        eprintln!();
        eprintln!("Usage: coverage <OBSERVED> --spec <SPEC> [OPTIONS]");
        eprintln!();
        eprintln!("For more information, try '--help'.");
        return Ok(2);
    };
    run_evaluation(&args, observed, spec)
}

/// Everything a run read, for the witness record.
#[derive(Default)]
struct Trail {
    spec: Option<SpecInfo>,
    files: Vec<Loaded>,
}

/// `NAME=PATH`.
fn parse_universe(binding: &str) -> Result<(String, PathBuf), Refusal> {
    match binding.split_once('=') {
        Some((name, path)) if !name.is_empty() && !path.is_empty() => {
            Ok((name.to_owned(), PathBuf::from(path)))
        }
        _ => Err(refuse(
            RefusalCode::BadSpec,
            json!({ "problem": format!("--universe `{binding}` is not NAME=PATH") }),
        )),
    }
}

#[derive(Default)]
struct RosterKeys {
    fallback: Vec<String>,
    overrides: BTreeMap<String, Vec<String>>,
}

fn resolve_roster_keys(
    flags: &[String],
    bindings: &[(String, PathBuf)],
    observed_key: &[String],
) -> Result<RosterKeys, Refusal> {
    let mut keys = RosterKeys::default();
    for flag in flags {
        let bad_key = |problem: &str| {
            refuse(
                RefusalCode::BadSpec,
                json!({
                    "flag": "--universe-key", "binding": flag, "problem": problem,
                }),
            )
        };
        let (alias, columns) = match flag.split_once('=') {
            Some((alias, columns)) => (Some(alias), columns),
            None => (None, flag.as_str()),
        };
        let columns: Vec<String> = columns.split(',').map(str::to_owned).collect();
        if columns.iter().any(String::is_empty) || columns.len() != observed_key.len() {
            return Err(bad_key(
                "supply one nonempty column per observed key column",
            ));
        }
        if let Some(alias) = alias {
            if !bindings.iter().any(|(name, _)| name == alias) {
                return Err(bad_key("unknown universe alias"));
            }
            if keys.overrides.insert(alias.to_owned(), columns).is_some() {
                return Err(bad_key("duplicate universe key mapping"));
            }
        } else {
            if !keys.fallback.is_empty() {
                return Err(bad_key("duplicate fallback universe key"));
            }
            keys.fallback = columns;
        }
    }
    if keys.fallback.is_empty() {
        keys.fallback = observed_key.to_vec();
    }
    Ok(keys)
}

/// The spec's columns with the command-line overrides applied.
fn resolve_columns(spec: &Spec, args: &Args) -> Columns {
    let pick = |flag: &Option<String>, spec: &Option<String>| flag.clone().or_else(|| spec.clone());
    Columns {
        key: if args.key.is_empty() {
            spec.columns.key.clone()
        } else {
            args.key.clone()
        },
        value: pick(&args.value, &spec.columns.value),
        weight: pick(&args.weight, &spec.columns.weight),
        sum: pick(&args.sum_column, &spec.columns.sum),
        canon_status: pick(&args.canon_status_col, &spec.columns.canon_status),
        origin: pick(&args.origin_col, &spec.columns.origin),
        decoding_claim_id: pick(&args.decoding_claim_col, &spec.columns.decoding_claim_id),
        stratify_by: pick(&args.stratify_by, &spec.columns.stratify_by),
        stratum_filter: if args.stratum.is_empty() {
            spec.columns.stratum_filter.clone()
        } else {
            args.stratum.clone()
        },
    }
}

fn evaluate_files(
    args: &Args,
    observed_path: &std::path::Path,
    spec_path: &std::path::Path,
    trail: &mut Trail,
) -> Result<Report, Refusal> {
    let spec_bytes = std::fs::read(spec_path).map_err(|error| {
        refuse(
            RefusalCode::Io,
            json!({ "input": "spec", "path": spec_path.to_string_lossy(), "error": error.to_string() }),
        )
    })?;
    trail.files.push(Loaded::from_bytes(spec_path, &spec_bytes));
    let spec = Spec::parse(&spec_bytes)?;
    let spec_info = SpecInfo::from_bytes(&spec, &spec_bytes);
    trail.spec = Some(spec_info.clone());

    if args.declared_total.is_some() && args.declared.is_some() {
        return Err(refuse(RefusalCode::AmbiguousDenominator, json!({})));
    }
    if args.declared.is_none() && (args.declared_field.is_some() || args.declared_row.is_some()) {
        return Err(refuse(
            RefusalCode::BadSpec,
            json!({
                "problem": "--declared-field and --declared-row require --declared",
            }),
        ));
    }
    let bindings = args
        .universe
        .iter()
        .map(|binding| parse_universe(binding))
        .collect::<Result<Vec<_>, _>>()?;
    let columns = resolve_columns(&spec, args);
    let keys = resolve_roster_keys(&args.universe_key, &bindings, &columns.key)?;
    let mut locks = Locks::load(&args.lock)?;
    locks.delimiter = args.delimiter;

    let (observed_file, observed) = input::load_table("observed", observed_path, &locks)?;
    trail.files.push(observed_file.clone());
    let (decoding, ancestry) = match &args.decoding {
        Some(path) => {
            let (file, ancestry) = input::load_decoding(path, &locks)?;
            trail.files.push(file.clone());
            (
                Some(FileInfo {
                    source: file.source,
                    content_hash: file.sha256,
                    rows: ancestry.len() as u64,
                    pack: file.pack.map(|pin| pin.reference),
                }),
                Some(ancestry),
            )
        }
        None => (None, None),
    };

    let mut universes = Vec::with_capacity(bindings.len());
    let mut universe_info = Vec::with_capacity(bindings.len());
    for (name, path) in bindings {
        let (file, table) = input::load_table(&format!("universe:{name}"), &path, &locks)?;
        universe_info.push(UniverseInfo {
            name: name.clone(),
            source: file.source.clone(),
            content_hash: file.sha256.clone(),
            rows: table.rows.len() as u64,
            pack: file.pack.as_ref().map(|pin| pin.reference.clone()),
            key_columns: keys
                .overrides
                .get(&name)
                .filter(|key| **key != keys.fallback)
                .cloned(),
        });
        trail.files.push(file);
        universes.push(Universe { name, table });
    }

    let mut declared_source = None;
    let declared_total: Option<ExactDecimal> = match (&args.declared_total, &args.declared) {
        (Some(text), _) => Some(parse_declared_total(text, columns.sum.is_some())?),
        (None, Some(path)) => {
            let (file, total) = input::load_declared(
                path,
                &locks,
                args.declared_field.as_deref(),
                args.declared_row.as_deref(),
                columns.sum.is_some(),
            )?;
            declared_source = Some(DeclaredInfo {
                source: file.source.clone(),
                content_hash: file.sha256.clone(),
                pack: file.pack.as_ref().map(|pin| pin.reference.clone()),
                field: args.declared_field.clone(),
                row_selector: args.declared_row.clone(),
            });
            trail.files.push(file);
            Some(total)
        }
        (None, None) => None,
    };

    let request = Request {
        spec: &spec,
        columns: &columns,
        universe_key: &keys.fallback,
        observed: &observed,
        universes: &universes,
        declared_total: declared_total.as_ref(),
        sample_limit: args.sample_missing,
    };
    Ok(Report::from_evaluation(
        crate::engine::evaluate_with_universe_keys(&request, &keys.overrides, ancestry.as_ref())?,
        spec_info,
        Inputs {
            observed: FileInfo {
                source: observed_file.source,
                content_hash: observed_file.sha256,
                rows: observed.rows.len() as u64,
                pack: observed_file.pack.map(|pin| pin.reference),
            },
            universes: universe_info,
            declared_total: declared_total.as_ref().map(ExactDecimal::to_key_string),
            declared_source,
            decoding,
            columns: ColumnsInfo::resolved(&columns, &keys.fallback),
            stratum_filter: columns.sorted_strata(),
            locks: locks.info(),
        },
    ))
}

/// Evaluate, print the result, record the run.
fn run_evaluation(
    args: &Args,
    observed_path: &std::path::Path,
    spec_path: &std::path::Path,
) -> std::io::Result<u8> {
    let mut trail = Trail::default();
    let report = evaluate_files(args, observed_path, spec_path, &mut trail)
        .unwrap_or_else(|refusal| Report::refused(trail.spec.clone(), refusal));
    let exit_code = report.outcome.exit_code();

    let output = if args.json {
        let mut line = serde_json::to_string(&report)?;
        line.push('\n');
        line.into_bytes()
    } else {
        human::render(&report).into_bytes()
    };
    // JSON always goes to stdout. Human refusals go to stderr. `--out`
    // takes whichever it would have been.
    if let Some(path) = &args.out {
        std::fs::write(path, &output)?;
    } else if !args.json && report.outcome == Outcome::Refusal {
        std::io::stderr().write_all(&output)?;
    } else {
        let mut stdout = std::io::stdout();
        stdout.write_all(&output)?;
        stdout.flush()?;
    }

    if !args.no_witness {
        let mut inputs = Vec::new();
        let mut seen_manifests = BTreeSet::new();
        let mut packs = BTreeSet::new();
        for file in trail.files {
            if let Some(pin) = file.pack {
                if seen_manifests.insert((pin.manifest_path.clone(), pin.manifest_hash.clone())) {
                    inputs.push(witness::WitnessInput {
                        path: pin.manifest_path,
                        hash: Some(pin.manifest_hash),
                        bytes: Some(pin.manifest_bytes),
                    });
                }
                packs.insert((pin.reference, pin.role));
            }
            inputs.push(witness::WitnessInput {
                path: file.source,
                hash: Some(file.blake3),
                bytes: Some(file.bytes),
            });
        }
        let mut params = json!({
                "spec_id": report.spec.as_ref().map(|spec| spec.id.as_str()),
                "spec_sha256": report.spec.as_ref().map(|spec| spec.sha256.as_str()),
                "universes": args.universe,
                "declared_total": args.declared_total,
                "locks": args.lock.iter().map(|path| path.to_string_lossy()).collect::<Vec<_>>(),
                "sample_missing": args.sample_missing,
                "json": args.json,
        });
        if !packs.is_empty() {
            params["packs"] = json!(
                packs
                    .into_iter()
                    .map(|(pack, role)| json!({
                        "pack_id": pack.pack_id, "member": pack.member, "role": role,
                    }))
                    .collect::<Vec<_>>()
            );
        }
        if let Some(field) = &args.declared_field {
            params["declared_field"] = json!(field);
        }
        if let Some(selector) = &args.declared_row {
            params["declared_row"] = json!(selector);
        }
        if !args.universe_key.is_empty() {
            params["universe_key"] = json!(args.universe_key);
        }
        if let Some(inputs) = &report.inputs
            && !inputs.stratum_filter.is_empty()
        {
            params["stratum_filter"] = json!(inputs.stratum_filter);
        }
        let facts = witness::RunFacts {
            inputs,
            params,
            outcome: report.outcome.as_str(),
            exit_code,
            output,
        };
        // A witness failure never changes the verdict or the exit code.
        if let Err(error) = witness::record_run(facts) {
            eprintln!("coverage: witness: {error}");
        }
    }

    Ok(exit_code)
}
