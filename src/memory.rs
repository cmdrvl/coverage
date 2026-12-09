//! Evaluate CSV and TSV bytes without file, clock, environment, or network I/O.

use cmdrvl_core::exact_decimal::ExactDecimal;
use cmdrvl_core::hash::{Algorithm, hash_bytes};
use cmdrvl_tabular::{CsvOptions as ReaderCsvOptions, Format, OpenOptions};
use serde_json::{Value, json};

use crate::decimal::{NumberError, parse_number};
use crate::engine::{Request, Table, Universe};
use crate::refusal::{Refusal, RefusalCode, refuse};
use crate::report::{ColumnsInfo, FileInfo, Inputs, Report, SpecInfo, UniverseInfo};
use crate::spec::{Columns, Spec};

/// A caller-supplied label and unchanged CSV or TSV bytes.
#[derive(Clone, Copy)]
pub struct CsvInput<'a> {
    pub source: &'a str,
    pub bytes: &'a [u8],
}

#[derive(Clone, Copy)]
pub struct CsvUniverse<'a> {
    pub name: &'a str,
    pub input: CsvInput<'a>,
}

pub struct CsvRequest<'a> {
    pub observed: CsvInput<'a>,
    pub spec: &'a [u8],
    pub universes: &'a [CsvUniverse<'a>],
    pub options: CsvOptions<'a>,
}

pub struct CsvOptions<'a> {
    /// Fully resolved columns, or the original spec columns when absent.
    pub columns: Option<&'a Columns>,
    pub universe_key: &'a [String],
    pub declared_total: Option<&'a str>,
    pub delimiter: Option<u8>,
    pub sample_limit: usize,
}

impl Default for CsvOptions<'_> {
    fn default() -> Self {
        Self {
            columns: None,
            universe_key: &[],
            declared_total: None,
            delimiter: None,
            sample_limit: 25,
        }
    }
}

pub fn parse_csv_bytes_to_table(bytes: &[u8]) -> Result<Table, Refusal> {
    read_csv(
        "observed",
        CsvInput {
            source: "input.csv",
            bytes,
        },
        None,
    )
}

/// Construct the same report as the CLI, including typed refusal reports.
/// The caller supplies bytes and labels. File pinning and witness writes are CLI operations.
pub fn evaluate_csv_bytes(request: &CsvRequest<'_>) -> Report {
    let spec = match Spec::parse(request.spec) {
        Ok(spec) => spec,
        Err(refusal) => return Report::refused(None, refusal),
    };
    let spec_info = SpecInfo::from_bytes(&spec, request.spec);
    evaluate_csv(request, &spec, &spec_info)
        .unwrap_or_else(|refusal| Report::refused(Some(spec_info), refusal))
}

fn evaluate_csv(
    request: &CsvRequest<'_>,
    spec: &Spec,
    spec_info: &SpecInfo,
) -> Result<Report, Refusal> {
    let options = &request.options;
    let columns = options.columns.unwrap_or(&spec.columns);
    let observed = read_csv("observed", request.observed, options.delimiter)?;
    let mut universes = Vec::with_capacity(request.universes.len());
    let mut universe_info = Vec::with_capacity(request.universes.len());
    for universe in request.universes {
        let input = universe.input;
        let table = read_csv(
            &format!("universe:{}", universe.name),
            input,
            options.delimiter,
        )?;
        universe_info.push(UniverseInfo {
            name: universe.name.to_owned(),
            source: input.source.to_owned(),
            content_hash: hash_bytes(Algorithm::Sha256, input.bytes),
            rows: table.rows.len() as u64,
            pack: None,
            key_columns: None,
        });
        universes.push(Universe {
            name: universe.name.to_owned(),
            table,
        });
    }
    let declared_total = options
        .declared_total
        .map(|text| parse_declared_total(text, columns.sum.is_some()))
        .transpose()?;
    Ok(Report::from_evaluation(
        crate::evaluate(&Request {
            spec,
            columns,
            universe_key: options.universe_key,
            observed: &observed,
            universes: &universes,
            declared_total: declared_total.as_ref(),
            sample_limit: options.sample_limit,
        })?,
        spec_info.clone(),
        Inputs {
            observed: FileInfo {
                source: request.observed.source.to_owned(),
                content_hash: hash_bytes(Algorithm::Sha256, request.observed.bytes),
                rows: observed.rows.len() as u64,
                pack: None,
            },
            universes: universe_info,
            declared_total: declared_total.as_ref().map(ExactDecimal::to_key_string),
            declared_source: None,
            decoding: None,
            columns: ColumnsInfo::resolved(columns, options.universe_key),
            stratum_filter: columns.sorted_strata(),
            locks: Vec::new(),
        },
    ))
}

fn read_csv(input: &str, source: CsvInput<'_>, delimiter: Option<u8>) -> Result<Table, Refusal> {
    let format = if std::path::Path::new(source.source)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("tsv"))
    {
        Format::Tsv
    } else {
        Format::Csv
    };
    crate::table::read_bytes(
        input,
        source.source,
        source.bytes,
        OpenOptions {
            format: Some(format),
            csv: ReaderCsvOptions {
                delimiter,
                ..ReaderCsvOptions::default()
            },
            ..OpenOptions::default()
        },
    )
}

pub(crate) fn bad_denominator(problem: &str, seen: Value) -> Refusal {
    refuse(
        RefusalCode::BadDenominator,
        json!({ "problem": problem, "seen": seen }),
    )
}

pub(crate) fn parse_declared_total(text: &str, signed: bool) -> Result<ExactDecimal, Refusal> {
    match parse_number(text.as_bytes()) {
        Ok(value) if signed || (!value.is_negative() && !value.is_zero()) => Ok(value),
        Ok(_) => Err(bad_denominator(
            "the declared total must be above zero",
            json!(text),
        )),
        Err(NumberError::NonFinite) => Err(refuse(
            RefusalCode::NonFiniteValue,
            json!({ "input": "declared_total", "seen": text }),
        )),
        Err(NumberError::NotANumber) => Err(bad_denominator(
            "the declared total is not a plain decimal number",
            json!(text),
        )),
    }
}
