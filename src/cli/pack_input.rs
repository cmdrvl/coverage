//! Resolve and authenticate one declared Pack member before decoding its bytes.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use cmdrvl_core::hash::{Algorithm, hash_bytes};
use cmdrvl_core::sorted_compact;
use pack::seal::manifest::{MANIFEST_VERSION, Manifest};
use serde_json::json;

use crate::refusal::{Refusal, RefusalCode, refuse};
use crate::report::PackRef;

#[derive(Clone, Debug)]
pub(super) struct PackPin {
    pub reference: PackRef,
    pub manifest_path: String,
    pub manifest_hash: String,
    pub manifest_bytes: u64,
    pub role: String,
}

pub(super) struct PackFile {
    pub path: PathBuf,
    pub sheet: Option<String>,
    pub bytes: Vec<u8>,
    pub pin: PackPin,
}

pub(super) fn resolve(input: &str, path: &Path) -> Result<Option<PackFile>, Refusal> {
    if path.is_file() {
        return Ok(None);
    }
    if is_pack(path) {
        return Err(address_refusal(
            input,
            path,
            "select a member as PACK_DIR#MEMBER; see manifest.json",
        ));
    }
    let Some(label) = path.to_str() else {
        return Ok(None);
    };
    let Some((root, address)) = label.match_indices('#').find_map(|(index, _)| {
        let root = Path::new(&label[..index]);
        is_pack(root).then_some((root, &label[index + 1..]))
    }) else {
        return Ok(None);
    };
    if !safe_member(address) {
        return Err(address_refusal(input, path, "unsafe Pack member path"));
    }
    open_member(input, path, root, address).map(Some)
}

fn is_pack(root: &Path) -> bool {
    root.is_dir() && root.join("manifest.json").symlink_metadata().is_ok()
}

fn safe_member(member: &str) -> bool {
    !member.contains(['\\', ':', '\0'])
        && !member.eq_ignore_ascii_case("manifest.json")
        && member
            .split('/')
            .all(|part| !matches!(part, "" | "." | ".."))
}

