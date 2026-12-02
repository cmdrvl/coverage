//! Reading the bound files: tables through `cmdrvl-tabular`, the declared
//! total, and `lock.v0` verification through `cmdrvl-core`.

use std::path::{Path, PathBuf};

use cmdrvl_core::exact_decimal::ExactDecimal;
use cmdrvl_core::hash::{Algorithm, hash_bytes};
use cmdrvl_core::lockfile::{self, LockV0, MemberVerdict};
use cmdrvl_tabular::{CsvOptions, OpenOptions, RefusalCode as ReaderCode, SheetSel};
use serde_json::{Value, json};

use crate::decimal::{NumberError, parse_number};
use crate::engine::Table;
use crate::refusal::{Refusal, RefusalCode, refuse};
use crate::report::LockInfo;

/// A file that was read: where it is and what its bytes hash to.
#[derive(Debug, Clone)]
pub struct Loaded {
    /// The path as the caller wrote it, including any `#Sheet`.
    pub source: String,
    pub sha256: String,
    pub blake3: String,
    pub bytes: u64,
}

/// Split `FILE.xlsx#Sheet` into the file and the sheet. A path that exists
/// as written is never split, so a `#` in a file name still works.
fn split_sheet(path: &Path) -> (PathBuf, Option<String>) {
    if path.exists() {
        return (path.to_path_buf(), None);
    }
    let text = path.to_string_lossy();
    match text.rsplit_once('#') {
        Some((file, sheet)) if !file.is_empty() && !sheet.is_empty() => {
            (PathBuf::from(file), Some(sheet.to_owned()))
        }
        _ => (path.to_path_buf(), None),
    }
}

/// The delimiter of an `E_DIALECT` refusal that names exactly one candidate
/// (`"0x2c"`), which is how the reader reports a one-column file.
fn lone_candidate(refusal: &cmdrvl_tabular::Refusal) -> Option<u8> {
    match refusal.context.get("candidates")?.as_array()?.as_slice() {
        [only] => u8::from_str_radix(only.as_str()?.strip_prefix("0x")?, 16).ok(),
        _ => None,
    }
}

/// `--delimiter`: comma, tab, semicolon, pipe, caret, `0xNN`, or one ASCII
/// character. The same spellings `rvl` and `shape` take.
pub fn parse_delimiter(raw: &str) -> Result<u8, String> {
    let lower = raw.to_ascii_lowercase();
    let byte = match lower.as_str() {
        "comma" => b',',
        "tab" => b'\t',
        "semicolon" => b';',
        "pipe" => b'|',
        "caret" => b'^',
        _ => match lower.strip_prefix("0x") {
            Some(hex) if hex.len() == 2 => u8::from_str_radix(hex, 16)
                .map_err(|_| "invalid hex delimiter; expected 0xNN".to_owned())?,
            Some(_) => return Err("invalid hex delimiter; expected 0xNN".to_owned()),
            None => match raw.as_bytes() {
                [byte] => *byte,
                _ => return Err("delimiter must be a name, 0xNN or one ASCII character".to_owned()),
            },
        },
    };
    if !byte.is_ascii() || matches!(byte, b'"' | b'\n' | b'\r' | 0) {
        return Err(format!("invalid delimiter byte 0x{byte:02X}"));
    }
    Ok(byte)
}

fn io(input: &str, path: &Path, error: &std::io::Error) -> Refusal {
    refuse(
        RefusalCode::Io,
        json!({ "input": input, "path": path.to_string_lossy(), "error": error.to_string() }),
    )
}

