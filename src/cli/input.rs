//! Reading the bound files: tables through `cmdrvl-tabular`, the declared
//! total, and `lock.v0` verification through `cmdrvl-core`.

use std::path::{Path, PathBuf};

use cmdrvl_core::exact_decimal::ExactDecimal;
use cmdrvl_core::hash::{Algorithm, hash_bytes};
use cmdrvl_core::lockfile::{self, LockV0, MemberVerdict};
use cmdrvl_tabular::{CsvOptions, OpenOptions, SheetSel};
use serde_json::{Value, json};

use crate::engine::{ClaimOrigins, Table};
use crate::memory::{bad_denominator, parse_declared_total};
use crate::refusal::{Refusal, RefusalCode, refuse};
use crate::report::LockInfo;

use super::pack_input::{self, PackPin};

/// A file that was read: where it is and what its bytes hash to.
#[derive(Debug, Clone)]
pub struct Loaded {
    /// The path as the caller wrote it, including any `#Sheet`.
    pub source: String,
    pub sha256: String,
    pub blake3: String,
    pub bytes: u64,
    pub pack: Option<PackPin>,
}

impl Loaded {
    pub fn from_bytes(source: &Path, bytes: &[u8]) -> Self {
        Self {
            source: source.to_string_lossy().into_owned(),
            sha256: hash_bytes(Algorithm::Sha256, bytes),
            blake3: hash_bytes(Algorithm::Blake3, bytes),
            bytes: bytes.len() as u64,
            pack: None,
        }
    }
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

pub(super) fn io(input: &str, path: &Path, error: &std::io::Error) -> Refusal {
    refuse(
        RefusalCode::Io,
        json!({ "input": input, "path": path.to_string_lossy(), "error": error.to_string() }),
    )
}

/// Read `path` as raw bytes, check it against the locks, then read it as a
/// table. `input` names the role in refusals: `observed`, `universe:NAME`.
pub fn load_table(input: &str, path: &Path, locks: &Locks) -> Result<(Loaded, Table), Refusal> {
    let bound = BoundFile::read(input, path, locks)?;
    let table = bound.table(input, locks.delimiter)?;
    Ok((bound.loaded, table))
}

pub fn load_decoding(path: &Path, locks: &Locks) -> Result<(Loaded, ClaimOrigins), Refusal> {
    use decoding::contracts::claim::{AncestryStatus, parse_claim};

    let bound = BoundFile::read("decoding", path, locks)?;
    let bad_claim = |line: usize, problem: &str| {
        refuse(
            RefusalCode::BadCell,
            json!({"input": "decoding", "row": line, "problem": problem}),
        )
    };
    let mut claims = ClaimOrigins::new();
    for (index, raw) in bound.bytes.split(|byte| *byte == b'\n').enumerate() {
        let line = index + 1;
        let raw = std::str::from_utf8(raw).map_err(|_| bad_claim(line, "expected UTF-8 JSONL"))?;
        if raw.trim().is_empty() {
            continue;
        }
        let claim = parse_claim(raw).map_err(|error| bad_claim(line, &error.reason))?;
        let origins = claim
            .ancestry
            .filter(|ancestry| ancestry.status == AncestryStatus::Known)
            .map(|ancestry| {
                ancestry
                    .origin_source_ids
                    .into_iter()
                    .map(String::into_bytes)
                    .collect()
            })
            .unwrap_or_default();
        if claims
            .insert(claim.claim_id.into_bytes(), origins)
            .is_some()
        {
            return Err(bad_claim(line, "duplicate claim_id"));
        }
    }
    Ok((bound.loaded, claims))
}

struct BoundFile {
    path: PathBuf,
    sheet: Option<String>,
    bytes: Vec<u8>,
    loaded: Loaded,
}

impl BoundFile {
    fn read(input: &str, path: &Path, locks: &Locks) -> Result<Self, Refusal> {
        if let Some(pack) = pack_input::resolve(input, path)? {
            locks.verify_pack(input, path, &pack)?;
            let mut loaded = Loaded::from_bytes(path, &pack.bytes);
            loaded.pack = Some(pack.pin);
            return Ok(Self {
                path: pack.path,
                sheet: pack.sheet,
                bytes: pack.bytes,
                loaded,
            });
        }
        let (file, sheet) = split_sheet(path);
        let bytes = std::fs::read(&file).map_err(|error| io(input, &file, &error))?;
        locks.verify(input, &file, &bytes)?;
        let loaded = Loaded::from_bytes(path, &bytes);
        Ok(Self {
            path: file,
            sheet,
            bytes,
            loaded,
        })
    }

