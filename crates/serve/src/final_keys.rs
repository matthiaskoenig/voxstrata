//! Which files of a store are final: their bytes never change again while the store stays, so
//! that the server can serve them `Cache-Control: immutable` ([`is_final`]).
//!
//! A key is final when it is a chunk (result/4) or a shard (result/5) of an array that has a time
//! index, the index is below the store's `written`, and the writer writes that chunk once and
//! never again. Everything else is revalidated on each use (`no-cache`), which is always correct,
//! only slower. The rule follows from the two writers:
//!
//! - result/4 (`crates/simulation/src/result.rs`, `ResultWriter::write`): the output times are
//!   written in turn, each once (an index other than the next is refused). For an output time `t`
//!   it writes the chunk `[t, 0]` of each `fields/<id>` and each `cells/<value>` and the chunks
//!   of `t` of each `raster/<field>/<level>`, then the extents and the totals, and only then
//!   raises `written` to `t + 1`, by replacing the root `zarr.json` with a rename. So the keys
//!   `fields/<id>/c/<t>/0`, `cells/<value>/c/<t>/0` and `raster/<field>/<level>/c/<t>/<row>/<col>`
//!   are final for `t < written`. Not final: every `zarr.json` (the root is replaced at each
//!   output time, `run/zarr.json` at the start and the end), `extents/*` and `totals/*` (one
//!   chunk of all times each, replaced whole at each output time), and the arrays without a time
//!   index (`time`, `mesh/*`, `cells/element`, `flow/*`, `vessels/*`, `properties/*`), which are
//!   written once before the first output time but are left out here: they hold no time index
//!   to tie them to `written`.
//! - result/5 (`crates/voxel/src/store/mod.rs`, `Store::write_field_levels`): an image of
//!   `fields/<name>` is written at an output time once (a second write of a time is refused), its
//!   levels from the first one written to the coarsest. The shards of a level at `t` are
//!   written first and the level's attribute `range` after them, in the level's `zarr.json`, from
//!   which `written` is derived ([`crate::list_stores`]): the leading output times at which every
//!   image the study writes there has a level with a range. So the keys
//!   `fields/<name>/<level>/c/<t>/<z>/<y>/<x>` are final for `t < written`. Not final: every
//!   `zarr.json` (the root is rewritten at the end of the run, each level's at each output time,
//!   both in place), `vessels/<field>` (the lumen concentrations of an output time are written
//!   after the images of that time, so `written` can count a time whose lumen is still being
//!   written), `totals/*`, and the images without a time index (`properties/*`, `tags/*`,
//!   `domain/*`), the vessel pieces and `inputs/*`.
//!
//! A run into the same output directory removes the earlier store whole and writes a new one at
//! the same keys: "final" holds for one store, not for one directory over several runs.

use contracts::{RESULT_VERSION, RESULT_VOXEL_CONTRACT};

/// Whether the file `key` of a store of the format `format` (`result/4` or `result/5`), a path
/// relative to its `result.zarr`, is final once the store has `written` output times: a chunk or
/// shard of an output time below `written` that the writer never rewrites (the module's doc
/// names them). False for every other key and for any other format.
pub fn is_final(format: &str, key: &str, written: u32) -> bool {
    time_index(format, key).is_some_and(|t| t < u64::from(written))
}

/// The output time of the chunk or shard `key` of an array that the writer of `format` writes
/// once per output time; `None` for any other key.
fn time_index(format: &str, key: &str) -> Option<u64> {
    let parts: Vec<&str> = key.split('/').collect();
    if parts.iter().any(|p| p.is_empty()) {
        return None;
    }
    let time = match (format, parts.as_slice()) {
        (RESULT_VERSION, ["fields" | "cells", _, "c", t, "0"]) => t,
        (RESULT_VERSION, ["raster", _, level, "c", t, row, col])
            if [level, row, col].iter().all(|p| index(p).is_some()) =>
        {
            t
        }
        (RESULT_VOXEL_CONTRACT, ["fields", _, level, "c", t, z, y, x])
            if [level, z, y, x].iter().all(|p| index(p).is_some()) =>
        {
            t
        }
        _ => return None,
    };
    index(time)
}

/// A chunk index of a key: decimal digits only.
fn index(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chunks_of_output_times_below_written_are_final() {
        let r4 = RESULT_VERSION;
        let r5 = RESULT_VOXEL_CONTRACT;
        assert!(is_final(r4, "fields/c/c/1/0", 2));
        assert!(!is_final(r4, "fields/c/c/2/0", 2));
        assert!(is_final(r4, "cells/P/c/0/0", 1));
        assert!(is_final(r4, "raster/c/1/c/0/3/4", 1));
        assert!(is_final(r5, "fields/c/0/c/1/0/0/0", 2));
        assert!(!is_final(r5, "fields/c/0/c/2/0/0/0", 2));
    }

    #[test]
    fn metadata_extents_totals_and_untimed_arrays_are_not_final() {
        let r4 = RESULT_VERSION;
        let r5 = RESULT_VOXEL_CONTRACT;
        for key in [
            "zarr.json",
            "fields/c/zarr.json",
            "extents/fields/c/c/0/0",
            "totals/time/c/0",
            "run/zarr.json",
            "cells/element/c/0",
            "mesh/tags/portal/c/0",
            "time/c/0",
            "fields/c/c/x/0",
            "fields/c/c/0/1",
            "fields//c/0/0",
        ] {
            assert!(!is_final(r4, key, 5), "{key}");
        }
        for key in [
            "zarr.json",
            "fields/c/0/zarr.json",
            "vessels/c/c/0/0",
            "properties/pressure/0/c/0/0/0",
            "tags/0/c/0/0/0",
            "totals/time/c/0",
            "inputs/study.json",
            "fields/c/0/c/0/0/0",
        ] {
            assert!(!is_final(r5, key, 5), "{key}");
        }
        assert!(!is_final("result/3", "fields/c/c/0/0", 5));
        assert!(!is_final(r5, "fields/c/c/0/0", 5));
    }
}