/// Read `path` as raw bytes, check it against the locks, then read it as a
/// table. `input` names the role in refusals: `observed`, `universe:NAME`.
pub fn load_table(input: &str, path: &Path, locks: &Locks) -> Result<(Loaded, Table), Refusal> {
    let (file, sheet) = split_sheet(path);
    let bytes = std::fs::read(&file).map_err(|error| io(input, &file, &error))?;
    locks.verify(input, &file, &bytes)?;
    let loaded = Loaded {
        source: path.to_string_lossy().into_owned(),
        sha256: hash_bytes(Algorithm::Sha256, &bytes),
        blake3: hash_bytes(Algorithm::Blake3, &bytes),
        bytes: bytes.len() as u64,
    };
    drop(bytes);

    let reader_refusal = |refusal: cmdrvl_tabular::Refusal| {
        let code = match refusal.code {
            ReaderCode::EIo => RefusalCode::Io,
            ReaderCode::EEmpty => RefusalCode::EmptyInput,
            _ => RefusalCode::UnreadableTable,
        };
        refuse(
            code,
            json!({
                "input": input,
                "path": file.to_string_lossy(),
                "reader_code": refusal.code.as_str(),
                "reader_detail": refusal.detail,
                "reader_context": refusal.context,
            }),
        )
    };
    let open = |delimiter: Option<u8>| {
        cmdrvl_tabular::open(
            &file,
            &OpenOptions {
                sheet: sheet.as_deref().map(SheetSel::parse),
                csv: CsvOptions {
                    delimiter,
                    ..CsvOptions::default()
                },
                ..OpenOptions::default()
            },
        )
    };
    let mut opened = match open(locks.delimiter) {
        // The reader will not name a delimiter for a file that no delimiter
        // splits into more than one column. That is a one-column table, the
        // usual shape of a roster, and reading it as one column is not a
        // guess. Two delimiters that both fit is ambiguous, and stays refused.
        Err(refusal) if refusal.code == ReaderCode::EDialect => match lone_candidate(&refusal) {
            Some(delimiter) => open(Some(delimiter)).map_err(reader_refusal)?,
            None => return Err(reader_refusal(refusal)),
        },
        other => other.map_err(reader_refusal)?,
    };
    let headers = opened.headers().to_vec();
    let mut rows = Vec::new();
    for row in opened.rows() {
        let row = row.map_err(reader_refusal)?;
        rows.push(
            row.cells
                .into_iter()
                .map(|cell| match cell {
                    cmdrvl_tabular::Cell::Null => None,
                    cmdrvl_tabular::Cell::Text(bytes) => Some(bytes),
                })
                .collect(),
        );
    }
    if rows.is_empty() {
        return Err(refuse(
            RefusalCode::EmptyInput,
            json!({ "input": input, "path": file.to_string_lossy() }),
        ));
    }
    Ok((loaded, Table { headers, rows }))
}

fn bad_denominator(problem: &str, seen: Value) -> Refusal {
    refuse(
        RefusalCode::BadDenominator,
        json!({ "problem": problem, "seen": seen }),
    )
}

