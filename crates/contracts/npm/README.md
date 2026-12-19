# @voxstrata/contract

The contract of the stores [voxstrata](https://github.com/matthiaskoenig/voxstrata) writes and
reads, for readers in TypeScript and JavaScript: the types and JSON schemas of every format, the
format strings as constants, and small golden stores written by the release's own `voxstrata`.

Every voxstrata release publishes this package at its own version: `@voxstrata/contract@0.2.0`
is the contract of voxstrata v0.2.0. A change of a format version (for example `result/5` to
`result/6`) is breaking and bumps the minor version while voxstrata is 0.x. Pin it exactly:

```bash
npm install --save-dev --save-exact @voxstrata/contract
```

## Contents

| Import | What |
|---|---|
| `@voxstrata/contract` | the types (below) and the format constants |
| `@voxstrata/contract/schemas/<name>.schema.json` | the JSON schemas the types are generated from |
| `@voxstrata/contract/golden/<case>/...` | the golden stores, each a run directory (`result.zarr` with its run record, and `summary.json`), but `geometry-cube-quad` and `geometry-slide-field`, each a `geometry/1` store itself (its root attribute `voxstrata` and the listing of every node, its consolidated metadata, `graphs/<id>`, `points/<id>`, `polygons/<id>`, `rasters/<id>`) |
| `@voxstrata/contract/manifest.json` | the voxstrata version and commit that wrote the golden stores, the sbmlsim-core version, the formats they hold, and per case its study (its model for the `geometry/1` cases), its formats and the sha256 of every file |

The constants are the format strings, each typed as its literal:

| Constant | Format | Root type | Schema |
|---|---|---|---|
| `RESULT_FEM` | `result/4` | `ResultMeta` (and `RunInfo`, the run record) | `result-4.schema.json`, `result-4-run.schema.json` |
| `RESULT_VOXEL` | `result/5` | `VoxelResultMeta` | `result-5.schema.json` |
| `SCENE` | `scene/1` | `Scene` | `scene-1.schema.json` |
| `STUDY` | `study/1` | `Study` | `study-1.schema.json` |
| `MODEL` | `model/1` | `Model` | `model-1.schema.json` |
| `GEOMETRY` | `geometry/1` | `GeometryAttrs` (the root attribute `voxstrata` of a geometry store) | `geometry-1.schema.json` |
| `ROI` | `roi/1` | `RoiSpec` | `roi-1.schema.json` |
| `POLYGONS` | `polygons/1` | `FeatureCollection` | `polygons-1.schema.json` |
| `VOXEL_SUMMARY` | `voxel-summary/3` | `VoxelSummary` | `voxel-summary-3.schema.json` |

`FORMATS` holds all of them. `Summary` (the FEM run's `summary.json`) and `ImageInfo` (the
attributes of an image of a store) have no format string of their own. Each schema's other types
are in a namespace named by its file in camel case, for example `result5.GridMeta`.

```ts
import { FORMATS, RESULT_VOXEL, type VoxelResultMeta } from '@voxstrata/contract';

function voxelMeta(rootAttributes: { voxstrata?: VoxelResultMeta }): VoxelResultMeta {
  const meta = rootAttributes.voxstrata;
  if (meta?.contract !== RESULT_VOXEL) throw new Error('not a voxstrata voxel store');
  return meta;
}
```

The types allow no key a schema does not name. The golden stores cover the formats voxstrata
writes, `result/4` (`fem-2d-lobule`, `fem-3d-lobule`, `fem-vessels`) and `result/5`
(`voxel-lobule`, `voxel-vessels`) and `geometry/1` (`geometry-cube-quad` and `geometry-slide-field`, written by
`voxstrata import`, its sources recorded as the absolute paths on the machine that wrote it); a reader's tests can run against them.

## Building it

The package is built from the voxstrata repository (`crates/contracts/npm`) by
`scripts/contract/pack-contract.sh <golden dir> <out dir>`, after `scripts/contract/golden.sh`
wrote the golden stores. It generates the types with `build.mjs` (json-schema-to-typescript),
checks the golden stores' formats against `FORMATS`, compiles `test/types.test-d.ts` against the
staged package, and packs it within 20 MB.

## License

`golden/` is licensed under CC BY-SA 4.0
([Creative Commons Attribution-ShareAlike 4.0](https://creativecommons.org/licenses/by-sa/4.0/));
the rest of the package is MIT (`LICENSE`), hence `MIT AND CC-BY-SA-4.0`. The golden stores are
simulations of two CC BY-SA 4.0 models of
[pkdb_models](https://github.com/matthiaskoenig/pkdb_models), and the voxel stores hold a copy of
their model:

- `spt_liver_cell.xml` (`fem-2d-lobule`, `fem-3d-lobule`, `voxel-lobule`), by Matthias König;
- `gdeobdtpa_liver_bile.xml` (`voxel-vessels`), by Nurudeen Sojimade, Mariia Myshkina and
  Matthias König.

`LICENSE-DATA` gives the full attribution. Material derived from the golden stores is shared
under CC BY-SA 4.0 with it.
