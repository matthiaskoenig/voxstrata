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
    // Streamed: the tree files of the largest sets are tens of megabytes each, and the import
    // holds the files it reads, not copies of them.
    // The size is the count of the bytes hashed, so the two always describe the same bytes.
    let mut file = std::fs::File::open(&canonical).map_err(io)?;
    let mut hasher = Sha256::new();
    let bytes = std::io::copy(&mut file, &mut hasher).map_err(io)?;
    Ok(GeometryFile {
        path: canonical.to_string_lossy().into_owned(),
        bytes,
        sha256: hex(&hasher.finalize()),
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
