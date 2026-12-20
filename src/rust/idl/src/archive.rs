//! Only the definition archive is consumed here. No Realm selection or environment.
use crate::signature::{Auxiliary, Dictionary};
use anyhow::{Context, Result, ensure};
use flate2::{Decompress, FlushDecompress, Status};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const PATHS: [&str; 3] = ["manifest.json", "definitions.json", "exposure.json"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    version: u32,
    sources: Sources,
    iterators: usize,
    idl_sha256: String,
    interfaces: usize,
    definitions: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    interfaces: Vec<crate::definition::Definition>,
    definitions: Vec<Auxiliary>,
    iterators: std::collections::BTreeMap<String, Vec<crate::definition::Property>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sources {
    chromium_version: String,
    v8_version: String,
    extractor_version: String,
    bindings_manifest_sha256: String,
    source_manifest_sha256: String,
    web_idl_database_sha256: String,
}

#[derive(Debug)]
pub struct IdlPackage {
    exposure: Vec<u8>,
    pub(crate) chromium: String,
    pub(crate) digest: [u8; 32],

    pub(crate) interfaces: Vec<crate::definition::Definition>,
    pub auxiliary: BTreeMap<String, Auxiliary>,
    pub iterators: BTreeMap<String, Vec<crate::definition::Property>>,
}

pub(crate) fn take<'a>(input: &mut &'a [u8], len: usize) -> Result<&'a [u8]> {
    input.split_off(..len).context("truncated ZIP entry")
}
pub(crate) fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
pub(crate) fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}

