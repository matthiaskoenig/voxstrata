<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/brand/voxstrata/logo-dark.svg">
    <img alt="voxstrata" src="docs/assets/brand/voxstrata/logo.svg" width="357" height="96">
  </picture>
</h1>

[![ci](https://github.com/matthiaskoenig/voxstrata/actions/workflows/ci.yml/badge.svg)](https://github.com/matthiaskoenig/voxstrata/actions/workflows/ci.yml)
[![docs](https://github.com/matthiaskoenig/voxstrata/actions/workflows/docs.yml/badge.svg)](https://matthiaskoenig.github.io/voxstrata/)
[![release](https://img.shields.io/github/v/release/matthiaskoenig/voxstrata?include_prereleases&sort=semver&filter=v*&label=release)](https://github.com/matthiaskoenig/voxstrata/releases)
[![npm](https://img.shields.io/npm/v/@voxstrata/wasm?label=npm%20%40voxstrata%2Fwasm)](https://www.npmjs.com/package/@voxstrata/wasm)
[![license](https://img.shields.io/github/license/matthiaskoenig/voxstrata)](LICENSE)

voxstrata simulates spatial PDE-ODE systems on tissue: the perfusion of the blood, the transport
of substances and an SBML cell model in every element or voxel, on real tissue geometry from
whole-slide images and on whole vascular trees. It is written in Rust, with finite elements on
[PETSc](https://petsc.org) and [libCEED](https://libceed.org) (triangles in 2D, tetrahedra in 3D,
MPI and threads) and a voxel engine for whole vessel trees on the CPU and on NVIDIA GPUs. The
finite elements also run in the browser in WebAssembly. Each run writes its results as a Zarr
store.

**Documentation: <https://matthiaskoenig.github.io/voxstrata/>**

## Quick start

```bash
git clone https://github.com/matthiaskoenig/voxstrata && cd voxstrata
scripts/deps/build-native.sh opt && . deps/install/native-opt/env.sh
cargo build --release
target/release/voxstrata run testdata/studies/lobule_toy/study.json --out runs/toy
```

The requirements (Rust, MPI, wasi-sdk), the build modes and the tests are described in
[Installation](https://matthiaskoenig.github.io/voxstrata/installation/) and
[Development](https://matthiaskoenig.github.io/voxstrata/development/), the command line and its
outputs in [Running a study](https://matthiaskoenig.github.io/voxstrata/usage/).

## Watching runs

[Voxstrata Studio](https://github.com/matthiaskoenig/voxstrata-studio) draws the stores, also while
a run writes them. It is a project of its own, a native and a web application, the viewer and the
model builder of voxstrata; the web application, with the demos which run in the browser, is at
<https://matthiaskoenig.github.io/voxstrata-studio/> (WebGPU). `voxstrata serve` serves the stores
under a directory to it, and can start and stop runs from it:

```bash
target/release/voxstrata serve runs/ --cors https://matthiaskoenig.github.io
# listening on 127.0.0.1:8787
# studio: https://matthiaskoenig.github.io/voxstrata-studio/?server=http://127.0.0.1:8787/#token=3f9c...
```

Open the second address in a browser with WebGPU: it lists the stores, and each opens in
Studio and shows every output time soon after it is written
([Serving results](https://matthiaskoenig.github.io/voxstrata/serve/)).

## The packages

Every release publishes the contracts and the browser build to npm, for readers outside this
repository such as Studio: `@voxstrata/contract` (the JSON schemas, their TypeScript types, the
format constants and golden stores written by the release) and `@voxstrata/wasm` (the browser
build and its API for live runs)
([The packages](https://matthiaskoenig.github.io/voxstrata/contracts/#the-packages)).

## License

voxstrata is licensed under the [MIT License](LICENSE). The native libraries linked into it and
the third-party code its packages ship keep their own licenses, listed on
[Licenses](https://matthiaskoenig.github.io/voxstrata/licenses/).

## Funding

Matthias König is supported by the German Research Foundation (DFG) within the Research Unit
Programme FOR 5151 "QuaLiPerF (Quantifying Liver Perfusion-Function Relationship in Complex
Resection - A Systems Medicine Approach)" by grant number 436883643 and by grant number 465194077
(Priority Programme SPP 2311, Subproject SimLivA).

Matthias König was supported by the Federal Ministry of Education and Research (BMBF, Germany)
within the research network Systems Medicine of the Liver (LiSyM, grant number 031L0054).
Matthias König has received funding from the EOSCsecretariat.eu which has received funding from
the European Union's Horizon Programme call H2020-INFRAEOSC-05-2018-2019, grant Agreement number
831644.

Copyright (c) 2026 Matthias König, [livermetabolism.com](https://livermetabolism.com)
