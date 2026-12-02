//! Typed refusals. A refusal says why no verdict was produced and what to do
//! next. It is never a guess, and it is never a pass.

pub use cmdrvl_core::refusal::Refusal;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalCode {
    Io,
    UnreadableTable,
    EmptyInput,
    BadSpec,
    MissingColumn,
    DuplicateKey,
    BadCell,
    NegativeWeight,
    ZeroTotalWeight,
    NonFiniteValue,
    AmbiguousDenominator,
    BadDenominator,
    InputDrift,
    InputNotLocked,
}

impl RefusalCode {
    pub const ALL: [RefusalCode; 14] = [
        RefusalCode::Io,
        RefusalCode::UnreadableTable,
        RefusalCode::EmptyInput,
        RefusalCode::BadSpec,
        RefusalCode::MissingColumn,
        RefusalCode::DuplicateKey,
        RefusalCode::BadCell,
        RefusalCode::NegativeWeight,
        RefusalCode::ZeroTotalWeight,
        RefusalCode::NonFiniteValue,
        RefusalCode::AmbiguousDenominator,
        RefusalCode::BadDenominator,
        RefusalCode::InputDrift,
        RefusalCode::InputNotLocked,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            RefusalCode::Io => "E_IO",
            RefusalCode::UnreadableTable => "E_UNREADABLE_TABLE",
            RefusalCode::EmptyInput => "E_EMPTY_INPUT",
            RefusalCode::BadSpec => "E_BAD_SPEC",
            RefusalCode::MissingColumn => "E_MISSING_COLUMN",
            RefusalCode::DuplicateKey => "E_DUPLICATE_KEY",
            RefusalCode::BadCell => "E_BAD_CELL",
            RefusalCode::NegativeWeight => "E_NEGATIVE_WEIGHT",
            RefusalCode::ZeroTotalWeight => "E_ZERO_TOTAL_WEIGHT",
            RefusalCode::NonFiniteValue => "E_NON_FINITE_VALUE",
            RefusalCode::AmbiguousDenominator => "E_AMBIGUOUS_DENOMINATOR",
            RefusalCode::BadDenominator => "E_BAD_DENOMINATOR",
            RefusalCode::InputDrift => "E_INPUT_DRIFT",
            RefusalCode::InputNotLocked => "E_INPUT_NOT_LOCKED",
        }
    }

    pub const fn reason(self) -> &'static str {
        match self {
            RefusalCode::Io => "cannot read a file",
            RefusalCode::UnreadableTable => "an input cannot be read as a table",
            RefusalCode::EmptyInput => "an input has no data rows",
            RefusalCode::BadSpec => "the coverage spec is malformed or contradicts itself",
            RefusalCode::MissingColumn => "a declared column is not in the input",
            RefusalCode::DuplicateKey => "an entity key appears on more than one row",
            RefusalCode::BadCell => "a cell cannot be read as what its column is declared to hold",
            RefusalCode::NegativeWeight => "a weight is negative",
            RefusalCode::ZeroTotalWeight => "the weights on value-bearing rows sum to zero",
            RefusalCode::NonFiniteValue => "a value or weight is NaN or infinite",
            RefusalCode::AmbiguousDenominator => {
                "both --declared-total and --declared were supplied"
            }
            RefusalCode::BadDenominator => "the declared total is not a positive decimal number",
            RefusalCode::InputDrift => "input bytes differ from the lockfile hash",
            RefusalCode::InputNotLocked => "an input file is not pinned in the lockfile",
        }
    }

    pub const fn next_step(self) -> &'static str {
        match self {
            RefusalCode::Io => "check the path and permissions, then run again",
            RefusalCode::UnreadableTable => {
                "fix or re-export the file (CSV, TSV, JSONL, Parquet or XLSX); for a workbook with several sheets write FILE.xlsx#Sheet"
            }
            RefusalCode::EmptyInput => "bind a file that has at least one data row",
            RefusalCode::BadSpec => "fix the spec; `coverage --input-schema` prints its schema",
            RefusalCode::MissingColumn => {
                "name a column that exists, in the spec's `columns` or with the matching flag"
            }
            RefusalCode::DuplicateKey => {
                "aggregate to one row per entity upstream, or widen --key to the real grain"
            }
            RefusalCode::BadCell => "repair the cell upstream; coverage does not guess or impute",
            RefusalCode::NegativeWeight => {
                "use a non-negative balance column as the weight, or net the rows upstream"
            }
            RefusalCode::ZeroTotalWeight => {
                "check the weight column: no value-bearing row carries any weight"
            }
            RefusalCode::NonFiniteValue => "replace or drop the non-finite cell upstream",
            RefusalCode::AmbiguousDenominator => "pass only one of --declared-total and --declared",
            RefusalCode::BadDenominator => {
                "pass a positive plain decimal, for example --declared-total 450000000"
            }
            RefusalCode::InputDrift => {
                "the file changed after it was locked: restore the locked bytes or lock the new file"
            }
            RefusalCode::InputNotLocked => {
                "add the file to the lockfile, or drop --lock if it is not meant to be pinned"
            }
        }
    }
}

/// Build the family refusal (`cmdrvl_core::refusal::Refusal`). `detail` must
/// be a JSON object; the code's standing advice is added to it as `hint`.
pub fn refuse(code: RefusalCode, mut detail: Value) -> Refusal {
    if let Value::Object(map) = &mut detail {
        map.insert("hint".to_owned(), Value::from(code.next_step()));
    }
    Refusal {
        code: code.as_str().to_owned(),
        message: code.reason().to_owned(),
        detail,
        next_command: None,
    }
}