fn open_member(
    input: &str,
    address_path: &Path,
    directory: &Path,
    address: &str,
) -> Result<PackFile, Refusal> {
    let root = directory
        .canonicalize()
        .map_err(|error| super::input::io(input, directory, &error))?;
    let manifest_label = directory.join("manifest.json");
    let manifest_bytes = read_regular(input, &root, "manifest.json")?;
    let manifest: Manifest = serde_json::from_slice(&manifest_bytes).map_err(|error| {
        address_refusal(
            input,
            address_path,
            &format!("invalid manifest.json: {error}"),
        )
    })?;
    if manifest.version != MANIFEST_VERSION {
        return Err(address_refusal(
            input,
            address_path,
            "manifest.json must use pack.v0",
        ));
    }
    if manifest.member_count != manifest.members.len() {
        return Err(pack_drift(json!({
            "input": input, "pack_dir": directory, "pack_id": manifest.pack_id,
            "member": address, "expected_count": manifest.member_count, "actual_count": manifest.members.len(),
        })));
    }
    let mut document: serde_json::Value =
        serde_json::from_slice(&manifest_bytes).map_err(|error| {
            address_refusal(
                input,
                address_path,
                &format!("invalid manifest.json: {error}"),
            )
        })?;
    document["pack_id"] = json!("");
    let actual_id = hash_bytes(
        Algorithm::Sha256,
        sorted_compact::to_string(&document).as_bytes(),
    );
    if manifest.pack_id != actual_id {
        return Err(drift(
            input,
            directory,
            &manifest.pack_id,
            address,
            &manifest.pack_id,
            &actual_id,
        ));
    }
    if actual_id != manifest.recompute_pack_id() {
        return Err(address_refusal(
            input,
            address_path,
            "manifest.json contains fields outside the Pack contract",
        ));
    }
    let mut names = BTreeSet::new();
    if manifest
        .members
        .iter()
        .any(|member| !safe_member(&member.path) || !names.insert(member.path.as_str()))
    {
        return Err(address_refusal(
            input,
            address_path,
            "manifest contains an unsafe or repeated member path",
        ));
    }
    let (member_name, sheet) = if names.contains(address) {
        (address, None)
    } else {
        match address.rsplit_once('#') {
            Some((name, sheet)) if !sheet.is_empty() && workbook(name) => {
                (name, Some(sheet.to_owned()))
            }
            _ => (address, None),
        }
    };
    let member = manifest.members.iter().find(|member| member.path == member_name)
        .ok_or_else(|| {
            let mut refusal = refuse(RefusalCode::InputNotLocked, json!({
                "input": input, "pack_dir": directory, "pack_id": manifest.pack_id, "member": member_name,
            }));
            refusal.message = "the member is not listed in the Pack manifest".to_owned();
            refusal.detail["hint"] = json!("choose a member listed in manifest.json");
            refusal
        })?;
    let bytes = read_regular(input, &root, member_name)?;
    let actual_hash = hash_bytes(Algorithm::Sha256, &bytes);
    if member.bytes_hash != actual_hash {
        return Err(drift(
            input,
            directory,
            &manifest.pack_id,
            member_name,
            &member.bytes_hash,
            &actual_hash,
        ));
    }
    Ok(PackFile {
        path: directory.join(member_name),
        sheet,
        bytes,
        pin: PackPin {
            reference: PackRef {
                pack_id: manifest.pack_id,
                member: member_name.to_owned(),
            },
            manifest_path: manifest_label.to_string_lossy().into_owned(),
            manifest_hash: hash_bytes(Algorithm::Blake3, &manifest_bytes),
            manifest_bytes: manifest_bytes.len() as u64,
            role: input.to_owned(),
        },
    })
}

fn workbook(name: &str) -> bool {
    Path::new(name).extension().is_some_and(|extension| {
        ["xlsx", "xls", "xlsm", "xlsb"]
            .iter()
            .any(|format| extension.eq_ignore_ascii_case(format))
    })
}

fn read_regular(input: &str, root: &Path, relative: &str) -> Result<Vec<u8>, Refusal> {
    let mut path = root.to_path_buf();
    for component in relative.split('/') {
        path.push(component);
        let metadata = path
            .symlink_metadata()
            .map_err(|error| super::input::io(input, &path, &error))?;
        if metadata.is_symlink() {
            return Err(address_refusal(
                input,
                &path,
                "Pack member paths cannot traverse symlinks",
            ));
        }
    }
    let resolved = path
        .canonicalize()
        .map_err(|error| super::input::io(input, &path, &error))?;
    if !resolved.starts_with(root) || !resolved.is_file() {
        return Err(address_refusal(
            input,
            &path,
            "expected a regular file inside the Pack directory",
        ));
    }
    std::fs::read(&resolved).map_err(|error| super::input::io(input, &path, &error))
}

fn address_refusal(input: &str, path: &Path, problem: &str) -> Refusal {
    refuse(
        RefusalCode::BadSpec,
        json!({"input": input, "path": path.to_string_lossy(), "problem": problem}),
    )
}

fn drift(
    input: &str,
    directory: &Path,
    pack_id: &str,
    member: &str,
    expected: &str,
    actual: &str,
) -> Refusal {
    pack_drift(json!({
        "input": input, "pack_dir": directory, "pack_id": pack_id, "member": member,
        "expected_hash": expected, "actual_hash": actual,
    }))
}

fn pack_drift(detail: serde_json::Value) -> Refusal {
    let mut refusal = refuse(RefusalCode::InputDrift, detail);
    refusal.message = "the Pack manifest or member does not match its pin".to_owned();
    refusal.detail["hint"] = json!("restore the original Pack or verify a newly sealed Pack");
    refusal
}