/// A declared total must be a positive, finite, plain decimal.
pub fn parse_declared_total(text: &str) -> Result<ExactDecimal, Refusal> {
    match parse_number(text.as_bytes()) {
        Ok(value) if !value.is_negative() && !value.is_zero() => Ok(value),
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

/// Read the declared total from a file: a JSON object with a
/// `declared_total` member, or a table with a `declared_total` column and
/// exactly one row.
pub fn load_declared(path: &Path, locks: &Locks) -> Result<(Loaded, ExactDecimal), Refusal> {
    const INPUT: &str = "declared";
    let bytes = std::fs::read(path).map_err(|error| io(INPUT, path, &error))?;
    let is_json = bytes.trim_ascii_start().first() == Some(&b'{');
    if !is_json {
        let (loaded, table) = load_table(INPUT, path, locks)?;
        let columns: Vec<usize> = (0..table.headers.len())
            .filter(|&index| table.headers[index] == b"declared_total")
            .collect();
        let (&[column], [row]) = (columns.as_slice(), table.rows.as_slice()) else {
            return Err(bad_denominator(
                "expected one `declared_total` column and exactly one row",
                json!({ "declared_total_columns": columns.len(), "rows": table.rows.len() }),
            ));
        };
        let cell = row[column].as_deref().unwrap_or_default();
        let total = parse_declared_total(&String::from_utf8_lossy(cell))?;
        return Ok((loaded, total));
    }

    locks.verify(INPUT, path, &bytes)?;
    let document: Value = serde_json::from_slice(&bytes)
        .map_err(|error| bad_denominator("the file is not valid JSON", json!(error.to_string())))?;
    let total = match &document["declared_total"] {
        Value::String(text) => parse_declared_total(text)?,
        // A whole number survives JSON parsing exactly; a fraction may not.
        Value::Number(number) if number.is_u64() || number.is_i64() => {
            parse_declared_total(&number.to_string())?
        }
        Value::Number(number) => {
            return Err(bad_denominator(
                "write a fractional declared_total as a JSON string so it is read exactly",
                json!(number),
            ));
        }
        other => {
            return Err(bad_denominator(
                "the file has no `declared_total` string or number",
                other.clone(),
            ));
        }
    };
    let loaded = Loaded {
        source: path.to_string_lossy().into_owned(),
        sha256: hash_bytes(Algorithm::Sha256, &bytes),
        blake3: hash_bytes(Algorithm::Blake3, &bytes),
        bytes: bytes.len() as u64,
    };
    Ok((loaded, total))
}

/// The lockfiles named with `--lock`, parsed once.
#[derive(Default)]
pub struct Locks {
    locks: Vec<(String, LockV0)>,
    /// `--delimiter`, for the CSV inputs. It travels with the locks because
    /// both are "how to read every bound file".
    pub delimiter: Option<u8>,
}

impl Locks {
    pub fn load(paths: &[PathBuf]) -> Result<Locks, Refusal> {
        let mut locks: Vec<(String, LockV0)> = Vec::new();
        for path in paths {
            let label = path.to_string_lossy().into_owned();
            // The same lockfile named twice must not make its own members
            // look ambiguous.
            if locks.iter().any(|(seen, _)| *seen == label) {
                continue;
            }
            let text =
                std::fs::read_to_string(path).map_err(|error| io("lockfile", path, &error))?;
            let lock = lockfile::parse(&text).map_err(|refusal| {
                refuse(
                    RefusalCode::Io,
                    json!({
                        "input": "lockfile",
                        "path": label,
                        "error": format!("not a usable lock.v0 lockfile: {refusal:?}"),
                    }),
                )
            })?;
            locks.push((label, lock));
        }
        Ok(Locks {
            locks,
            delimiter: None,
        })
    }

    /// Every bound input must be pinned by the locks, when there are any.
    fn verify(&self, input: &str, path: &Path, bytes: &[u8]) -> Result<(), Refusal> {
        if self.locks.is_empty() {
            return Ok(());
        }
        let label = path.to_string_lossy();
        let locks: Vec<&LockV0> = self.locks.iter().map(|(_, lock)| lock).collect();
        let lockfiles: Vec<&str> = self.locks.iter().map(|(path, _)| path.as_str()).collect();
        match lockfile::verify_member_in_locks(&locks, &label, bytes) {
            Ok(MemberVerdict::Verified { .. }) => Ok(()),
            Ok(MemberVerdict::NotLocked) => Err(refuse(
                RefusalCode::InputNotLocked,
                json!({ "input": input, "path": label, "lockfiles": lockfiles }),
            )),
            Ok(MemberVerdict::Drift {
                member,
                expected,
                observed,
            }) => Err(refuse(
                RefusalCode::InputDrift,
                json!({
                    "input": input,
                    "path": label,
                    "member": member,
                    "expected_hash": expected,
                    "actual_hash": observed,
                }),
            )),
            Err(refusal) => Err(refuse(
                RefusalCode::Io,
                json!({
                    "input": "lockfile",
                    "path": lockfiles,
                    "error": format!("not a usable lock.v0 lockfile: {refusal:?}"),
                }),
            )),
        }
    }

    pub fn info(&self) -> Vec<LockInfo> {
        self.locks
            .iter()
            .map(|(path, lock)| LockInfo {
                lockfile: path.clone(),
                lock_hash: lock.lock_hash.clone(),
            })
            .collect()
    }
}