    fn table(&self, input: &str, delimiter: Option<u8>) -> Result<Table, Refusal> {
        crate::table::read_bytes(
            input,
            &self.path.to_string_lossy(),
            &self.bytes,
            OpenOptions {
                sheet: self.sheet.as_deref().map(SheetSel::parse),
                csv: CsvOptions {
                    delimiter,
                    ..CsvOptions::default()
                },
                ..OpenOptions::default()
            },
        )
    }
}

/// Read an explicit field or the default `declared_total` from verified bytes.
pub fn load_declared(
    path: &Path,
    locks: &Locks,
    field: Option<&str>,
    selector: Option<&str>,
    signed: bool,
) -> Result<(Loaded, ExactDecimal), Refusal> {
    const INPUT: &str = "declared";
    let bound = BoundFile::read(INPUT, path, locks)?;
    let bytes = bound
        .bytes
        .strip_prefix(b"\xef\xbb\xbf")
        .unwrap_or(&bound.bytes);
    let extension = bound.path.extension();
    let is_json = extension.is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        || (bytes.trim_ascii_start().first() == Some(&b'{')
            && !extension.is_some_and(|ext| ext.eq_ignore_ascii_case("jsonl")));
    let field = field.unwrap_or("declared_total");
    if !is_json {
        let table = bound.table(INPUT, locks.delimiter)?;
        let column = declared_column(&table, field)?;
        let row = if let Some(selector) = selector {
            let Some((name, value)) = selector
                .split_once('=')
                .filter(|(name, _)| !name.is_empty())
            else {
                return Err(bad_denominator(
                    "expected --declared-row COL=VALUE",
                    json!(selector),
                ));
            };
            let match_column = declared_column(&table, name)?;
            let mut matches = table
                .rows
                .iter()
                .filter(|row| row[match_column].as_deref() == Some(value.as_bytes()));
            match (matches.next(), matches.next()) {
                (Some(row), None) => row,
                _ => {
                    return Err(bad_denominator(
                        "--declared-row must match exactly one row",
                        json!(selector),
                    ));
                }
            }
        } else if let [row] = table.rows.as_slice() {
            row
        } else {
            return Err(bad_denominator(
                "expected exactly one row or an explicit --declared-row",
                json!({ "field": field, "rows": table.rows.len() }),
            ));
        };
        let cell = row[column].as_deref().unwrap_or_default();
        let total = parse_declared_total(&String::from_utf8_lossy(cell), signed)?;
        return Ok((bound.loaded, total));
    }

    if selector.is_some() {
        return Err(bad_denominator(
            "--declared-row requires a table",
            json!(selector),
        ));
    }
    let document: Value = serde_json::from_slice(bytes)
        .map_err(|error| bad_denominator("the file is not valid JSON", json!(error.to_string())))?;
    let value = if field.starts_with('/') {
        if field
            .split('~')
            .skip(1)
            .any(|escape| !escape.starts_with(['0', '1']))
        {
            return Err(bad_denominator("invalid JSON Pointer escape", json!(field)));
        }
        document.pointer(field)
    } else {
        document.get(field)
    };
    let total = match value.unwrap_or(&Value::Null) {
        Value::String(text) => parse_declared_total(text, signed)?,
        // Writers may round a JSON fraction before we ever see its text.
        Value::Number(number) => {
            let text = number.as_str();
            if !text
                .trim_start_matches('-')
                .bytes()
                .all(|byte| byte.is_ascii_digit())
            {
                return Err(bad_denominator(
                    "write a fractional declared_total as a JSON string so it is read exactly",
                    json!(number),
                ));
            }
            parse_declared_total(text, signed)?
        }
        other => {
            return Err(bad_denominator(
                "the requested field has no decimal string or JSON integer",
                json!({ "field": field, "value": other }),
            ));
        }
    };
    Ok((bound.loaded, total))
}

fn declared_column(table: &Table, name: &str) -> Result<usize, Refusal> {
    let mut matches = table
        .headers
        .iter()
        .enumerate()
        .filter_map(|(index, header)| (header == name.as_bytes()).then_some(index));
    match (matches.next(), matches.next()) {
        (Some(index), None) => Ok(index),
        _ => Err(bad_denominator(
            "expected exactly one column with the requested name",
            json!({ "field": name }),
        )),
    }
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
            if path.is_dir() && path.join("manifest.json").is_file() {
                return Err(pack_lock(&label));
            }
            let text =
                std::fs::read_to_string(path).map_err(|error| io("lockfile", path, &error))?;
            if serde_json::from_str::<Value>(&text).is_ok_and(|doc| doc["version"] == "pack.v0") {
                return Err(pack_lock(&label));
            }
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

    /// A Pack member already carries a pin. Apply every explicit lock pin for
    /// that address or member path, without borrowing a loosely matched basename.
    fn verify_pack(
        &self,
        input: &str,
        address: &Path,
        pack: &pack_input::PackFile,
    ) -> Result<(), Refusal> {
        let address = clean_lock_path(&address.to_string_lossy());
        let physical = clean_lock_path(&pack.path.to_string_lossy());
        let member_path = &pack.pin.reference.member;
        for (label, lock) in &self.locks {
            for member in &lock.members {
                let key = clean_lock_path(&member.path);
                if key != address && key != physical && key != *member_path {
                    continue;
                }
                let algorithm = Algorithm::of(&member.bytes_hash).ok_or_else(|| {
                    refuse(
                        RefusalCode::Io,
                        json!({"input": "lockfile", "path": label, "member": member.path,
                        "error": "lock member uses an unrecognized hash algorithm"}),
                    )
                })?;
                let actual = hash_bytes(algorithm, &pack.bytes);
                if member.bytes_hash != actual {
                    return Err(refuse(
                        RefusalCode::InputDrift,
                        json!({
                            "input": input, "path": address, "lockfile": label, "member": member.path,
                            "pack_id": pack.pin.reference.pack_id,
                            "expected_hash": member.bytes_hash, "actual_hash": actual,
                        }),
                    ));
                }
            }
        }
        Ok(())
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

fn clean_lock_path(path: &str) -> String {
    path.replace('\\', "/").trim_start_matches("./").to_owned()
}

fn pack_lock(label: &str) -> Refusal {
    refuse(
        RefusalCode::Io,
        json!({
            "input": "lockfile", "path": label,
            "error": "this is a pack.v0 manifest; bind members directly as PACK_DIR#MEMBER",
        }),
    )
}
