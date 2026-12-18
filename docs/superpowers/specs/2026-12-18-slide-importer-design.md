# The slide importer: design

A part of the importer
([2026-12-17-importer-design.md](2026-12-17-importer-design.md), "the spec" below), done in the
manner of its PR 1 and before the engines read the store: the `polygons` and `raster` importers
for the fields slideviz exports, and the slide frame, into `geometry/1` with `voxstrata import`.
No engine reads them yet; the slide examples keep running from `scene/1` until the spec's PR 4
moves the 2D discretization onto the store.

## Intent

A slide field is the 2D counterpart of a vessel set: data an outside tool produces (slideviz, from
the H&E and IHC whole-slide images of the APAP dose series) that a model places in its frame. The
slide importer reads that export as it lies on disk, converts it to the reference units and the
model frame, and records what it read, so a model of a slide field is a `model/1` file and its
geometry a store like any other.

## Decisions

- **The boundary is slideviz's exported field** (the user's decision, 2026-12-18): a `polygons/1`
  GeoJSON of the areas (`surviving`, `necrotic`) and the edges (`portal_wall`, `central_wall`,
  `vessel_wall`, `necrosis_border`, `section_edge`, `field_cut`), and the maps as 2D Zarr v3
  arrays (`zonation`, `cyp2e1`, `necrosis`). The sidecars, crops and predictions of the whole
  slides stay slideviz's; image analysis and the cutting of fields do not move into voxstrata
  (as the spec's non-goals say).
- **Inputs**: the three fields of `testdata/studies/slide_fields` (APAP 000, 281 and 500 mg, 500 um
  squares, maps of 288 x 288 pixels of 1.7686 um). slideviz writes `model/1` skeletons for them in
  the spec's PR 6; until then the model files of the fields are written by hand.

## `model/1`

- `slide: {name, um_per_px}` at the top level of a model, 2D only: the slide the model's frame is
  the level-0 pixel frame of, scaled by `um_per_px` **(call: one frame per model, so one slide per
  model; the spec's wording "a 2D source made from a slide names the slide" puts it on a source,
  which would allow two slides in one frame)**. It reuses `contracts::Slide` and its checks.
- A `polygons` source: `path` of a `polygons/1` file, `units.length` of its coordinates (`um` for
  slideviz's, which are already in the level-0 frame in um; `px` with `um_per_px` allowed). Its
  `transform` may be any invertible 2D affine map.
- A `raster` source: `path` of a 2D Zarr v3 array, `units {length: "px", um_per_px}` its pixel
  size, `origin_um` the centre of pixel (row 0, col 0) in um before the transform, `no_value`, and
  a new key `value_unit`, the unit of the pixel values (required; `"1"` for the maps). Its
  `transform` may scale uniformly (> 0) and translate, nothing else **(call: a rotated or sheared
  raster is no longer a grid of the frame's axes; resampling it is not an import)**. A `.vti`
  raster is refused as not imported yet (the spec's PR 5).
- `polygons` and Zarr `raster` sources need a model of dimension 2.

## `geometry/1`

- The frame gains `slide` (the model's, if any).
- `polygons/<id>/` (id = the source id): `areas/points` (f64 `[P, 2]`, every ring's vertices,
  ring after ring), `areas/ring_ends` (u64 `[R]`, the end of every ring in `areas/points`),
  `areas/ends` (u64 `[A]`, the end of every area in the rings), `areas/value` (u32 `[A]`);
  `edges/points` (f64 `[Q, 2]`), `edges/ends` (u64 `[C]`), `edges/value` (u32 `[C]`). The group's
  attributes: the source, the tag of every area and of every edge chain, and the file's `meta`
  verbatim (slideviz's provenance and checks). The rings and chains keep the file's order and
  orientation. A MultiPolygon is one area per polygon, a MultiLineString one chain per line, with
  the feature's tag and value, as `contracts::Polygons` reads them.
- `rasters/<id>/values` (f64 `[rows, cols]`, row = y, col = x, the values converted to the
  reference unit of `value_unit`, NaN where a pixel is `no_value`), with the group's attributes:
  the source, `origin_um` (the centre of pixel (0, 0) in the model frame), `spacing_um`
  (`[dx, dy]`), the unit, and the array's own attributes verbatim (slideviz's provenance). Chunks
  of 1024 x 1024 pixels in shards, the codecs of the other arrays.
- `bounds_um` covers the polygon vertices and the raster extents (the outer edges of the edge
  pixels) besides the graphs and points.
- The files recorded for a raster are its `zarr.json` and every chunk file, in path order.

## Equivalence

What a run reads today must be what the store holds, so that the spec's PR 4 can move the slide
examples onto the store with the results of main:

- the polygons of a store equal `contracts::Polygons::load` of the file, bit for bit, after the
  unit conversion and transform (the identity for the examples, skipped);
- the values, origin and pixel size of a raster equal what `maps::Map::read` reads from the
  array over its whole extent, bit for bit.

## Order of the work

One PR: the contract changes, the in-memory types and store layout, the two importers, their
place in `import_model` and `voxstrata import`, the model files of the three fields, a golden
store `geometry-slide-field` (the 281 mg field) in the contract package, and the docs.

## Left to the builder

- The data path of a raster for rules and tables (`<source>.values` is the proposal); the rules
  are evaluated in the spec's PR 2.
