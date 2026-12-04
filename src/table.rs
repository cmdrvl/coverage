use cmdrvl_tabular::{OpenOptions, RefusalCode as ReaderCode};
use serde_json::json;

use crate::engine::Table;
use crate::refusal::{Refusal, RefusalCode, refuse};

/// Normalize the shared tabular reader's cells and refusals for coverage.
pub(crate) fn read_bytes(
    input: &str,
    path: &str,
    bytes: &[u8],
    mut options: OpenOptions,
) -> Result<Table, Refusal> {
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
                "path": path,
                "reader_code": refusal.code.as_str(),
                "reader_detail": refusal.detail,
                "reader_context": refusal.context,
            }),
        )
    };
    let mut opened = match cmdrvl_tabular::open_bytes(bytes.to_vec(), Some(path), &options) {
        Err(refusal) if refusal.code == ReaderCode::EDialect => {
            // One candidate with no multi-column rows describes a one-column roster.
            // Multiple plausible delimiters still refuse.
            let Some(delimiter) = lone_candidate(&refusal) else {
                return Err(reader_refusal(refusal));
            };
            options.csv.delimiter = Some(delimiter);
            cmdrvl_tabular::open_bytes(bytes.to_vec(), Some(path), &options)
                .map_err(reader_refusal)?
        }
        other => other.map_err(reader_refusal)?,
    };
    let headers = opened.headers().to_vec();
    let rows = opened
        .rows()
        .map(|row| {
            Ok(row
                .map_err(reader_refusal)?
                .cells
                .into_iter()
                .map(|cell| match cell {
                    cmdrvl_tabular::Cell::Null => None,
                    cmdrvl_tabular::Cell::Text(bytes) => Some(bytes),
                })
                .collect())
        })
        .collect::<Result<Vec<_>, Refusal>>()?;
    if rows.is_empty() {
        return Err(refuse(
            RefusalCode::EmptyInput,
            json!({"input": input, "path": path}),
        ));
    }
    Ok(Table { headers, rows })
}

fn lone_candidate(refusal: &cmdrvl_tabular::Refusal) -> Option<u8> {
    match refusal.context.get("candidates")?.as_array()?.as_slice() {
        [only] => u8::from_str_radix(only.as_str()?.strip_prefix("0x")?, 16).ok(),
        _ => None,
    }
}
