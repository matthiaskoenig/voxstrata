# The latest APAP slides imported, whole sections and a field

`voxstrata import` on the current analysis of the mouse APAP dose series: the whole section of
each of the 20 H&E slides and one 500 um field, each a slideviz export of the tagged polygons
(`polygons/1`) and the zonation, CYP2E1 and necrosis maps, read into a `geometry/1` store. All 21
imports succeed; a whole section, up to 100,086 points and three rasters of up to 26 million
pixels, takes at most 1.09 s and 768 MB. The command and the formats are in
[usage](../../usage.md#importing-geometry) and [contracts](../../contracts.md#geometry1).

## Setup

- Machine: the workstation, a 12th Gen Intel Core i7-12700 (20 threads), 67 GB of memory (the
  `MemTotal` of `/proc/meminfo`), the slides on a network share and the outputs on a local SSD.
- voxstrata: commit `7bfce5c3` (branch `feat/importer-slides`), a clean tree, `cargo build
  --release -p voxstrata`; the stores record that commit and `dirty: false`.
- slideviz: commit `099634d`, its uv environment (`scripts/`) and its pixi environment
  (`mesh/`) as they are (`uv run --frozen --no-sync`, `pixi run --as-is`: nothing installed or
  synced), without bytecode (`PYTHONDONTWRITEBYTECODE=1`), so that nothing is written into the
  checkout.
- Slides: `SLIDEVIZ_DATA=/data/koeniglab/image.analysis/mouse_apap_dose_series/slideviz` (read
  only): per animal `<slide>_he.crop` and `<slide>_cyp2e1.crop` (the liver-only crops of the
  `.czi` originals) with their sidecars, and `predictions/` (the lumen masks, the necrosis call
  maps, the CYP2E1 readouts and the lobules files). Every one of the 20 H&E slides has its four
  prediction files, so all are run.
- Command:

```bash
scripts/e2e/slide_import.sh  # OUT=$CARGO_TARGET_DIR/e2e/slide_import
```

The script runs, per case (the field, then every section, one after the other at nice 10):

1. slideviz `scripts/mesh_inputs.py --he <slide>_he.crop --lumen --necrosis --cyp2e1 --lobules`,
   with `--centre ROW COL --size-um 500` for the field;
2. slideviz `mesh/polygons.py --tolerance-um 2 --variant follow`;
3. slideviz `scripts/write_scene.py --polygons --size-um 5:20 --lobules --slides SLIDEVIZ_DATA
   --cyp2e1 --necrosis`;
4. a `model/1` beside the scene, of the shape of
   `testdata/studies/slide_fields/281mg_m1/field.model.json`: the slide of the scene, the
   polygons as source `field` (the field) or `section` (a section), the three maps as raster
   sources on their own grid, the tissues `necrotic` (the label `<source>.necrotic`) and
   `surviving` (the rest), and one selection per edge tag the polygons file has;
5. `/usr/bin/time -v voxstrata import model.json --out store`.

Wall time is the `Elapsed` line and peak memory the `Maximum resident set size` of `time -v`,
store size the bytes of the store directory (`du -sb`). MB and GB are 10^6 and 10^9 bytes
throughout (the KiB of `time -v` and of `/proc/meminfo` are converted). Each case was imported
once.

## The maps made anew

The slides were cropped anew on 2026-12-16 (liver-only crops of the `.czi` originals,
`<stem>.crop`). The level 3 of a crop's pyramid (the working grid of the maps, 1.77 um) is one or
two pixels larger along an axis than that of the earlier OME-Zarr slides (for `281mg_m1` 3256 x
5244 pixels against 3255 x 5243) on every slide. The CYP2E1 readouts (2026-12-16) are on the new
grid; the lumen masks (`necrosis_lumen.py`, 2026-10-11) and the lobules files
(`zonation_layers.py`, 2026-12-01) are still on the old one. slideviz refuses the mix:
`mesh_inputs.py` stops with `a map of shape (3255, 5243) matches no H&E level` on every slide, and
`write_scene.py --cyp2e1` with `the cyp2e1 map (3256, 5244) ... is not on the working grid (3255,
5243) of the lobules file`. Run with `REGENERATE=none`, the script records the first of these as
the failure of the field's step `inputs` (exit status 1).

The script therefore builds `OUT/predictions`, afresh at the start of every run: a link to every
file of `predictions/`, but the maps of a slide whose grid is not a level of its H&E slide
(`scripts/e2e/slide_import/grids.py`, the check of `mesh_inputs.py`), which it makes anew there
(`REGENERATE=auto`, the default; `REGENERATE=none` takes the data as it is). On this data that is
the lumen mask and the lobules file of every one of the 20 slides; the readouts and the necrosis
call maps are used as they are.

- Lobules: slideviz `scripts/zonation_layers.py --slides SLIDEVIZ_DATA --blocks <slide>_ --workers
  1`, on the current crops, their registration (2026-12-15) and the non-rigid fields in
  `transforms/`, as the run of 2026-12-01.
- Lumen: `necrosis_lumen.py` cannot be run here: it reads the nested per-tile necrosis
  predictions (`*_predictions.json`), which its run record names under a folder that is not on
  this machine. The mask itself it makes from the H&E slide alone, with
  `necrosis_lumen.slide_lumen`; `scripts/e2e/slide_import/slide_lumen.py` calls that function
  on each crop as `necrosis_lumen.py` does (the same settings: `LUMEN_UM` 1.8, `GLASS_OD` 0.02,
  `LUMEN_OPEN_UM` 4, `LUMEN_MIN_UM2` 500) and writes `lumen`, `lumen_um` and the `meta` record
  with the same keys. The masks are those `necrosis_lumen.py` makes, but the files carry no
  per-tile lumen shares (`tile_lumen`) and no area check, which `mesh_inputs.py` does not read.

On `281mg_m1` the new lumen mask agrees with the old one on 99.6 % of the old grid's pixels; it
holds 135,663 lumen pixels against 187,461 (the crop is liver only now). Making the two maps anew
took 13 to 25 s per slide (2 to 4 s the lumen mask, the rest `zonation_layers.py`); for
`281mg_m1` they were made once, for the field, so its section shows 0 s.

## The field

The field is the one of `testdata/studies/slide_fields/281mg_m1`: slide
`mouse_apap_281mg_m1_he`, centre (11656, 28904) in level-0 pixels, as
`scripts/e2e/m4_meshing.sh` cut it. Against the example, made with slideviz `98b30a7` from the
earlier OME-Zarr slides:

| | Example (testdata) | Fresh export |
| --- | --- | --- |
| Polygons `origin_um` (row, col) | 2327.401, 6140.378 | 2327.401, 6140.378 |
| Areas (surviving, necrotic) | 8, 1 | 8, 1 |
| Points | 853 | 850 |
| Edge chains | 17 | 15 |
| Edge points | 542 | 541 |
| Necrotic share | 51.89 % | 51.9 % |
| Map grid | 288 x 288 | 288 x 288 |
| Map pixel | 1.7685842 um | 1.7682470 um |
| Map `origin_um` (x, y) | 6135.219, 2322.151 | 6135.817, 2321.708 |

The field's window is the same square of the H&E level 3 (the same `origin_um` of the polygons).
The maps' pixel is 0.02 % smaller and their origin a third of a pixel off, because the level 3 of
the crop is one pixel wider and taller; the edge chains differ by one `section_edge` and one
`central_wall` piece, from the new lumen mask and the necrosis calls of 2026-12-16. Both are
slideviz-side changes since the example was written, not a different centre.

The import of the field:

| Case | Areas | Rings | Points | Edge chains | Edge points | Raster (px) | Wall | Peak memory | Store |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `field_281mg_m1` | 9 | 11 | 850 | 15 | 541 | 288 x 288 | 0.02 s | 36 MB | 424 kB |

## The whole sections

| Case | Areas | Rings | Points | Edge chains | Edge points | Raster (px) | Wall | Peak memory | Store |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `000mg_m1` | 12 | 168 | 7,425 | 362 | 7,577 | 3,591 x 4,663 | 0.50 s | 546 MB | 48.6 MB |
| `000mg_m2` | 32 | 236 | 10,751 | 364 | 10,618 | 2,843 x 4,859 | 0.41 s | 474 MB | 41.9 MB |
| `000mg_m3` | 12 | 200 | 5,594 | 542 | 5,840 | 2,698 x 4,518 | 0.38 s | 431 MB | 38.0 MB |
| `089mg_m1` | 9 | 235 | 7,676 | 1,009 | 8,450 | 4,382 x 5,871 | 0.73 s | 768 MB | 73.2 MB |
| `089mg_m2` | 1 | 176 | 4,991 | 397 | 5,212 | 2,934 x 5,479 | 0.47 s | 521 MB | 48.3 MB |
| `089mg_m3` | 2 | 112 | 4,572 | 268 | 4,728 | 3,674 x 4,850 | 0.58 s | 584 MB | 63.3 MB |
| `158mg_m1` | 64 | 253 | 11,516 | 467 | 9,180 | 3,451 x 4,775 | 0.52 s | 542 MB | 56.7 MB |
| `158mg_m2` | 230 | 614 | 51,911 | 658 | 29,375 | 3,330 x 4,922 | 0.55 s | 579 MB | 55.5 MB |
| `158mg_m4` | 4 | 254 | 8,628 | 639 | 9,001 | 4,727 x 4,555 | 0.69 s | 702 MB | 73.0 MB |
| `281mg_m1` | 286 | 594 | 91,356 | 602 | 50,269 | 3,063 x 4,903 | 0.59 s | 567 MB | 54.5 MB |
| `281mg_m2` | 230 | 527 | 80,173 | 844 | 45,519 | 3,245 x 4,262 | 0.55 s | 512 MB | 47.2 MB |
| `281mg_m3` | 229 | 557 | 66,465 | 949 | 37,762 | 4,454 x 2,754 | 0.44 s | 462 MB | 37.5 MB |
| `281mg_m4` | 257 | 650 | 85,291 | 1,146 | 49,850 | 2,794 x 5,251 | 0.56 s | 555 MB | 52.4 MB |
| `375mg_m1` | 288 | 783 | 85,058 | 1,466 | 50,021 | 2,758 x 5,402 | 0.56 s | 546 MB | 42.6 MB |
| `375mg_m2` | 498 | 1,014 | 73,600 | 710 | 39,846 | 5,167 x 3,171 | 1.09 s | 591 MB | 60.6 MB |
| `375mg_m3` | 326 | 644 | 89,709 | 623 | 50,315 | 3,407 x 4,663 | 0.56 s | 575 MB | 51.2 MB |
| `500mg_m1` | 410 | 767 | 92,398 | 929 | 52,369 | 3,006 x 5,134 | 0.65 s | 598 MB | 59.0 MB |
| `500mg_m2` | 435 | 1,054 | 78,238 | 1,518 | 45,153 | 4,595 x 3,347 | 0.48 s | 557 MB | 39.3 MB |
| `500mg_m3` | 306 | 718 | 100,086 | 1,066 | 57,552 | 3,622 x 5,359 | 0.66 s | 690 MB | 64.7 MB |
| `500mg_m4` | 400 | 959 | 98,061 | 1,392 | 56,413 | 3,530 x 4,946 | 0.62 s | 655 MB | 52.9 MB |

Areas, rings, points (of the rings), edge chains and edge points are those of the polygon set
(`polygons <id>:` of the command's output); the raster size is that of each of the three maps (the
scene crops them to the polygons' extent). The import of a section takes 0.38 to 1.09 s and 431 to
768 MB; its store holds 37 to 73 MB, nearly all of it the three rasters (float64, compressed: 62.3
of the 64.7 MB of `500mg_m3`, the polygons 2.1 MB). The sections with much necrosis, `158mg_m2`
and every section from 281 mg/kg on, have 229 to 498 areas and 51,911 to 100,086 points: the
necrotic areas and the surviving islands between them. The controls, the 89 mg/kg sections and
`158mg_m1` and `158mg_m4` have 1 to 64 areas and 4,572 to 11,516 points.

The slideviz steps before each import, wall time and the peak memory of the three:

| Case | Regenerate | mesh_inputs.py | polygons.py | write_scene.py | Peak memory (slideviz) |
| --- | ---: | ---: | ---: | ---: | ---: |
| `field_281mg_m1` | 17 s | 4.2 s | 0.3 s | 1.5 s | 523 MB |
| `000mg_m1` | 17 s | 4.2 s | 2.1 s | 4.9 s | 840 MB |
| `000mg_m2` | 14 s | 3.7 s | 2.6 s | 4.2 s | 714 MB |
| `000mg_m3` | 13 s | 3.3 s | 1.6 s | 3.7 s | 644 MB |
| `089mg_m1` | 25 s | 6.2 s | 2.6 s | 7.0 s | 1,223 MB |
| `089mg_m2` | 15 s | 4.5 s | 1.5 s | 4.7 s | 831 MB |
| `089mg_m3` | 17 s | 4.7 s | 1.6 s | 5.6 s | 901 MB |
| `158mg_m1` | 17 s | 4.1 s | 2.1 s | 4.9 s | 855 MB |
| `158mg_m2` | 16 s | 4.8 s | 4.0 s | 5.0 s | 827 MB |
| `158mg_m4` | 22 s | 5.1 s | 2.5 s | 6.9 s | 1,039 MB |
| `281mg_m1` | 0 s | 4.0 s | 6.3 s | 4.7 s | 771 MB |
| `281mg_m2` | 15 s | 3.7 s | 6.1 s | 4.2 s | 721 MB |
| `281mg_m3` | 14 s | 3.3 s | 4.7 s | 3.8 s | 664 MB |
| `281mg_m4` | 15 s | 3.9 s | 6.6 s | 4.6 s | 754 MB |
| `375mg_m1` | 14 s | 4.0 s | 6.8 s | 4.7 s | 768 MB |
| `375mg_m2` | 19 s | 6.6 s | 8.5 s | 6.9 s | 832 MB |
| `375mg_m3` | 18 s | 4.2 s | 6.8 s | 4.8 s | 823 MB |
| `500mg_m1` | 17 s | 4.3 s | 12.2 s | 4.8 s | 790 MB |
| `500mg_m2` | 15 s | 3.9 s | 6.4 s | 4.7 s | 787 MB |
| `500mg_m3` | 18 s | 4.7 s | 7.7 s | 5.6 s | 960 MB |
| `500mg_m4` | 15 s | 4.3 s | 7.9 s | 5.0 s | 876 MB |

Nothing failed: every slideviz step and every import of the 21 cases ran through, and no step
came near the 67 GB of the machine (peak 1.2 GB in slideviz, 0.8 GB in the import).

## The equivalence on the fresh export

The tests of the polygons and the raster importer compare the import bit for bit with
`contracts::Polygons::load` and `maps::Map::read` on the example field. Two ignored tests do the
same on the export in the scene folder which `VOXSTRATA_SLIDE_EXPORT` names
(`fresh_export_equals_polygons_load`, `fresh_export_equals_map_read`; CI does not run them, as it
has no slides). On the fresh field and on the sections of `281mg_m1` and `500mg_m2`, both pass:

```bash
VOXSTRATA_SLIDE_EXPORT=$OUT/cases/field_281mg_m1/scene \
  cargo test -p geometry --all-features --test import_polygons --test import_raster fresh_export \
  -- --ignored
```

## Reproduce

```bash
export CARGO_TARGET_DIR=...  # OUT defaults to $CARGO_TARGET_DIR/e2e/slide_import
scripts/e2e/slide_import.sh  # SLIDEVIZ_DATA, SLIDEVIZ_REPO, SLIDES, FIELD, REGENERATE
```

`OUT/cases/<case>/` holds each step's output, log and `time -v` record, the model, the store and
`result.json`; `OUT/results.json` gathers the cases and the maps made anew. The raw numbers of
this page are that file of the run, [`slide-import.json`](slide-import.json).
