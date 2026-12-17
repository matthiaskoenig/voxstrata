# The Cube_quad vessel sets imported at scale

`voxstrata import` on the five `Cube_quad` vessel sets of the Julia tree generator, from 10 to
100000 terminals per tree: wall time, peak memory and size of the geometry store of each, and a
check that the same import twice writes the same bytes. The command and the formats are in
[usage](../../usage.md#importing-geometry) and [contracts](../../contracts.md#geometry1).

## Setup

- Machine: the workstation, an Intel Core i7-12700 (20 threads), 62 GB of memory, the sets and
  the stores on local SSDs.
- Build: `cargo build --release -p voxstrata` at commit `e960c751` of the branch
  `feat/importer-pr1`.
- Models: `testdata/models/cube_quad_10.model.json` with its source path set to the set, one
  vessels source `trees` (the scaled columns, the default), the domain and the one tissue as
  shipped. The models point at the sets on the workstation, so they are not in the repository.
- Command, per set:

```bash
/usr/bin/time -v target/release/voxstrata import cube_quad_<n>.model.json --out store_<n>
```

Wall time is the `Elapsed` line and peak memory the `Maximum resident set size` of `time -v`,
store size the bytes of the store directory (`du -sb`). Each set was imported once.

## Results

| Set | Files read | Wall | Peak memory | Store | Graphs | Nodes | Edges | Terminal points |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `Cube_quad_10` | 7 | 0.90 s | 19 MB | 130 kB | 4 | 88 | 84 | 44 |
| `Cube_quad_100` | 7 | 1.03 s | 19 MB | 225 kB | 4 | 808 | 804 | 404 |
| `Cube_quad_1000` | 7 | 1.02 s | 22 MB | 1.1 MB | 4 | 8,008 | 8,004 | 4,004 |
| `Cube_quad_10000` | 7 | 1.38 s | 60 MB | 10.3 MB | 4 | 80,008 | 80,004 | 40,004 |
| `Cube_quad_100000` | 6 | 8.65 s | 371 MB | 102 MB | 4 | 800,008 | 800,004 | 400,004 |

The graphs are the four trees A, P, V and B of a set, so the counts of nodes and edges are the
sums over the four. `Cube_quad_100000` has its files flat at the top level of the set (350 MB of
Arrow); the others have a `graphs/` directory. The files read are the Arrow files of the trees
and the terminals and the other files of the set the record of the source hashes.

The wall time of the four small sets is about 0.9 s whatever the set, a fixed cost
of the write that was not investigated (`--check`, which reads and converts and writes nothing,
takes 0.00 s on `Cube_quad_10`). From 10000 on the time follows the size: 100000 terminals take
8.6 s, 7.2 s of them in the reading and converting of the source, and stay at 371 MB of memory,
an eighth of the 3 GB the task allowed.

## Determinism

`Cube_quad_1000` was imported twice into two directories and the two stores compared with
`diff -r`: identical, file for file and byte for byte.

## Reproduce

The raw numbers are in [`import-cube-quad.json`](import-cube-quad.json).
