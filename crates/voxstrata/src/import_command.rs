//! `voxstrata import`: the geometry of a `model/1`, from its sources, into a `geometry/1` store.
//!
//! Loads and validates the model ([`contracts::Model::load`]; its source paths are resolved
//! against the model file), refuses a store target that is not empty before any work
//! ([`geometry::store::check_target`]), imports every source
//! ([`geometry::import::import_model_with`]) and writes the Zarr store
//! ([`geometry::store::write`]), which appears complete or not at all and is byte for byte the
//! same for the same inputs and the same build. The store records the version, the git commit
//! and the dirty flag of the build, as the voxel engine's record of a run does
//! ([`voxel_core::engine_record`]).
//!
//! Prints one block per source: its kind, the number of files it read, its graphs and point sets
//! with their counts, its polygon sets (areas, rings and their points, edge chains and their
//! points) and rasters, its parameters, the length unit and the column set it was read with, and
//! the seconds it took; then the bounds of the geometry in um and the total time.

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use contracts::model::Source;
use contracts::{GeometryProvenance, Model};
use geometry::{Geometry, import, store};

/// The store a model is imported into when `--out` is not given: `<stem>.geometry.zarr` beside
/// the model file, the stem being its name without `.model.json` (or else without `.json`).
pub(crate) fn default_out(model: &Path) -> PathBuf {
    let name = model
        .file_name()
        .map_or_else(|| "model".into(), |n| n.to_string_lossy().into_owned());
    let stem = name
        .strip_suffix(".model.json")
        .or_else(|| name.strip_suffix(".json"))
        .unwrap_or(&name);
    model.with_file_name(format!("{stem}.geometry.zarr"))
}

/// The build of voxstrata that imports: its version, the git commit it was built from (empty
/// outside a git checkout) and whether the tree had changes beyond it (unknown outside one). The
/// same for every run of one binary.
fn provenance() -> GeometryProvenance {
    let engine = voxel_core::engine_record(false);
    GeometryProvenance {
        voxstrata: engine.version,
        commit: engine.commit.unwrap_or_default(),
        dirty: engine.dirty,
    }
}

/// Imports the model `model_path` and writes the store `out` (the default one where `None`), or
/// writes nothing with `check`; prints what was imported.
pub(crate) fn import_model(model_path: &Path, out: Option<&Path>, check: bool) -> Result<()> {
    let started = Instant::now();
    let model = Model::load(model_path).context("cannot load the model")?;
    let default = default_out(model_path);
    let out = (!check).then(|| out.unwrap_or(&default));
    // The target is checked before the import, which takes minutes for the largest sets.
    if let Some(out) = out {
        store::check_target(out).context("cannot write the geometry store")?;
    }
    let mut blocks = Vec::new();
    let geometry = import::import_model_with(&model, provenance(), &mut |source, took| {
        blocks.push((source.clone(), took));
    })
    .context("cannot import the model")?;
    for (source, took) in &blocks {
        print!("{}", block(&geometry, source, *took));
    }
    let [lo, hi] = geometry.bounds_um;
    println!(
        "bounds um: [{}, {}, {}] to [{}, {}, {}]",
        lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]
    );
    match out {
        None => println!("checked, nothing written"),
        Some(out) => {
            store::write(&geometry, out).context("cannot write the geometry store")?;
            println!("wrote {}", out.display());
        }
    }
    println!("time {:.2} s", started.elapsed().as_secs_f64());
    Ok(())
}

/// The lines of one imported source.
fn block(geometry: &Geometry, source: &Source, took: Duration) -> String {
    let id = &source.id;
    let mut text = String::new();
    let record = geometry.sources.iter().find(|s| &s.id == id);
    let _ = writeln!(text, "source {id}: {}", source.kind.name());
    if let Some(record) = record {
        let _ = writeln!(text, "  files: {}", record.files.len());
        let _ = writeln!(text, "  length unit: {}", record.length_unit);
        if let Some(columns) = &record.columns {
            let _ = writeln!(text, "  columns: {}", columns.name());
        }
    }
    for (name, g) in geometry.graphs.iter().filter(|(_, g)| &g.source == id) {
        let _ = writeln!(
            text,
            "  graph {name}: {} nodes, {} edges",
            g.nodes.len(),
            g.edges.len()
        );
    }
    for (name, p) in geometry.points.iter().filter(|(_, p)| &p.source == id) {
        let _ = writeln!(text, "  points {name}: {} points", p.points.len());
    }
    for (name, set) in geometry.polygons.iter().filter(|(_, s)| &s.source == id) {
        let rings: usize = set.areas.iter().map(|a| a.rings.len()).sum();
        let points: usize = (set.areas.iter().flat_map(|a| a.rings.iter()))
            .map(Vec::len)
            .sum();
        let edge_points: usize = set.edges.iter().map(|c| c.points.len()).sum();
        let _ = writeln!(
            text,
            "  polygons {name}: {} areas ({rings} rings, {points} points), {} edge chains \
             ({edge_points} points)",
            set.areas.len(),
            set.edges.len()
        );
    }
    for (name, r) in geometry.rasters.iter().filter(|(_, r)| &r.source == id) {
        let [rows, cols] = r.shape;
        let _ = writeln!(
            text,
            "  raster {name}: {rows} x {cols} pixels of {} um, values in {}",
            r.spacing_um[0], r.unit
        );
    }
    if let Some(params) = geometry.params.get(id) {
        let _ = writeln!(text, "  parameters: {} values", params.values.len());
    }
    let _ = writeln!(text, "  time: {:.2} s", took.as_secs_f64());
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_out_strips_the_model_suffix() {
        assert_eq!(
            default_out(Path::new("a/b/tissue.model.json")),
            Path::new("a/b/tissue.geometry.zarr")
        );
        assert_eq!(
            default_out(Path::new("tissue.json")),
            Path::new("tissue.geometry.zarr")
        );
        assert_eq!(
            default_out(Path::new("tissue")),
            Path::new("tissue.geometry.zarr")
        );
    }
}