pub(crate) fn entries(bytes: &[u8]) -> Result<[Vec<u8>; 3]> {
    let mut input = bytes;
    let mut data = [Vec::new(), Vec::new(), Vec::new()];
    let count = u16_at(
        bytes
            .get(bytes.len().saturating_sub(12)..)
            .filter(|s| s.len() >= 12)
            .context("truncated archive")?,
        0,
    ) as usize;
    ensure!((2..=3).contains(&count), "invalid entry count");
    let mut offsets = [0; 3];
    for (i, path) in PATHS[..count].iter().enumerate() {
        offsets[i] = bytes.len() - input.len();
        let h = take(&mut input, 30)?;
        ensure!(
            &h[..4] == b"PK\x03\x04"
                && u16_at(h, 4) <= 20
                && u16_at(h, 6) == 0
                && u16_at(h, 8) == if i == 0 { 0 } else { 8 }
                && u32_at(h, 10) == 0x210000
                && u32_at(h, 26) == path.len() as u32
                && take(&mut input, path.len())? == path.as_bytes(),
            "invalid ZIP32 header: {path}"
        );
        let compressed = take(&mut input, u32_at(h, 18) as usize)?;
        let size = u32_at(h, 22) as usize;
        if i == 0 {
            ensure!(
                size <= 65536 && compressed.len() == size,
                "invalid manifest size"
            );
            data[i] = compressed.to_vec();
        } else {
            ensure!(size <= crate::MAX_BYTES, "{path} exceeds 64 MiB");
            let mut decoder = Decompress::new(false);
            data[i].resize(size + 1, 0);
            let status = decoder.decompress(compressed, &mut data[i], FlushDecompress::Finish)?;
            ensure!(
                status == Status::StreamEnd
                    && decoder.total_in() == compressed.len() as u64
                    && decoder.total_out() == size as u64,
                "invalid stream: {path}"
            );
            data[i].truncate(size);
        }
        ensure!(
            crc32fast::hash(&data[i]) == u32_at(h, 14),
            "CRC mismatch: {path}"
        );
    }
    let start = bytes.len() - input.len();
    for (i, path) in PATHS[..count].iter().enumerate() {
        let h = take(&mut input, 46)?;
        let pos = offsets[i];
        ensure!(
            &h[..4] == b"PK\x01\x02"
                && h[6..32] == bytes[pos + 4..pos + 30]
                && h[32..36] == [0; 4]
                && u32_at(h, 42) as usize == pos
                && take(&mut input, path.len())? == path.as_bytes(),
            "central directory mismatch: {path}"
        );
    }
    let len = bytes.len() - input.len() - start;
    ensure!(
        input.len() == 22
            && &input[..4] == b"PK\x05\x06"
            && u32_at(input, 4) == 0
            && u32_at(input, 8) == count as u32 * 0x10001
            && u32_at(input, 12) as usize == len
            && u32_at(input, 16) as usize == start
            && u16_at(input, 20) == 0,
        "invalid ZIP directory end"
    );
    Ok(data)
}
fn version(s: &str) -> bool {
    s.split('.').count() == 4
        && s.split('.')
            .all(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
}

impl IdlPackage {
    pub fn load(path: impl AsRef<std::path::Path>) -> Result<Self> {
        Self::from_bytes(&crate::read(path.as_ref())?)
    }
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        ensure!(
            bytes.len() <= crate::MAX_BYTES,
            "IDL archive exceeds 64 MiB"
        );
        let [manifest, schema, exposure] = entries(bytes)?;
        let m: Manifest = serde_json::from_slice(&manifest).context("manifest.json")?;
        ensure!(
            m.format == "pyv8c.idl" && m.version == 3,
            "unsupported manifest version"
        );
        let digest = Sha256::digest(&schema);
        ensure!(
            format!("{digest:x}") == m.idl_sha256,
            "definition SHA-256 mismatch"
        );
        let d: Document = serde_json::from_slice(&schema).context("definitions.json")?;
        drop(schema);
        let src = m.sources;
        ensure!(
            version(&src.chromium_version)
                && version(&src.v8_version)
                && !src.extractor_version.is_empty()
                && !d.interfaces.is_empty()
                && d.interfaces.len() == m.interfaces
                && d.definitions.len() == m.definitions
                && d.iterators.len() == m.iterators,
            "inconsistent definition metadata"
        );
        for item in &d.interfaces {
            item.validate()
                .with_context(|| format!("invalid interface {}", item.name))?;
        }
        for (name, methods) in &d.iterators {
            ensure!(
                !methods.is_empty()
                    && methods
                        .iter()
                        .all(|p| p.install == crate::definition::Install::Method
                            && p.member.is_none()
                            && p.length.is_some()),
                "invalid iterator {name}"
            );
        }
        for hash in [
            src.bindings_manifest_sha256,
            src.source_manifest_sha256,
            src.web_idl_database_sha256,
        ] {
            ensure!(
                hash.len() == 64
                    && hash
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
                "invalid source digest"
            );
        }
        let mut auxiliary = BTreeMap::new();
        for item in d.definitions {
            if let Auxiliary::CallbackFunction { signatures, .. } = &item {
                for signature in signatures {
                    signature.validate(true)?;
                }
            }
            let name = item.name().to_owned();
            ensure!(
                auxiliary.insert(name, item).is_none(),
                "duplicate IDL definition"
            );
        }
        Ok(Self {
            exposure,
            chromium: src.chromium_version,
            digest: digest.into(),

            interfaces: d.interfaces,
            auxiliary,
            iterators: d.iterators,
        })
    }
    pub fn exposure(&self) -> Result<crate::Exposure> {
        ensure!(
            !self.exposure.is_empty(),
            "definition-only archive: missing exposure.json"
        );
        crate::Exposure::parse(&self.exposure)
    }
    pub fn chromium_version(&self) -> &str {
        &self.chromium
    }

    pub fn interface_count(&self) -> usize {
        self.interfaces.len()
    }
    pub fn definition_count(&self) -> usize {
        self.auxiliary.len()
    }
    pub fn dictionary(&self, name: &str) -> Option<&Dictionary> {
        match self.auxiliary.get(name)? {
            Auxiliary::Dictionary(dict) => Some(dict),
            _ => None,
        }
    }
}

impl IdlPackage {
    pub fn definitions(
        &self,
    ) -> Result<std::collections::BTreeMap<&str, &crate::definition::Definition>> {
        let map: std::collections::BTreeMap<_, _> = self
            .interfaces
            .iter()
            .map(|d| (d.name.as_str(), d))
            .collect();
        ensure!(
            map.len() == self.interfaces.len(),
            "duplicate IDL interface"
        );
        Ok(map)
    }
}
