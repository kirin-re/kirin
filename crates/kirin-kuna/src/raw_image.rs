//! Native Kuna raw-image options, kept with the interpretation throughout analysis.
use crate::{Error, Result};
use kirin_domain::{
    program::{MemoryBlock, Program, Region},
    raw_image::RawImage,
};
use sha2::{Digest, Sha256};
use std::{ffi::OsString, path::Path};

pub(crate) fn options(program: &Program) -> Result<Vec<OsString>> {
    let Some(raw) = &program.raw_image else {
        return Ok(vec![]);
    };
    let (target, isa) = raw
        .target_settings()
        .map_err(|e| Error::Unsupported(e.into()))?;
    let mut args: Vec<OsString> = vec![
        "--raw-image".into(),
        "--target".into(),
        target.into(),
        "--base".into(),
        format!("0x{:x}", raw.base).into(),
    ];
    if let Some(isa) = isa {
        args.extend(["--isa".into(), isa.into()]);
    }
    Ok(args)
}
pub(crate) fn inspect(path: &Path, bytes: &[u8], raw: &RawImage) -> Result<(Program, u64)> {
    raw.validate(bytes.len() as u64)
        .map_err(|e| Error::Unsupported(e.into()))?;
    let source_identity = format!("sha256:{:x}", Sha256::digest(bytes));
    if raw.source_identity != source_identity {
        return Err(Error::Engine(
            "Raw image source changed; import the file again".into(),
        ));
    }
    let (target, _) = raw
        .target_settings()
        .map_err(|e| Error::Unsupported(e.into()))?;
    let architecture = if target.starts_with("x86:LE:64:") {
        "X86_64"
    } else if target.starts_with("x86:LE:32:") {
        "I386"
    } else {
        target
    };
    Ok((
        Program {
            raw_image: Some(raw.clone()),
            image: identity(raw)?,
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            address_space: "ram".into(),
            architecture: architecture.into(),
            // Language identifiers are `processor:endian:bits:variant:compiler`.
            layout: kirin_domain::data::DataLayout {
                pointer_bytes: if target.split(':').nth(2) == Some("64") {
                    8
                } else {
                    4
                },
                big_endian: target.split(':').nth(1) == Some("BE"),
            },
            revision: 1,
            analysis_exclusions: vec![],
            evidence: Default::default(),
            overlays: vec![],
            regions: vec![Region {
                name: raw.block_name.clone(),
                start: raw.base,
                length: bytes.len() as u64,
                readable: true,
                writable: raw.writable,
                executable: true,
            }],
            memory: vec![MemoryBlock {
                start: raw.base,
                length: bytes.len() as u64,
                file_offset: 0,
                bytes: bytes.into(),
            }],
            functions: vec![],
            instructions: vec![],
            data: vec![],
        },
        raw.entry,
    ))
}

pub(crate) fn identity(raw: &RawImage) -> Result<String> {
    let mut hash = Sha256::new();
    hash.update(b"kirin.raw-image.v1\0");
    hash.update(serde_json::to_vec(raw)?);
    Ok(format!("sha256:{:x}", hash.finalize()))
}
