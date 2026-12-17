//! The records of the files an import read: canonical path, size and SHA-256.

use std::path::Path;

use contracts::GeometryFile;
use sha2::{Digest, Sha256};

use crate::GeometryError;

/// The record of the file at `path`: its canonical absolute path, its size in bytes and the
/// SHA-256 of its bytes as lowercase hex.
pub fn file_record(path: &Path) -> Result<GeometryFile, GeometryError> {
    let io = |e: std::io::Error| GeometryError::Invalid(format!("'{}': {e}", path.display()));
    let canonical = std::fs::canonicalize(path).map_err(io)?;
    let bytes = std::fs::read(&canonical).map_err(io)?;
    Ok(GeometryFile {
        path: canonical.to_string_lossy().into_owned(),
        bytes: bytes.len() as u64,
        sha256: hex(&Sha256::digest(&bytes)),
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
