# The Cube_quad vessel sets imported at scale

`voxstrata import` on the five `Cube_quad` vessel sets of the Julia tree generator, from 10 to
100000 terminals per tree: wall time, peak memory and size of the geometry store of each, and a
check that the same import twice writes the same bytes. The command and the formats are in
[usage](../../usage.md#importing-geometry) and [contracts](../../contracts.md#geometry1).

## Setup

- Machine: the workstation, an Intel Core i7-12700 (20 threads), 62 GB of memory, the sets and
  the stores on local SSDs.
- Build: `cargo build --release -p voxstrata` of the branch `feat/importer-pr1` with the store written from memory.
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
| `Cube_quad_10` | 7 | 0.10 s | 23 MB | 130 kB | 4 | 88 | 84 | 44 |
| `Cube_quad_100` | 7 | 0.10 s | 24 MB | 225 kB | 4 | 808 | 804 | 404 |
| `Cube_quad_1000` | 7 | 0.12 s | 24 MB | 1.1 MB | 4 | 8,008 | 8,004 | 4,004 |
| `Cube_quad_10000` | 7 | 0.48 s | 69 MB | 10.3 MB | 4 | 80,008 | 80,004 | 40,004 |
| `Cube_quad_100000` | 6 | 7.43 s | 443 MB | 102 MB | 4 | 800,008 | 800,004 | 400,004 |

The graphs are the four trees A, P, V and B of a set, so the counts of nodes and edges are the
sums over the four. `Cube_quad_100000` has its files flat at the top level of the set (350 MB of
Arrow); the others have a `graphs/` directory. The files read are the Arrow files of the trees
and the terminals and the other files of the set the record of the source hashes.

The time follows the size of the set: 10, 100 and 1000 terminals take 0.1 s, 10000 take 0.48 s
and 100000 take 7.4 s, 7.2 s of them in reading and converting the source and 0.2 s in writing
the store. Peak memory is 443 MB at 100000, about four times the 102 MB store, which the
importer holds in memory while it writes it; the 3 GB the task allowed is far off.

An earlier version of the importer took 0.9 s on each of the three small sets. The zarrs
filesystem store calls `fsync` on every file it writes: 168 files at about 5 ms each were 0.85 s
of the 0.97 s of `Cube_quad_10`, and the threads that waited for them spun in `sched_yield`.
The store is now written into a store in memory and its files are written one by one without a
sync, which gives the same bytes (compared on the sets 10, 1000 and 100000) at a tenth of the
time. A store which a crash leaves partial is refused on the next import as a directory that
is not empty.

## Determinism

`Cube_quad_1000` was imported twice into two directories and the two stores compared with
`diff -r`: identical, file for file and byte for byte.

## Reproduce

The five models are copies of `testdata/models/cube_quad_10.model.json` with the `id` set to
`cube_quad_<n>` and the source `path` set to the absolute path of the set, `Cube_quad_<n>` under
the vessel trees of the Julia generator; the sets are read-only. The command is the one under
Setup. The raw numbers are in [`import-cube-quad.json`](import-cube-quad.json).
