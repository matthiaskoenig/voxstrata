//! The arrays of the geometry store are written byte-identically: the same values give the same
//! files, whatever the threads' order, so a store round-trips and is comparable by hash.

#![cfg(feature = "store")]

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use tempfile::TempDir;
use zarrs::array::codec::{ShardingCodecOptions, SubchunkWriteOrder, ZstdCodec};
use zarrs::array::{ArrayBuilder, ArrayMetadataOptions, CodecSpecificOptions, data_type};
use zarrs::filesystem::FilesystemStore;

/// A fresh temporary directory under the target's temporary directory (on the build disk), unique
/// per call.
fn test_dir() -> TempDir {
    tempfile::Builder::new()
        .prefix("geometry-")
        .tempdir_in(env!("CARGO_TARGET_TMPDIR"))
        .expect("temporary directory")
}

/// Writes `values` as the f64 array `name` in shards of `shard` values, with chunks of a 16th of
/// that: the codec chain of the result store of `voxel` (sharding, zstd level 3, crc32c).
fn write_sharded_f64(dir: &Path, name: &str, values: &[f64], shard: u64) {
    let storage = Arc::new(FilesystemStore::new(dir).expect("store"));
    // the chunks of a shard in C order: by default zarrs places them in the order their
    // encoding ends, which depends on the threads
    let order = CodecSpecificOptions::default().with_option(
        ShardingCodecOptions::default().with_subchunk_write_order(SubchunkWriteOrder::C),
    );
    let array = ArrayBuilder::new(
        vec![values.len() as u64],
        vec![shard],
        data_type::float64(),
        f64::NAN,
    )
    .subchunk_shape(vec![shard / 16])
    .bytes_to_bytes_codecs(vec![Arc::new(ZstdCodec::new(3, false))])
    .codec_specific_options(order)
    .build(storage, &format!("/{name}"))
    .expect("array");
    // without the attribute `_zarrs`, whose version would tie the bytes to the writer's build
    let options = ArrayMetadataOptions::default().with_include_zarrs_metadata(false);
    array.store_metadata_opt(&options).expect("metadata");
    array
        .store_array_subset(&array.subset_all(), values)
        .expect("values");
}

/// Every file under `dir` by its relative path, with its bytes.
fn tree_bytes(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let name = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                out.insert(name, std::fs::read(&path).expect("read file"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

#[test]
fn sharded_zstd_array_is_byte_identical_across_writes() {
    let a = test_dir();
    let b = test_dir();
    let values: Vec<f64> = (0..200_000).map(|i| (i as f64).sin()).collect();
    write_sharded_f64(a.path(), "x", &values, 65_536);
    write_sharded_f64(b.path(), "x", &values, 65_536);
    let (ta, tb) = (tree_bytes(a.path()), tree_bytes(b.path()));
    assert!(ta.len() > 1, "metadata and shards written: {:?}", ta.keys());
    assert_eq!(ta, tb);
}
