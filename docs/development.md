# Development

How voxstrata is tested, measured and changed. The toolchain and the build of the native
dependencies are in [Installation](installation.md).

## Repository

| Path | Content |
| --- | --- |
| `crates/petsc-sys`, `crates/ceed-sys`, `crates/mmg-sys` | `bindgen` bindings of PETSc, libCEED and Mmg's 3D library (`mmg-sys` links `libmmg3d.a` statically; PETSc is built without Mmg) |
| `crates/petsc`, `crates/ceed` | thin safe wrappers of the calls voxstrata uses |
| `crates/contracts` | `scene/1` and `study/1` (serde), and their JSON Schemas in `schemas/` |
| `crates/mesh` | gmsh files and generated meshes to DMPlex with tags, refinement, partitioning, partition-independent element ids |
| `crates/mesher` | tagged polygons and ideal lobules to a graded triangle mesh (spade and our own Delaunay refinement), and 3D lobules to tetrahedra (Mmg, or our own isosurface stuffing) |
| `crates/maps` | Zarr v3 maps: windowed reads, bilinear samples and gradients |
| `crates/pde` | P1 discretization, libCEED operators (QFunctions in `crates/pde/qfunctions/`), multigrid, transport, Darcy flow, mass balance, exchange with cells |
| `crates/cells` | cell models per element: the engine path and the batched path, natively (feature `native`); the batched kernel of sbmlsim-core in the browser build |
| `crates/driven` | the arithmetic of the driven coupling of cells and transport (the drive, the secant with its guard, the acceptance), shared by the finite elements and the voxel engine; no dependencies |
| `crates/simulation` | a study as a simulation in memory: setup, the coupled runs of fields and cells, stepped from output time to output time, the summary and the VTU outputs |
| `crates/vascular` | transport of substances in vascular trees as compartment equations (one well-mixed compartment per vessel edge): the Radau IIA sweep in flow order, the trees and the terminals as one system or coupled by time steps, several substances, exact amounts, and a network of compartments with given flows; the voxel engine's trees with `voxel.trees: "compartments"` ([The trees as compartments](methods/voxel/compartments.md), [results](results/2026-12-28-vascular-ode.md)) |
| `crates/voxstrata` | the command line: `voxstrata run` over `crates/simulation`, `voxstrata mesh` |
| `crates/voxstrata-wasm` | the browser build: voxstrata in `wasm32-wasip1`, a reactor with a C ABI over its memory (not a member of the native workspace) |
| `wasm/host` | a wasmtime host of the browser build and its agreement tests with the native build (a workspace of its own) |
| `wasm/js` | the package `@voxstrata/wasm`, the live API of the browser build: the JavaScript glue `voxstrata.mjs`, its kernel pool (`pool.mjs`, `kernel-worker.mjs`), its TypeScript declarations, its Node tests and the benchmark of the pool (`bench/`) |
| `crates/test-support` | helpers of the tests, among them runs under `mpiexec` |
| `testdata/` | meshes, maps, models, contracts and example studies of the tests |
| `scripts/deps/` | the builds of the dependencies, native (`build-native.sh`) and wasm32-wasip1 (`build-wasi.sh`, with its smoke test `wasi-smoke/`), and their patches (`patches/`, each explained in its `README.md`) |
| `scripts/wasm/` | the build of the browser build and of what its tests need (`build.sh`) |
| `scripts/licenses/`, `about.toml`, `about.hbs` | the third-party notice of `@voxstrata/wasm` (`notices.sh`: cargo-about's configuration and template, the hand entries and their license texts) |
| `scripts/release/` | the one version (`versions.py`), the cut of a release (`cut.sh`) and its sources asset (`sources.sh`) |
| `scripts/check.sh` | the checks, in two tiers: `--fast` after each change, and the full one before a pull request (what CI runs, the full test suite, the heavy mesher sweeps and the browser build's tests) |
| `scripts/e2e/`, `scripts/bench/` | the end-to-end runs on real slides, and the benchmarks |
| `spike/petsc-wasm/`, `spike/mmg/RESULT.md` | the spikes of milestone 0 (PETSc and libCEED from Rust in `wasm32-wasip1`) and milestone 4 (Mmg through `DMAdaptMetric`, natively and in `wasm32-wasip1`: its result; the code is in the history) |
| `docs/` | these pages; `docs/superpowers/` holds the design documents and plans of the milestones, which are not part of the site |
| `overrides/` | the theme's additions: the identity in the header and the head, and `redirect.html`, the template of the pages which moved to Voxstrata Studio ([Moved pages](redirects.md)) |

## Native CUDA build

On a Linux NVIDIA host with the CUDA toolkit, build the optimized native dependencies once.
The CUDA build reuses their MPI, Mmg, BLAS and LAPACK installation. Set
`CUDA_ARCH` to the GPU's compute capability without the decimal point. This example uses
an Ada GPU (8.9) and the Debian toolkit with GCC 12 as the nvcc host compiler.

```bash
scripts/deps/build-native.sh opt
CUDA_DIR=/usr CUDA_ARCH=89 CUDA_HOST_CXX=/usr/bin/g++-12 JOBS=8 scripts/deps/build-cuda.sh
. deps/install/native-cuda/env.sh
CARGO_TARGET_DIR=target/cuda cargo build --release -p voxstrata
CUDA_VISIBLE_DEVICES=0 target/cuda/release/voxstrata run \
  testdata/studies/lobules/spt_quick.study.json --out out-cuda -- \
  -cells_ceed /gpu/cuda/gen
```

This selects the CUDA backend for batched cells and retains CPU transport. To test CUDA
PETSc algebra as well, add `-mat_type aijcusparse -dm_vec_type cuda -dm_mat_type aijcusparse`.
With an MPI installation that lacks CUDA support, also pass `-use_gpu_aware_mpi 0`;
otherwise PETSc's device-pointer MPI probe can fail during initialization. The PDE limiter
and coupling still use host arrays, so CUDA algebra needs end-to-end measurements.
`-ceed /gpu/cuda/gen` separately selects CUDA for the libCEED PDE operators.

For large runs, the experimental per-field option `-S_afc_ceed /gpu/cuda/ref` keeps the convex
limiter and limited Newton matrix assembly on the GPU. It requires CUDA PETSc vectors and
matrices as above. Set `CUDA_VISIBLE_DEVICES` to exactly one GPU per MPI rank; the solver
rejects multiple visible devices for this path. Add `-P_afc_ceed /gpu/cuda/ref` for field `P`,
or put `-afc_ceed /gpu/cuda/ref` in `solver.petsc_options` to apply it to every field. The CPU
reference backend `/cpu/self/ref/serial` runs the same kernels for validation. Omitting
`-afc_ceed` preserves the existing implementation. The FCT limiter retains its host implementation.

First use compiles device kernels. Small runs can be slower, so measure the complete study.
Step bounds, coupling and some multigrid operations still access host memory. The native
pointer interoperability synchronizes at library boundaries; each rank uses its assigned GPU.

The CUDA build needs wasi-sdk like every other build (see [Installation](installation.md)):
bindgen in `crates/ceed-sys` and `crates/petsc-sys` uses its clang, so set `WASI_SDK_PATH` when
it is not in `~/opt/wasi-sdk`. The test `crates/pde/tests/device_interop.rs` runs its PETSc and
libCEED array handoffs on the GPU with `VOXSTRATA_TEST_CUDA_INTEROP=1`; with an MPI that is not
GPU-aware, also set `PETSC_OPTIONS="-use_gpu_aware_mpi 0"`:

```bash
PETSC_OPTIONS="-use_gpu_aware_mpi 0" VOXSTRATA_TEST_CUDA_INTEROP=1 CUDA_VISIBLE_DEVICES=0 \
  CARGO_TARGET_DIR=target/cuda cargo test --release -p pde --test device_interop
```

`CUDA_PREFIX` selects the GPU installation, `CUDA_BUILD_DIR` its scratch directory, and
`PETSC_CPU_DIR` the existing CPU installation. The GPU installation links its static BLAS and
LAPACK and copies Mmg's headers and 3D library, so it does not need the CPU installation after
the build. With an existing CUDA-enabled libCEED, set
`CUDA_CEED_DIR` to its prefix and run `scripts/deps/build-cuda.sh petsc`. To build libCEED
alone, run `scripts/deps/build-cuda.sh ceed`. The latter installs into `CUDA_CEED_DIR`,
which defaults to `CUDA_PREFIX`. The CPU and browser builds keep their own prefixes.

## Tests

The checks come in two tiers:

```bash
scripts/check.sh --fast  # each development task: 2 to 4 min with a warm build
scripts/check.sh         # before a pull request: 15 to 20 min on 10 CPUs; --ci: as CI
```

Both need `uvx` ([uv](https://docs.astral.sh/uv/)), which runs the Python tools at their pinned
versions, and [cargo-about](https://github.com/EmbarkStudios/cargo-about) at the version
`scripts/licenses/notices.sh --cargo-about-version` prints (`cargo install --locked --features cli
cargo-about@<version>`; without it the check names the command). `--fast` runs the format, the
process hygiene of the scripts, the check of the CPUs of the tests (below), the lint of the
workflows of CI (actionlint, with ShellCheck on the scripts of their steps), the tests of the Python
scripts (pytest), the check of the third-party notice of `@voxstrata/wasm`
(`scripts/licenses/notices.sh --check`, [Licenses](licenses.md#what-a-release-ships)), Clippy, the
fast tests (the profile `fast` of `.config/nextest.toml`, the tests CI runs, below), the doctests
and the API docs, ShellCheck and Ruff, and the strict build of the documentation (which fails on a
broken link or anchor). Run it after each change. The full check, before a pull request
(and before a push to `main`), runs what CI runs and what CI leaves out: the format, the process
hygiene of the scripts, the check of the CPUs of the tests, actionlint, the tests of the Python
scripts and the check of the third-party notice (as the jobs `lint` and `check` of CI, also with `--ci`),
Clippy, the full test suite, the doctests, the heavy quality sweeps of the mesher in a release build
(in the background, beside the steps after them), ShellCheck and Ruff, the browser build with its
Clippy and its tests when its prerequisites are there (below), the contract packages as the job
`contract` of CI builds them (the release build and `scripts/contract/build.sh` into
`target/contract`, see [The packages](contracts.md#the-packages); it needs Node and npm). The
checks of Voxstrata Studio are in [its repository](#voxstrata-studio). Every step runs through
`run_sim` of `scripts/lib/proc.sh` (CPUs 0-9 at nice 10, a time limit, no process left behind);
nextest runs on as many test threads as `PROC_CPUS` has CPUs (`TEST_THREADS` overrides it). The
single commands:

```bash
. deps/install/native-check/env.sh
cargo nextest run --workspace   # one process per test; some start mpiexec
cargo test --doc --workspace    # doctests, among them compile_fail tests
```

Plain `cargo test` fails for a test file which initializes PETSc in more than one test: PETSc
can be initialized once per process, and only nextest gives each test its own.

The voxel engine's CUDA tests skip without a GPU; on a machine with one, `VOXSTRATA_REQUIRE_CUDA=1`
makes them fail instead. Before a pull request which touches the engine's GPU code, also run them
with `VOXSTRATA_POISON_FREED=1 VOXSTRATA_REQUIRE_CUDA=1 cargo nextest run -p voxel`: every buffer of
the engine is then set to all ones when it is freed, so a kernel which reads a buffer after its
free fails its test instead of reading what the memory still held.

To check the engine's device memory accesses, run the CUDA test binaries under NVIDIA's
compute-sanitizer on hu-gpu, `/usr/local/cuda-13.0/bin/compute-sanitizer` (2025.3.1; the older
one of Ubuntu's package does not run with driver 580): build them with
`cargo test -p voxel --no-run`, then, from `crates/voxel`, run each binary cargo prints as
`Executable` (not through cargo, which the sanitizer would watch instead) on one free card with
`VOXSTRATA_REQUIRE_CUDA=1 CUDA_DEVICE_ORDER=PCI_BUS_ID CUDA_VISIBLE_DEVICES=<card>
compute-sanitizer --tool memcheck --leak-check full --error-exitcode 99 <binary> --test-threads=1`,
for the binaries sweep_cuda, perfusion_cuda, run_cuda, device_plan, observe_cuda, cells_cuda,
bile_cuda, exit_cuda, residual and perfusion and the library's (about 1.5 h together); then
`--tool racecheck` and `--tool synccheck` on sweep_cuda and observe_cuda and `--tool initcheck` on
sweep_cuda, device_plan and run_cuda. The ignored (heavy) tests stay out. With one card the
sanitizer counts one error in cells_cuda, the `CUDA_ERROR_INVALID_DEVICE` of
`the_cells_refuse_a_bile_on_another_card`'s look for a second card (it then skips); under
initcheck `the_device_plan_peaks_within_100_bytes_per_voxel` fails, as initcheck's own device
memory raises the peak it measures (115 bytes per voxel against 86.5 without). Racecheck takes hours
on a perfusion at 400 um: limit it to the kernels under test with
`--kernel-name 'regex=^(sums|groups)$'` or leave the solver's out with `--kernel-name-exclude`
(`--kernel-regex kns=a|b` matches the text `a|b` and checks no kernel).

`.config/nextest.toml` gives each test its CPUs (`threads-required`): one, or for a test which
starts `mpiexec` or runs on several threads the most processes times threads it runs at once, so
that on as many test threads as CPUs the tests never take more CPUs than there are (MPI processes
stall when other tests take their CPUs). On the runners of CI (the profile `ci`) these tests run
alone. A new test which starts `mpiexec` or threads joins the list of its count and that of the
profile `ci`: `scripts/tests/nextest_config.py` (in both tiers, and in CI) checks that the lists
agree and that every test which calls the helpers that start processes or threads (test_support's
`parallel*` and `on_threads*`, `Mpiexec`, `voxstrata_parallel*`, `Parallel::new` with more than
one thread, the CLI on several threads, and the fns of its file which call them) is in them;
before the full suite it also checks that every name in them is a test. nextest starts the
longest tests first (`priority`), so that none of them is left to run alone at the end, and ends
a test which hangs after ten minutes. A test which runs
a program (a test under `mpiexec`, the `voxstrata` binary) kills it after 5 min times the
1-minute load of the machine per CPU of the test when the run starts, rounded up, at most 9 min
(`test_support::timeout`; `VOXSTRATA_TEST_TIMEOUT_SCALE`, a whole number, raises the factor, and
`VOXSTRATA_TEST_TIMEOUT_MAX`, in seconds, sets the most), so that a hang ends with all its
processes before nextest ends the test, and a loaded machine slows the runs without failing
them; the program also gets a signal when its test ends (`PR_SET_PDEATHSIG`: TERM for `mpiexec`,
which ends its processes, KILL for others), so none outlives a test nextest ended.
`scripts/check.sh` runs nextest with a copy of its configuration whose `slow-timeout` periods,
and the time limit of each step, it scales by the load per CPU of `PROC_CPUS` when it starts, at
least by 3 (`CHECK_TIMEOUT_SCALE` overrides it): these are backstops for a hang in a test's own
process, and the load may rise while the suite runs. It gives the runs the same least factor and
at most a minute less than nextest's limit of a test, and prints the factor first. The tests run
on one thread each: `Threads::from_options(Some(1), ..)` in the tests of the library,
`VOXSTRATA_THREADS=1` in those which run the CLI, unless a test is about the threads; the browser
build takes the default. The tests build with the profile `test` of `Cargo.toml`, the workspace at
opt-level 2 and its dependencies at 3, with the debug assertions and the overflow checks of a
debug build (`cargo build` stays unoptimized; `CARGO_PROFILE_TEST_OPT_LEVEL=0 cargo nextest run
...` builds the tests unoptimized, for a debugger), and run against the `native-check` build
(`-O2` with PETSc's debugging checks).

The default profile is the full suite. `scripts/check.sh --fast` runs the profile `fast`
(`cargo nextest run --workspace --profile fast`) and CI the profile `ci`, which inherits its
tests: they leave out, by the filter of the profile `fast` in `.config/nextest.toml`, the tests
which only the full suite runs:

- the runs on 3 processes (`parallel_on_3_processes`): every test binary with one also runs the
  same test on 2 processes, the parallel code path with its communication and agreement; and the
  runs alike of the driven coupling on 3 and 4 processes, the same bytes from run to run
  (`runs_on_three_processes_are_reproducible`, `runs_on_four_processes_are_reproducible`), which
  sample the order in which messages arrive and rely on it varying by itself from run to run
  (on idle cores, each process bound to its own, it can stay the same);
- the tests which take more than 10 s on a CI runner: the quality sweeps of the mesher
  (`quality_sweep_rings_0`, `_rings_1`, `_radius_limits`), the runs on the generated lobule
  (every test named `*_on_generated_lobule`: `coupled_conservation_on_generated_lobule`,
  `driven_converges_on_generated_lobule`, `cells_parallel_matches_one_on_generated_lobule`;
  `mesh_override_matches_generated`, `simulation_matches_cli` (the library against the CLI),
  `lobule_spt_runs`, `output_bytes_equal_across_threads`, `driven_bitwise_across_threads`) and on
  the slide field (`slide_field_*`), `result_is_partition_independent`, the convergence orders
  of the flow on the tagged mesh and of its conservative velocity and the bound of the multigrid
  iterations, the emulated and the partitioned CPU sweeps of set 10 against the one-card sweep
  (of `voxel::emulate` the sweeps in double and in single and the passes counted where the values
  differ, `the_partitioned_cpu_sweep_equals_the_whole_bit_for_bit` and
  `a_partitioned_sweep_with_a_volume_source_equals_the_whole_bit_for_bit`; the sweep in single in
  its first steps, the twin of 2 cuts and the box with a volume source stay), and the 2-process
  runs of the mesh, the flow and the multigrid.

They were about 567 s of the 915 s of test time on a CI runner when last measured, before the
bytes of the driven coupling on 1 and 4 threads (about 80 s locally) joined and before the tests
were optimized, most of it in tests which run alone on a CI runner. CI keeps the contracts and
schemas, the mesher's fixture and small meshes, the toy lobule and the SPT toy study end to end
through the CLI, and the 2-process runs of the other crates on both MPI implementations. A test
which grows beyond 10 s on a CI runner joins the filter.

The tests are the acceptance of each milestone: manufactured solutions with their convergence rates,
conservation of the mass balances, agreement across 1, 2 and 3 processes within 1e-10 at tight test
settings (fixed transport steps; on the generated lobule also the linear solves and the cells to
1e-12, see [Running a study](usage.md)), the cell paths against each other and against sbmlsim-core,
and end-to-end runs of the CLI on the [example studies](examples.md). The compiled cell models of
the tests go to a cache directory of the test binary in the temporary directory, not to the cache of
the user.

The JSON Schemas in `schemas/` are generated from the contracts; a test fails when they are
stale:

```bash
cargo run -p contracts --example write-schemas
```

The bile phase's variant of the gadoxetate cell model, `testdata/models/gdeobdtpa_liver_bile.xml`,
is generated from `gdeobdtpa_liver.xml`; `scripts/tests/bile_variant_current.sh` (in
`scripts/check.sh` and CI) fails when it is stale and prints the command that regenerates it:

```bash
uv run --no-project --with python-libsbml==5.20.4 python3 scripts/models/bile_variant.py \
  testdata/models/gdeobdtpa_liver.xml testdata/models/gdeobdtpa_liver_bile.xml
```

Likewise the SPT model whose cells release P whatever the blood holds (`PEX` irreversible, its
rate of `P` alone), `testdata/models/spt_release_only.xml`, for the driven coupling's test of a
release into empty blood, is generated from `spt_liver_cell.xml` and checked by
`scripts/tests/release_only_variant_current.sh`:

```bash
uv run --no-project --with python-libsbml==5.20.4 python3 scripts/models/release_only_variant.py \
  testdata/models/spt_liver_cell.xml testdata/models/spt_release_only.xml
```

The liver model of the combined gadoxetate and ICG study, `testdata/models/ged_icg_liver.xml`, is
not generated here: it is the flat model of the composition `ged_icg_liver.composition.json`
beside it, written by voxstrata-models
([the study](examples.md#gadoxetate-and-icg-through-the-trees)).

## Lint

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
```

The shell scripts and the Python of the scripts are kept clean of ShellCheck's and Ruff's
findings, the Python in Ruff's format, the workflows of CI clean of actionlint's (with ShellCheck
on the scripts of their steps), and the tests of the Python scripts pass (the last two also in the
job `lint` of CI; `scripts/check.sh` runs them all, in both tiers):

```bash
git ls-files '*.sh' | xargs uvx --from shellcheck-py==0.11.0.1 shellcheck -x
git ls-files '*.py' | xargs uvx --from ruff==0.17.6 ruff check
git ls-files '*.py' | xargs uvx --from ruff==0.17.6 ruff format --check
uvx --from actionlint-py==1.7.12.25 --with shellcheck-py==0.11.0.1 \
    actionlint .github/workflows/*.yml
uvx --with numpy --with matplotlib pytest -q scripts/tests
```

## WebAssembly dependencies

The browser build links PETSc, Mmg and libCEED compiled for `wasm32-wasip1` with wasi-sdk,
as static libraries in `deps/install/wasi`:

```bash
scripts/deps/build-wasi.sh       # into deps/install/wasi
scripts/deps/wasi-smoke/run.sh   # in wasmtime: Mmg's 3D library adapts a cube, printing nothing
```

Both builds, native and wasm, copy the sources and apply the patches of `scripts/deps/patches`;
its `README.md` gives the reason and the upstream status of each patch, and the configure lines
of the wasm build. Both compile `__FILE__` relative to `deps/build` (the wasm build all its
paths, `-ffile-prefix-map`), so that PETSc's tracebacks carry no path of the machine which built
them, and `build.sh` does the same for the Rust sources of `voxstrata.wasm`.

## The browser build

`crates/voxstrata-wasm` is voxstrata for `wasm32-wasip1` (its crate documentation lists the
exports, [Contracts](contracts.md#live-api) the arrays). The cells run on the batched kernel of
sbmlsim-core (`kernel/2`, see [Cell models](methods/cells.md#kernel-path)), which the host
compiles from the SBML of the study and links to voxstrata; the engine path needs native code and
is refused. The build reads no files: the inputs are JSON, a scene whose mesh or maps are files
needs its mesh in the inputs. The crates choose by the feature `native` of `cells` and
`simulation` (on by default; off in the browser build) and by `target_os = "wasi"` for Zarr's
files (`maps`, `result.zarr`). MPI is PETSc's MPIUNI there, one process: every MPI call of the
Rust code goes through a function of `crates/petsc-sys/shim.c`, since MPIUNI defines them as
macros.

```bash
scripts/wasm/build.sh                     # target/wasm/voxstrata.wasm and what the tests need
CARGO_TARGET_DIR=target/wasm/host cargo test --manifest-path wasm/host/Cargo.toml
```

`build.sh` builds sbmlsim-core's `compiler.wasm` and `mathlib.wasm` at
`SBMLSIM_CORE_KERNEL_REV` of `deps/versions.env` from a clean checkout of that revision
(`deps/src/sbmlsim-core`) into `deps/install/sbmlsim-js`, compiles the kernel of the SPT model
with that compiler in Node (`scripts/wasm/compile_kernel.mjs`, as a page compiles it), builds the
native `voxstrata` (`deps/install/native-check`, or `NATIVE_DEPS`) and `voxstrata.wasm`, linked by
wasi-sdk's `wasm-ld` against its wasi-libc with an imported memory (`--import-memory`, from
`crates/voxstrata-wasm/build.rs`; `scripts/wasm/memory_section.mjs` records the minimum of the
import in the custom section `voxstrata.memory`), and writes their paths to
`target/wasm/artifacts.env`.

The tests of `wasm/host` run `voxstrata.wasm` in wasmtime as a page runs it: the kernel
instantiated with voxstrata's memory (which the host creates, `env.memory`) and mathlib,
voxstrata's imports `voxstrata_kernel.init`, `voxstrata_kernel.advance` and `voxstrata_kernel.assign`
bound to it. `lobule_matches_native` runs the SPT study of an hour on the lobule
(`testdata/studies/lobules/spt_1h.study.json`) natively and in wasm on the native mesh: the mesh
arrays agree bitwise, the fields within 1e-5 of their maximum and the cell values within
`1e-4 |y| + 1e-8` (measured: about 1e-14 relative; the math functions of mathlib and of the C
library differ in the last bits). `rule_outputs_match_native` does the same for the targets of
assignment rules which read a state (`necrosis_trigger` of the SPT model, its threshold lowered
so that it moves within the hour), evaluated by the kernel's `sbmlsim_kernel_assign`.
`cell_failure_matches_native` makes a cell fail (a pole in the SPT model's import rate): the error
names the same element, centroid and time as the native one. The others check the lobule meshed in
wasm against the mesher's bounds and twice the same, the refusals of the engine path and of a file
scene, and a cap of the memory (an error naming it, the host lives on).
`lobule_3d_runs_in_the_browser_build` (`tests/lobule3d.rs`) runs the tracer of the small 3D
lobule (`lobules3d/small.study.json`) natively and in wasm: on the native mesh, the mesh arrays and
the times bitwise and the fields within 1e-5 of their maximum (measured: bitwise equal); meshed in
wasm (Mmg's `mmg3d` and its level-set mode), the native mesh bit for bit with its quality, and the
same run. `slab_fits_the_browser` meshes the lobule demo's default slab
(`lobules3d/slab_h75.scene.json`) in wasm, 32,035 tetrahedra, and runs the demo's study on it to
its second output time within a memory of 2 GiB (its peak printed, 1804 MiB), so that it runs in a
browser which refuses to grow a memory to the 4 GiB of wasm32 (some phones and tablets);
`tall_slab_fits_the_address_space` does so with the demo's other slab, part A's of 150 um
(`slab.scene.json`, 63,974 tetrahedra), within the 4 GiB of wasm32 (3658 MiB: two fields at about
24 kB per tetrahedron each). `mmg_allows_itself_the_address_space` reads the memory Mmg
allows itself in wasm (`voxstrata_mmg_memory_limit` of `voxstrata-probe.wasm`): all of the address
space, so that the host's cap is the limit which holds. `slab_past_the_cap_names_it` runs the
150 um slab under a cap of 3 GiB, and under 160 MiB, where Mmg's own allocation fails in the
mesher: both errors name the cap and what failed. These three runs of the slabs take up to 3.7 GiB
of wasm memory each and run one at a time (an exclusive lock of `target/tmp/wasm-host-slabs.lock`,
whichever runner and however many runs of the tests), so that the 16 GB of a CI runner hold them.
`mesher_wall_times` (ignored) prints the time of the mesher in wasm.

The JavaScript glue `wasm/js/voxstrata.mjs` implements the live API
([Contracts](contracts.md#live-api)) over the exports of `voxstrata.wasm`: WASI preview 1 over
nothing (no files, stdout and stderr kept for the messages of a trap), the kernel compiled from
the SBML with sbmlsim-core's `compileKernel` and bound late to voxstrata's imports, one instance
per simulation. Its tests:

```bash
scripts/wasm/build.sh                     # also wasm/js/sbmlsim-core/ and the host's dump
npm ci --prefix wasm/js
npm test --prefix wasm/js
npm run typecheck --prefix wasm/js         # tsc of voxstrata.d.ts (TypeScript of the lock)
```

`test/node.test.mjs` runs the SPT study of 30 min on the generated lobule in Node (every mass
balance closes within 1e-8 of its largest term), the same study on the native mesher's `mesh.json`
against the wasmtime host (`target/wasm/host/debug/dump`, `wasm/host/src/bin/dump.rs`): every array
of every output time bitwise equal; the refusals of the engine path and of a file scene, a memory
cap (an `Error` naming it, then the next simulation runs), a trap (the simulation unusable after it,
another untouched) and an error which is not a trap. `slab_meshes_in_node` meshes the lobule demo's
150 um slab in Node with the demo's study under a cap of 4 GiB: 63,974 tetrahedra, its tags, finite
fields and cells at its second output time, and a memory past 2 GiB. The lobule demo, which runs the
browser build in a page, is tested with Studio, in its repository, on the `@voxstrata/wasm` of a
release ([Voxstrata Studio](#voxstrata-studio)).

`wasm/js` is the npm package `@voxstrata/wasm`, which every release publishes at its version: the
glue, `voxstrata.wasm`, sbmlsim-core's `compile.mjs`, `kernel.mjs`, `compiler.wasm` and
`mathlib.wasm` in `sbmlsim-core/`, the inputs of the live runs in `live/` (the slabs
`slab_h75.scene.json` and `slab.scene.json` of `testdata/studies/lobules3d`, the demo's
`demo.study.json` of `testdata/studies/live` and `spt_liver_cell.xml`; and in `live/hcc/` and
`live/hcc/exclusive/` the study, scene, SBML and composition of `testdata/studies/hcc_browser` and
`hcc_browser_exclusive`), and `artifacts.env`, the build
record (the version, the commit, sbmlsim-core's revision and the paths of the three modules relative
to the package). `LICENSE-THIRD-PARTY`, the third-party notice, is generated by
`scripts/licenses/notices.sh` ([Licenses](licenses.md#what-a-release-ships)): the crates of
`voxstrata.wasm` with their licenses and texts by cargo-about, the C libraries and the runtime it
links (the hand entries of `scripts/licenses/hand-entries.toml`) with theirs, the crates of
sbmlsim-core's `compiler.wasm` and `mathlib.wasm` with theirs, the cell model's CC BY-SA 4.0, and
the URL of the release's sources asset of Mmg (`scripts/release/sources.sh`); `GPL-3.0.txt` and
`LGPL-3.0.txt` lie beside it. After the full `scripts/wasm/build.sh`:

```bash
scripts/licenses/notices.sh target/wasm/LICENSE-THIRD-PARTY
scripts/contract/pack-wasm.sh target/packages   # target/packages/voxstrata-wasm-<version>.tgz
VOXSTRATA_WASM_TGZ=target/packages/voxstrata-wasm-<version>.tgz node --test wasm/js/test/packed.test.mjs
```

`notices.sh` fails (exit 1) when a crate's license falls outside the allowed set of `about.toml`,
when a crate has no license text of its own, when a hand entry's version is not that of its pin, and
when the `license` of `wasm/js/package.json` is not exactly the licenses the notice names (`--check`
runs the checks without writing), and when the vendored notices of the Rust standard library are not
those of the toolchain of `rust-toolchain.toml` (after a new toolchain, `scripts/licenses/notices.sh
--vendor-rust-notices` vendors them again). Before cargo-about it runs `cargo fetch --locked` for
every target in each workspace it reads, that of `crates/voxstrata-wasm` and sbmlsim-core's checkout
(whose `compiler.wasm` and `mathlib.wasm` crates are its part 3): cargo-about's `cargo metadata
--frozen` needs the crates of every platform, not only those of the wasm targets, so a cold cache
(CI) is filled first. Offline, `CARGO_NET_OFFLINE=true` (which cargo honours) makes the fetch take
cargo's cache alone, and the check needs no network once that cache holds the crates.
`pack-wasm.sh` stages the package in a temporary directory, refuses a build whose
sbmlsim-core is not of `SBMLSIM_CORE_KERNEL_REV` and a notice which does not name the sources asset
of the package's version, type checks `voxstrata.d.ts`, checks that the package holds every file its
exports name, and refuses a tarball over 20 MB. `packed.test.mjs` (not part of `npm test`) installs
the tarball into a temporary project, imports the package by its name, compiles the cell model with
its `compile.mjs` and runs `live/slab.scene.json` with the demo's study for two steps of 15 s, every
field and cell finite.

The kernel pool (`wasm/js/pool.mjs`, `createKernelPool` of `voxstrata.mjs`, typed in
`voxstrata.d.ts`; [Contracts](contracts.md#live-api)) runs the cells of a split step on Web Workers
of `kernel-worker.mjs` and the simulation's thread together. The points of a call of
`voxstrata_kernel.advance` lie in a `SharedArrayBuffer`, every participant takes chunks of them,
and each worker advances its chunks on a kernel instance of its own. Every point is an independent
integration, so the numbers are bitwise those of one thread for every pool size and chunk. The
pool needs `SharedArrayBuffer` (a cross-origin isolated page) and a thread which may block in
`Atomics.wait` (a worker, or Node's main thread; never a page's thread). The transport stays
serial. `test/pool.test.mjs` runs the pool in Node on worker threads (the adapter
`test/node-worker.mjs`): pools of 1, 2 and 3 workers with chunks of 3 and 17 points bitwise equal
to the run without a pool (`pool_matches_single_thread`), a worker which throws and one which
stalls give an `Error` which names it, calls below `minPoints` stay on the simulation's thread,
a pool serves one simulation at a time, and its buffer grows for a larger simulation.

The tests use at most 4 kernel workers. On a shared machine, cap them and the benchmark as the
scripts cap theirs (`PROC_CPUS`, default `0-9`, at nice 10):

```bash
taskset -c 0-9 nice -n 10 npm test --prefix wasm/js
taskset -c 0-9 nice -n 10 node wasm/js/bench/pool.mjs --workers 1,2,4 --rings 2 --end 1800
```

`wasm/js/bench/pool.mjs` runs the SPT study on the generated lobule (`--rings` 0, 1 or 2) without
a pool and with pools of the given numbers of kernel workers, and prints the wall time, the
speedup and the phases (`summary().phases`); its numbers are in
[the browser on all cores](results/2026-11-browser-multicore.md).

Lint of the browser build's paths (the crates without `native`, for the wasm target):

```bash
. deps/install/wasi/env.sh
CARGO_TARGET_DIR=target/wasm cargo clippy --target wasm32-wasip1 -p simulation -p cells -p maps \
  --no-default-features --lib -- -D warnings
CARGO_TARGET_DIR=target/wasm cargo clippy --target wasm32-wasip1 \
  --manifest-path crates/voxstrata-wasm/Cargo.toml --release -- -D warnings
```

## Voxstrata Studio

The viewer of results, the model builder and the demos in the browser (the lobule demo and the HCC
demo) are a project of their own, Voxstrata Studio,
[matthiaskoenig/voxstrata-studio](https://github.com/matthiaskoenig/voxstrata-studio): one
application in Rust, native and on the web
([matthiaskoenig.github.io/voxstrata-studio](https://matthiaskoenig.github.io/voxstrata-studio/)).
Its development, tests and CI are described there
([its README](https://github.com/matthiaskoenig/voxstrata-studio#readme)). Studio uses this
repository through the crates `contracts` and `lobules` of a release's tag, which its workspace
pins, through the package `@voxstrata/wasm` of the same release
([The packages](contracts.md#the-packages)), and through the commands `voxstrata run`,
`voxstrata mesh` and `voxstrata serve` ([Serving results](serve.md)). Nothing of voxstrata, its
build, its tests or this site needs Studio. The job `canary` of CI tests Studio's `main` against
the contracts and the `voxstrata` of each change before they are released ([CI](#ci)). Studio
replaces voxstrata-viewer, the web viewer in TypeScript, which is retired.

## CI

`.github/workflows/ci.yml` runs on every push to `main` (each to its end) and every pull request (a
newer push to a pull request cancels its running run). Its jobs run side by side, so that a run
takes about as long as its longest chain, some 15 min with `main`'s caches. The job `lint` runs
what needs no build of the workspace: the format, the width of the comments, the rename check, the
check of the CPUs of the tests, actionlint, Ruff, the tests of the Python scripts, the check of the
third-party notice of `@voxstrata/wasm` (cargo-about at its pinned version) and the generated cell
models. The jobs `openmpi` and `mpich` (the reusable workflow `.github/workflows/rust.yml`, so
that the tests of each start as soon as its own build is done) run its jobs `check` and `test`:
`check` builds the workspace on Ubuntu 24.04 with Open MPI and on Ubuntu 22.04 with MPICH, against the `native-check` dependencies, which it caches (the key covers
`deps/versions.env` but for the revision of sbmlsim-core, the build scripts and the patches; saved
right after their build), with the Cargo registry and the dependencies' build artifacts in the
target directory (rust-cache, keyed by the native dependencies): the process hygiene of the
scripts, Clippy, the tests built once into an archive of nextest (`cargo nextest archive`, the
artifact `nextest-<mpi>`), the doctests and the API docs. The job `test` runs the fast tests (the
profile `ci`, [above](#tests)) from that archive on several runners at once, without cargo (the
archive extracted into the checkout, where the job `check` built it, and `target/tmp` made, the
`CARGO_TARGET_TMPDIR` the archive does not hold): on Open MPI the whole profile, the slowest tests
each on a runner of their own (their filters `SLOW_*` in the job) and
the rest in eight parts by the hash of their names (`--partition hash:k/8`); on MPICH, in two
parts, all but the tests of the voxel engine's crates, which use no MPI
(`scripts/tests/voxel_deps.sh` holds `crates/voxel` free of it). The full suite, the heavy quality
sweeps of the mesher (`quality_sweep_heavy_*`: rings 1 to 4, 22 meshes; and the 3D meshes of more
than 10^5 tetrahedra in `tests/volume.rs`; ignored in the debug test run, in a release build) and
ShellCheck run locally, in `scripts/check.sh`. Beside the job `check`, the job `wasm` (the reusable
workflow `.github/workflows/wasm.yml`, so that its cache key hashes that file and not `ci.yml`)
runs the browser build on two Ubuntu 24.04 runners, each building it whole and running half of
its tests: the native dependencies from the cache of the Open MPI leg (built there on a miss),
the wasi dependencies, sbmlsim-core's artifacts and the target directories cached,
`scripts/wasm/build.sh`; on the first the format and Clippy of the browser build's crates and the
tests of 3D lobules of `wasm/host`, on the second the rest of `wasm/host`'s tests, the type check
of `voxstrata.d.ts` and the Node tests of `wasm/js`. The job `contract` (the
reusable workflow `.github/workflows/packages.yml`, which `release.yml` calls too when it builds
the packages itself) builds the release `voxstrata` and the browser build (its own whole `target`
cached, saved by `main`, else the one of the job `wasm`), then `scripts/contract/build.sh`:
`schemas/` current, the golden stores against the schemas, the third-party notice of
`@voxstrata/wasm` (cargo-about at its pinned version), both [packages](contracts.md#the-packages)
packed and tested (the type test, the packed `@voxstrata/wasm` in Node,
`scripts/tests/test_pack_contract.py` and `test_pack_wasm.py` on these
stores), with `VOXSTRATA_REQUIRE_COMMIT=1` (a build without its git commit is refused) and
`VOXSTRATA_REQUIRE_WASM_BUILD=1` (a missing browser build fails instead of skipping
`@voxstrata/wasm` and its tests), and uploads the two tarballs as the artifact `packages` and its
release `voxstrata` as the artifact `voxstrata` (a tar, which keeps the executable bit), kept 30
days on `main`, whose release of a commit publishes them ([Releases](#releases)), and 7 and 1 days
on pull requests; its npm installs read npm's cache first (`--prefer-offline`, the cache of
`setup-node`). After it, on pushes to `main` and runs by hand (`workflow_dispatch`, which build
the head of `main`), and on the pull requests which change what it runs (the job `changes`:
`showcase.yml`, `packages.yml`, `ci.yml`, `.github/actions`, the showcase's scripts and its three
studies, by `git diff` against the base), the job `showcase` (the reusable workflow
`.github/workflows/showcase.yml`) runs the cheap example studies of a release with that
`voxstrata` (no build of its own) and packs their stores with `scripts/release/showcase.sh` as the
artifact `showcase`, kept 30 days on `main`, which a release of the commit publishes; a run passes
only if it passes. Also after `contract`,
the job `canary` tests [Studio](#voxstrata-studio)'s `main` against this change: it checks out
`matthiaskoenig/voxstrata-studio`, puts the crates `contracts` and `lobules` of this change in
place of those of the tag Studio pins (a `[patch]` in the runner's own Cargo configuration, so
that the builds Studio's tests start themselves take it too; no file of Studio changes but its
lock, which cargo writes), and runs the tests of the crates which read voxstrata's formats and
documents and which run voxstrata: `voxstrata-data`, `voxstrata-io`, `voxstrata-doc`,
`voxstrata-pipeline`, `voxstrata-compute` and `voxstrata-devhost` (the stand-ins the tests of
`voxstrata-compute` start), their GPU paths on lavapipe, Mesa's Vulkan in software, without
comparing pictures (`VOXSTRATA_GOLDEN=skip`). `VOXSTRATA_BIN` names the release `voxstrata` of
this change, the artifact `voxstrata` of `contract` (no build of its own), so that the tests of
`voxstrata-compute` which need the real program run with it: a study run, a mesh made, and
`voxstrata serve` with a run started through it. Last, whatever the outcome of those, it reads the
root and the run record of the vessel tree example from Studio's site
(`examples/vessels-ged/result.zarr`) and runs `scripts/examples/check_vessels_store.py` on them,
which refuses a store of another
sbmlsim-core than the one of `Cargo.lock`: a bump of sbmlsim-core then asks for a new store of
`scripts/examples/vessels_ged.sh` on Studio's site. The job is `continue-on-error` and no required
check names it: a failure is a warning that the next release breaks Studio's `main`, or that
the vessel tree example needs a new store, which Studio then follows. It does not run the browser
build of this change in Studio: Studio's web application takes the `@voxstrata/wasm` of a release,
and its checks in a browser (`cargo xtask web-e2e`) need a graphics card. The Cargo caches
(rust-cache of the jobs, and the whole `target` of the jobs `wasm` and `contract` under a key of
their dependencies, toolchain, Cargo configuration and `build.sh`, the prefix, then of their locks
and their workflow) are saved by runs on `main` only, when their key is new; pull requests restore
`main`'s entries and save none of their own, which keeps the repository's 10 GB of caches for
`main`. A new key of a whole `target` restores `main`'s newest entry of the same prefix, so that a
version bump or a dependency update compiles only what changed (from scratch the browser build
takes some 20 min); `scripts/ci/target_size.sh` removes such a `target` when the artifacts which
no longer serve have grown it past 1.5 times the size each job recorded after its first build
without a record of its own (`target/.fresh-bytes-wasm`, `-contract`), so that they do not pile up
from one entry to the next. So the first run after a change of the toolchain, the Cargo
configuration or `build.sh` compiles from scratch until `main` has run with it. The dependency
builds (native, wasi, sbmlsim-core's artifacts) are saved by every run on a miss. After each run on
`main` its job `caches` deletes the superseded entries of `main`: of the native dependencies, the
target directories and the Cargo caches only the newest of each kind stays (a kind is a key without
its hashes), so that old entries do not push the current ones out of
the 10 GB. `.github/workflows/docs.yml` builds these pages (below) on `main` and pull requests.

`scripts/examples/cube_trees.sh <out dir>` makes the five cube vascular trees, examples of
geometry stores for Studio. It reads the sets `Cube_quad_<n>` (n of 10, 100, 1000, 10000 and 100000) of the lab's
Julia tree generator from `$CUBE_TREES` (default `/data/koeniglab/vascular_trees/julia`, read
only), imports each as a `geometry/1` store with `voxstrata import`, checks it with
`scripts/examples/check_cube_tree.py` and packs it. The outputs in `<out dir>` are the models
`models/cube_quad_<n>.model.json`, the stores `cube-quad-<n>/geometry.zarr` (which `voxstrata
serve <out dir>` lists), one `cube-quad-<n>-<short sha>.geometry.zarr.tar` each (the same bytes
for the same store) and `cube-trees-<short sha>.notes.md`. It refuses a dirty working tree.
A maintainer makes the release (`example-cube-trees-<short sha>`, with the command the script
prints); the script publishes nothing, and prints the url and sha256 of each store for a site
which pins them.

Before a pull request is merged, check on its CI run that `fixture_mesh_is_stable`
(`crates/mesher/tests/mesher.rs`) and its 3D twin `straight_lobule_is_a_prism`
(`crates/mesher/tests/volume.rs`, its tests `mmg` and `stuffing`) passed on both legs (the jobs
`openmpi` and `mpich`): they compare the hash of the mesher's mesh of a fixture with the stored `FIXTURE_HASH`
(triangles, our own refinement and improvement), `FIXTURE_HASH_3D` (tetrahedra, Mmg's mmg3d and
mmg3dls) and `FIXTURE_HASH_3D_STUFFING` (tetrahedra, our isosurface stuffing, plain Rust like the
2D mesher, so the same on every target). The 2D hash depends
on neither the PETSc nor the Mmg build, nor on the platform's libm: the 2D mesher and the 2D
lobules' geometry use correctly rounded arithmetic and take their few sines, cosines and arc
tangents from the `libm` crate, so the browser build meshes alike (`wasm_meshes_2d_as_native` of
`wasm/host/tests/agreement.rs`; the jitter of the veins, shared with 3D, still takes the
platform's sine and cosine). The 3D hash depends on the Mmg build and the C compiler and libm
it runs with, so a green leg means the 3D meshes of that image are bit for bit the stored ones.
Both legs run them in the test step; whether the images agree with each other and with a local
build is known only from that run.

## Releases

voxstrata has one version: `[workspace.package] version` of `Cargo.toml`, which every crate of
`crates/` inherits (`version.workspace = true`), and which the browser build
(`crates/voxstrata-wasm`), its host (`wasm/host`) and the npm packages (`wasm/js`,
`crates/contracts/npm`) hold too. A release is the tag `vX.Y.Z` of that version, a prerelease
`vX.Y.Z-rc.N`; the npm packages go out under the dist-tag `next` for a prerelease and `latest`
for a release (npm's `latest` also points at the first prerelease until the first release, see
the first publish below). The first prerelease is `v0.2.0-rc.1`. A format version change is
breaking: it bumps the minor while voxstrata is 0.x.

- `python3 scripts/release/versions.py check <tag>` exits 0 if the tag is `v` plus the version of
  every one of those files and of the two npm locks (their `version` and `packages[""].version`),
  and every crate inherits it; otherwise 1, naming each file which disagrees. The release
  workflow runs it on its tag first.
- `python3 scripts/release/versions.py set <version>` writes a version into all of them but the
  npm locks, which npm writes (only `X.Y.Z` or `X.Y.Z-rc.N`); `versions.py version` prints the
  workspace's version, `versions.py npm-tag <version>` its npm dist-tag.
- `scripts/release/cut.sh <version>` cuts a release, on a clean `main` equal to `origin/main`
  (it refuses anything else with exit 2, as it refuses a version the files hold already or whose
  tag exists): the versions, the three Cargo locks (`cargo update --workspace`) and the npm locks
  (`npm install --package-lock-only --ignore-scripts`), the commit `release: v<version>`, which it
  pushes to `main`. Then it waits for the CI run of that commit (`scripts/release/ci_run.py`
  through `gh`, polling every 30 s, up to 2 h) and, once it has passed with the artifacts the
  release publishes, makes the annotated tag `v<version>` and pushes it, which starts the release
  workflow. So it pushes, and needs `gh` logged in besides cargo and npm. A failure before the
  push, a Ctrl-C or a SIGTERM there, resets `main` to where it was (exit 1, 130 or 143). After the
  push nothing is undone: a failed CI run stops it with the failed jobs and exit 1, `main` with
  the release commit and no tag.
- `scripts/release/cut.sh --tag <version>` does only the wait and the tag, on `main` as it is
  (clean, equal to `origin/main`, its files at the version, the tag on neither side): after a
  wait cut short (a Ctrl-C, the 2 h), after a flake rerun on GitHub, or after a fix pushed to
  `main` on top of the release commit, which keeps its version.
- `python3 scripts/release/ci_run.py wait <commit>` looks at the runs of `ci.yml` on `main` at a
  commit, by a push or by hand, of which the newest decides: it waits while that one is going (up
  to `--timeout`, then exit 4); when it failed it exits 1, naming the failed jobs, also when an
  older run of the commit succeeded; when it succeeded with the artifacts of `--artifacts`, none
  expired, it prints its id (exit 0); without them, or without any run, it exits 3. It exits 5
  when it cannot reach the GitHub API. `ci_run.py artifacts <run id>` checks a run's artifacts
  alone (exit 0 or 3). `python3 scripts/release/assets.py check <version> <commit> <dir>` checks
  the packages and the showcase against the version and the commit (below).

The release publishes what CI built and tested for exactly the tagged commit: the job `contract`
of `ci.yml` makes both packages on every push to `main` (the artifact `packages`) and its job
`showcase` the showcase (the artifact `showcase`), both kept 30 days. So the release workflow,
`.github/workflows/release.yml`, builds nothing on the tag and takes some 2 min. It runs:

1. `versions`: `versions.py check` of the tag (with the versions of the two npm locks);
2. `ci`, beside it: the CI run of the tag's commit (`ci_run.py wait`, through the workflow's token
   with `actions: read`), whose artifacts `packages` and `showcase` it takes. The newest run of the
   commit decides: still going, it is waited for, up to 60 min, polling every 30 s; failed, it
   fails the release, which never publishes a commit CI rejected; a run going on past the 60 min
   fails it too (rerun it later);
3. `sources`: `scripts/release/sources.sh <version>`, `voxstrata-sources-<version>.tar`: Mmg's
   source at its pinned version with the patches, the wasi build scripts with their pins, a README
   on building `voxstrata.wasm` with a changed Mmg, and the GPL-3.0 and LGPL-3.0 texts; the notice
   in `@voxstrata/wasm` names its URL;
4. `release`: the packages and the showcase of the CI run, downloaded from it, and the sources,
   checked by `assets.py check`: each package's `package.json` at the version, the golden stores
   of `@voxstrata/contract` (`golden/manifest.json`) and the build record of `@voxstrata/wasm`
   (`artifacts.env`) naming the version and the tag's commit (as `VOXSTRATA_REQUIRE_COMMIT=1`
   wrote them in CI), and the showcase's `manifest.json` naming both too; then
   `voxstrata-contract-<version>.tgz`, `voxstrata-wasm-<version>.tgz`,
   `voxstrata-showcase-<version>.tar` and `voxstrata-sources-<version>.tar`, exactly these four,
   each with its `.sha256`, on the GitHub release of the tag, a prerelease for `-rc.N`, with
   release notes GitHub generates from the changes since the last release, once every job above
   passed;
5. `npm`: both packages published with provenance under the dist-tag of `versions.py npm-tag`, by
   npm's trusted publishing (OIDC, `id-token: write`, npm 11.5.1 or newer; no token in the
   secrets). The tarballs are those of the GitHub release, checked against its `.sha256` files. A
   version npm has already is skipped with a notice, so a rerun publishes what is left.

The packages and the showcase are those of `ci.yml`'s jobs `contract` and `showcase`:
[CI](#ci) has what they build and test; the showcase holds the cheap example studies, whose
stores Studio's site serves (the 2D lobule, the 3D lobule on 2 processes, the voxel engine's
bile study at 1000 um over 600 s of `scripts/examples/voxel_example_study.py`), each store
(`result.zarr`) as `<name>.result.zarr.tar` in `voxstrata-showcase-<version>.tar`
(`scripts/release/showcase.sh`), beside a `manifest.json` naming the version, the commit and per
store its file, study, format, size and sha256, and the license files `LICENSE` (MIT, the
manifest) and `LICENSE-DATA` (the stores' CC BY-SA 4.0 with the models' attribution).

**The fallback.** When the newest CI run of the tag's commit succeeded without both artifacts
(they expired after 30 days), or CI did not run on it (such as a commit pushed with its tag by
hand), the job
`ci` says so in the step summary and the release builds them itself as CI does: the jobs
`packages` (`packages.yml`, as the job `contract`) and `showcase` (`showcase.yml`, with the
`voxstrata` of `packages`), and `notices` (`scripts/licenses/notices.sh --check`, the
third-party notice of `@voxstrata/wasm`, which the job `lint` of a CI run has checked). That
takes some 25 min. A run of `ci.yml` by hand on `main` (Actions, ci, "Run workflow", or
`gh workflow run ci.yml --ref main`) makes the artifacts of `main`'s head again instead.

**Timing.** `cut.sh` waits for the CI run of the release commit, as long as any run on `main`:
a version bump changes the locks, and the whole `target` directories of the jobs `wasm` and
`contract` start from `main`'s newest entry and compile the crates of the workspace again, not
everything (the run of `v0.2.0`'s commit compiled them from scratch and took 38 min). The release
run after the tag takes some 2 min, the job `npm` included; before, it built everything again
and took 20 min for `v0.2.0`.

**A dry run.** Run the workflow by hand (Actions, release, "Run workflow" on `main`, or
`gh workflow run release.yml --ref main`) before cutting a release whose jobs have not run yet: it
runs every job up to the checks of `release` on the workspace's version at the head of `main`
(`versions.py version`, with `v` before it as the tag), with the artifacts of that commit's CI run
(or the fallback), uploads the assets as the artifact `assets`, and skips the GitHub release and
`npm`, which run only for a pushed tag. A green dry run means the lookup of the CI run, the checks
of the assets, the sources asset and the checksums work on a runner before a tag is spent on them.

**The first publish of a package.** Trusted publishing is set on a package which exists, so each
package's first publish is by hand, by the owner of the npm organization `voxstrata`, from the
tarballs of the GitHub release of the first prerelease `v0.2.0-rc.1`, under the dist-tag `next`
as the workflow would:

```bash
npm publish ./voxstrata-contract-0.2.0-rc.1.tgz --tag next --access public
npm publish ./voxstrata-wasm-0.2.0-rc.1.tgz --tag next --access public
```

Then each package's trusted publisher on npmjs.com names the repository `matthiaskoenig/voxstrata`
and the workflow `release.yml`. Until then the job `npm` fails with that hint, while the GitHub
release is up already; a rerun of the job after the setup skips what was published by hand.

npm points `latest` at a package's first version even when it is published under `next`: a
package always has a `latest`. So `0.2.0-rc.1` is `latest` of both packages until the first
release, `v0.2.0`, moves it there; later prereleases (`0.2.0-rc.2`, ...) go to `next` alone and
leave `latest` at `0.2.0-rc.1`. Until then `npm install @voxstrata/contract` without a version
installs `0.2.0-rc.1`; readers pin an exact version anyway
([Consuming them](contracts.md#the-packages)). After the first publish, check what each dist-tag
points to:

```bash
npm dist-tag ls @voxstrata/contract
npm dist-tag ls @voxstrata/wasm
```

**When a release run fails.**

- A flake (a runner, the network, npm's registry): rerun it from the run's page with "Re-run
  failed jobs", which reruns the failed jobs and those after them on the same tag, with the CI
  run the job `ci` found. That works while the artifacts last: the CI run's 30 days and the
  sources' 7 (the job `release` checks the CI run's first and says when they expired). After that
  use "Re-run all jobs": the job `ci` then finds the artifacts expired and the run builds them
  itself (the fallback), and makes the sources again. The job `npm` takes the tarballs from the
  GitHub release, so it can be rerun at any time once the release is up.
- A failed CI run of the tag's commit: `cut.sh` does not tag such a commit, so it comes from a tag
  pushed by hand; delete nothing, fix forward as below.
- A real bug: never move or delete a pushed tag, and never put other bytes under a version which
  is out (npm refuses a version twice anyway). Fix it on `main` and fix forward: cut the next
  prerelease (`-rc.N+1`) or, after a failed final release `vX.Y.Z`, the patch release
  `vX.Y.(Z+1)`. `cut.sh` refuses to cut a version again: the files hold it and its tag is on
  origin. A GitHub release left half done by a failed run can stay as it is, or the owner deletes
  the release (never the tag) by hand. A version whose CI run failed before its tag is not out:
  fix it on `main` and tag it with `cut.sh --tag <version>`.

**Who cuts what.** The maintainer cuts the `-rc.N` prereleases and the releases once CI is green
and the change is reviewed, with `cut.sh`, which pushes the release commit to `main` and, once CI
has passed on it, the tag; nobody pushes a release tag by hand. The owner confirms two kinds of
release before they are cut: the first final release, `v0.2.0`, which puts the packages on `latest`
for good; and any
release which removes or renames a published package or release asset, such as `v0.1.0` of
voxstrata-viewer (the web viewer, retired since), its first release from its own repository, whose
lobule bundle took the place of the one on voxstrata's `v0.1.1`. The releases before the rename (`v0.1.0`, `v0.1.1` and the `example-*` prereleases)
stay as they are and are not maintained.

## Benchmarks and end-to-end runs

These need the slides, which are not in the repository, and run on the optimized build
(`native-opt`, `cargo build --release`).

- `scripts/e2e/m2_real_slide.sh`: the chain from a slide pair through slideviz to the four
  perfusion studies of milestone 2 and their analysis and figures
  ([results](results/2026-11-m2-real-slide.md#reproduce)).
- `scripts/bench/transport.sh`: the transport of the milestone 2 baseline (or of any study,
  `STUDY`) on each process count of `NPS` (1 and 4 by default, at most 4) with `-log_view`,
  seconds per step and the phases of `summary.json`, the KSPSetUp events, per field the builds of
  the multigrid by reason, the eigenvalue estimates of the smoothers and the iterations, and with
  cells the work of the solver per pass of the driven coupling
  ([performance](results/2026-11-m3-performance.md), [parallel](results/2026-11-parallel.md)).
- `scripts/bench/coupled.sh`: the batched SPT studies of cells and fields, shortened, with
  `-log_view`, the Krylov iterations per solve, the phases and the load of the machine; its
  default case, one coarse lobule for 1 h, runs in seconds and needs no slide
  ([performance](results/2026-11-m4-performance.md)). It starts every simulation through
  `run_sim` of `scripts/lib/proc.sh`: a wall-clock limit, CPUs 0-9 at nice 10, and no process
  left behind when the script ends, however it ends.
- `scripts/bench/split_step.sh`: the three regime examples of SPT on one lobule at several split
  steps and budgets of passes of the driven coupling against a reference at 5 s, on the lobule's
  mesh (1 h) and a coarser mesh (4 h, with necrosis), through the example `driven_run` (the
  limits of the passes set), compared by `scripts/bench/split_step.py` (uptake, necrotic share
  and Dice, output states, passes, fallbacks, minima, cost, the extraction of the lobule and the
  penetration length); about 2 h, no slide needed
  ([driven coupling](results/2026-11-driven-coupling.md)).
- `scripts/bench/bitwise_vs.sh <rev>`: the check of a change which is not to change the
  numbers: this tree against the commit `<rev>` (built in a worktree of its own under
  `target/bitwise/`), a lobule and a ring1 run of 2 min on one process and one thread each,
  their `result.zarr` compared byte for byte and their `summary.json` without the wall times and
  the threads; it exits 1 if anything differs. No slide needed. With `RTOL` set (for example
  `RTOL=1e-12`), a part which differs is compared again within that relative tolerance by the
  example `compare_runs` of `voxstrata` (`cargo run --release -p voxstrata --example compare_runs
  -- <run_a> <run_b> --rtol <r>`, also on its own): each number of `summary.json` relative to the
  largest magnitude in the element of the outermost array on its path (the whole of
  `fields.S.mass_balance[2]`, so that the noise of a flux which is zero up to rounding counts
  against the largest term of its balance) or, in no array, in the subtree of its top-level key,
  each array of `result.zarr` relative to its largest magnitude, integers, the structure and the
  mesh exactly; it prints `within RTOL (largest <x>)` or the deviations, and fails above `RTOL`
  (and on a part it cannot read, as an error). The yardstick of a change which may
  move 2D values by rounding only.
- The example `cpu_step_timing` of `voxel` (`cargo build --release -p voxel --example
  cpu_step_timing`): the step of the voxel transport on the CPU (the whole grid), the mean of
  `--steps` steps after `--warm`, and a hash of the state that tells whether two builds step the
  same bits. To compare a change of the sweep (`transport/sweep.rs`, `transport/plan.rs`, the
  wells) with its base, build the example once per tree, uninstrumented and each in its own
  target dir. Then run the builds alternately on a quiet machine, the order reversed every other
  round, for at least 5 rounds, and compare the medians. Use 4 idle cores of one NUMA node of
  hu-gpu under `nice -n 10 taskset`, for example set 10 beads and trees at `--voxel-um 400` on 4
  threads; the runs of a build spread by about 1 ms there. A loaded workstation gives outliers of
  several times the step. No slide needed.
- `scripts/bench/scaling.sh`: the scaling study, a study on every combination of processes
  (`--ranks`) and threads per process (`--threads`) within `--max-cores`, each run repeated
  (`--repeats`, the least stepping time counts) and each process bound to CPUs of its own; it
  writes `scaling.csv` (every run: the phases, the stepping time, the whole run, the load, the
  CPUs of each process and the counters of `summary.json` and `-log_view`) and `scaling.md`
  (the speedup and parallel efficiency of the stepping time, and whether the results have the
  bits of the fewest threads), and refuses the combinations over the cores
  ([parallel](results/2026-11-parallel.md#the-stand-in-acceptance)).
  `scripts/bench/test_scaling.sh` checks it on stand-ins (`scripts/check.sh` runs it). No slide
  needed.

All of these scripts source `scripts/lib/proc.sh` and start every `voxstrata` and `mpiexec` run
through its `run_sim <limit> <cmd...>`: a wall-clock limit (`LIMIT`), the CPUs `PROC_CPUS` (default
`0-9`, so at most 10 CPUs) at nice 10, and at most 4 MPI processes by default. The script runs in
a session of its own and takes down every process it started when it ends, however it ends:
normally, by an error, by TERM, INT or HUP, or by KILL of the script or of the shell which started
it; it needs no exec bit (`bash script.sh` works as well). `scripts/tests/proc_kill.sh` checks
this with a dummy script (no voxstrata needed, a few seconds): it stops the script in each of
these ways, and its wrapper also while the script is still starting, checks that no process of
it remains within 15 s, and checks the exit status of a normal run, a failing command and a
time-limit hit, and of a run started by `bash` without the exec bit. CI runs it. The scaling study
takes its CPUs from `--cpus` (default: those it may run on) in place of `PROC_CPUS`, and its
processes from `--ranks`.

### The scaling study on a large machine

The targets of the design's Goal 6 are for a machine of 32 cores or more: ring1 and rings 2
reach a parallel efficiency of at least 50 % in stepping time at 32 cores, and processes x
threads is no slower than processes alone at the same cores. One command per study, from the
repository root, on the optimized build (`scripts/deps/build-native.sh opt`; the script builds
`voxstrata` itself unless `VOXSTRATA` names one):

```bash
L=testdata/studies/lobules
mkdir -p scaling
# rings 2: the 19 lobules of two rings, with the cells and the split step of ring1.
jq '.mesh.rings = 2' $L/ring1.scene.json >scaling/rings2.scene.json
jq --arg scene "$PWD/scaling/rings2.scene.json" \
    --arg model "$PWD/testdata/models/spt_liver_cell.xml" \
    '.scene = $scene | .cells.model = $model' $L/ring1_spt_batched.study.json \
    >scaling/rings2_spt_batched.study.json
for study in $L/spt_intermediate.study.json $L/ring1_spt_batched.study.json \
    scaling/rings2_spt_batched.study.json; do
  scripts/bench/scaling.sh --study "$study" --end 600 --ranks 1,2,4,8,16,32 \
      --threads 1,2,4,8,16,32 --max-cores 32 --out "scaling/$(basename "$study" .study.json)"
done
```

Add `--mpi mpich` for MPICH, and `--cpus <list>` to keep the study to some CPUs. Each process
binds itself by its rank to cores of its own (`taskset`, with `mpiexec --bind-to none`), within
one NUMA node where they fit (the nodes filled in turn): one hardware thread of each of its cores
while ranks x threads fits the cores of `--cpus`, so no two threads of the run share a core, else
an equal share of the cores with the hyperthreads last. A run which fails (out of memory, over
`--limit`) is recorded as failed, the study goes on, and the script ends with status 1. The 21
combinations within 32 cores, 3 runs each, take a few hours per study.
`scaling/<study>/scaling.md` is the table for the
[results](results/2026-11-parallel.md#the-large-machine); `scaling.csv` has every run.

## Contributing

Work happens on branches and reaches `main` through pull requests, which CI must pass;
`scripts/check.sh --fast` passes after each change and `scripts/check.sh` before every pull
request. The commit
messages follow the conventional style of the history (`feat(pde): ...`, `fix(mesh): ...`,
`perf: ...`, `docs: ...`, `test: ...`). Every commit keeps `cargo fmt --check`, Clippy and the
tests clean.

- No model-specific or tissue-specific code in the crates: tags, maps, fields and models are data
  of the contracts. Liver names belong in the scenes, studies, test data and these pages.
- C code (the QFunctions, the dependencies, the generated cell models) is compiled with
  `-ffp-contract=off -fno-fast-math`, so that the numbers are the same on every target.
- A milestone starts with a design in `docs/superpowers/specs/` and a plan in
  `docs/superpowers/plans/`, and ends with its results in `docs/results/`.

## Documentation

These pages are built with [Zensical](https://zensical.org/) from `docs/` and `zensical.toml`
into the gitignored `site/`; the strict build, as the job docs of CI runs it, is a step of
`scripts/check.sh` (a link to a page outside the site, such as `docs/superpowers`, fails it):

```bash
uvx --from zensical==0.1.3 zensical build --clean --strict
uvx --from zensical==0.1.3 zensical serve      # a preview on http://localhost:8000
```

The workflow `docs` builds them on every pull request and every push to `main`, and publishes
them from `main` to [GitHub Pages](https://matthiaskoenig.github.io/voxstrata/).

A new results document goes into `docs/results/` with its figures in a folder of the same name,
gets an entry in its group of the "Results" tab of the `nav` in `zensical.toml` (Applications,
Milestones, 3D lobules or Performance) and an entry in the same group of `docs/results/index.md`.
The other tabs hold what voxstrata does today; a page of results belongs to none of them.

Diagrams are ```` ```mermaid ```` fences (`pymdownx.superfences`, drawn by the theme's Mermaid in
the colours of `docs/stylesheets/extra.css`) for workflows, inline SVG (`.sim-diagram`, the
figures of `docs/methods/voxel/*.svg`) for drawn figures, and the HTML of
`docs/architecture.md` (`.vx-stack`, `.vx-stores`) for layers. Icons in the text are the theme's
(`:lucide-play:`, `pymdownx.emoji`).

The overview's picture, `docs/assets/overview/voxel-example.webp`, is a screenshot of Voxstrata
Studio on the voxel example of its site, the view of the link the picture leads to, in the light
theme: the native application's window of 1400 x 820 points at two pixels a point
(`voxstrata-studio '<the link's query>&theme=light' --screenshot <png> --size 1400x820`, the
store that of the release's showcase, the PNG converted to WebP). This site links to Studio and
does not embed it: nothing of this site needs Studio. The pages which moved to Studio are
redirects (`overrides/redirect.html`, [Moved pages](redirects.md)).
