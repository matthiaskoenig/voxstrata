# The optimizations of the browser build

Status: 2026-12-17, main at 0d326142. Issue #6 asked for five optimizations of the WebAssembly
build. This page checks each against the code and measures the two that were open.

Verdict: the build already has what pays off. The compiler options are set, the C libraries that
hold the hot loops are built with SIMD, the cells run on all cores, and data crosses between
JavaScript and the module once per output, not per step. SIMD for the Rust code and a `wasm-opt`
pass were measured and left out: neither changes the run time beyond the noise, and `wasm-opt`
costs about 4 minutes per build for 7.5 % less to download. The one large gain left is a parallel
transport, which needs a design of its own.

## The items of the issue

| Item | State | Where |
| --- | --- | --- |
| wasm-bindgen-rayon | Not applicable | The module is a `wasm32-wasip1` reactor with a C ABI, not a wasm-bindgen module |
| Compiler options | Done | `crates/voxstrata-wasm/Cargo.toml`: release, LTO, one codegen unit; the C libraries `-O3` |
| SIMD | Done where the time is | `-msimd128` for PETSc, libCEED and Mmg (`scripts/deps/build-wasi.sh`) |
| Multithreading | Done for the cells | The kernel pool on Web Workers ([The browser on all cores](2026-11-browser-multicore.md)) |
| Few JS to wasm crossings | Done | One call per output; arrays copied out on request; the cells through a `SharedArrayBuffer` |

**wasm-bindgen-rayon and multithreading.** wasm-bindgen-rayon gives Rayon a thread pool in a
wasm-bindgen module. voxstrata.wasm is not one: it is a wasi reactor linked by wasi-sdk against
the wasi builds of PETSc, libCEED and Mmg, and its host (`wasm/js/voxstrata.mjs`) calls its C
exports. The parallel part of a run in the browser is the cells. The kernel pool
(`wasm/js/pool.mjs`) runs them on Web Workers over a `SharedArrayBuffer`, bitwise equal to one
thread, about 3 times faster with 4 workers. The transport (the PETSc solves) stays on one thread,
and it is 62 % of the run measured below. That caps the gain of more cores at 1.25 to 1.4 times
([The browser on all cores](2026-11-browser-multicore.md#the-bound)). A parallel transport would
need threads in the module (`wasm32-wasip1-threads`, shared memory, a threaded PETSc or a domain
decomposition in one module), which is a design, not a build flag.

**Compiler options.** The release profile of the module has `lto = true` and
`codegen-units = 1`, at the default `opt-level = 3`. Panics abort by default on
`wasm32-wasip1`, so `panic = "abort"` would change nothing. The C libraries are built with `-O3 -DNDEBUG` and with
`-ffp-contract=off -fno-fast-math`, which keep the floating point that of the native build.

**SIMD.** The C libraries are built with `-msimd128`. The Rust code was not, until this check.

**Crossings.** The module imports its memory. `voxstrata_next_output` runs the simulation to the
next output inside the module; the host then reads the time and a small JSON `meta`, and copies a
field or the cell values out only when asked (`array`, a copy of the bytes, so that a later growth
of the memory cannot invalidate it). The kernel pool's calls are one per split step; in the run
below the exchange between the transport and the cells is 2.5 % of the time.

## Measured: SIMD for the Rust code, and wasm-opt

Three builds of voxstrata.wasm at 0d326142 (`scripts/wasm/build.sh --browser`, rustc 1.100.1,
wasi-sdk with clang 23.1):

- **base**: the build as it is.
- **simd**: the same with `-C target-feature=+simd128` in the Rust flags.
- **opt**: base passed through `wasm-opt -O3` (binaryen 132, with the features the module uses).

The run is `wasm/js/bench/pool.mjs --rings 1` (the SPT study on 7 lobules for 1800 s in Node 24,
the row without a pool), pinned to 4 CPUs of an i7-12700 shared with other work, three rounds
alternating the builds. Times in s:

| Build | Wall (3 runs) | Median wall | Median transport | Median cells |
| --- | --- | --- | --- | --- |
| base | 49.19, 48.90, 47.16 | 48.90 | 30.95 | 14.04 |
| simd | 50.13, 47.47, 49.25 | 49.25 | 30.96 | 14.17 |
| opt | 53.28, 48.03, 49.67 | 49.67 | 31.42 | 14.16 |

The spread of one build (about 2 s) is larger than any difference between them. The transport's
time is in PETSc's solves, which are C and already SIMD; the cells are sbmlsim-core's kernel, a
module of its own that none of the three changes.

| Build | Size | gzip -9 | Compile in Node | Build time added |
| --- | --- | --- | --- | --- |
| base | 22.71 MB | 5.93 MB | 25 ms | - |
| simd | 22.62 MB | - | - | none |
| opt | 18.46 MB | 5.49 MB | 21 ms | about 4 min |

Of base's 22.7 MB, 19.2 MB is code, 2.3 MB data and 1.2 MB the `name` section, which keeps the
function names of the stack traces a page shows. `wasm-opt` takes 19 % off the size and 7.5 % off
the download, compressed. It would add about 4 minutes of one thread to every build of the module,
in the wasm, contract, docs and release jobs, for a download 0.44 MB smaller. Neither change is
adopted.

## What is left

- **A parallel transport in the module**, the only item with a large gain: on 7 lobules the
  transport is 62 % of the run on one thread. It needs threads in the wasm module, and a design.
- If the download of the demo becomes a concern, `wasm-opt` on the released package alone (not on
  every CI build) is the cheap 7.5 %.
