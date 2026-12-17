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
finite elements also run in the browser in WebAssembly, and a WebGPU viewer streams the results of
any size from their Zarr stores.

**Documentation: <https://matthiaskoenig.github.io/voxstrata/>**, with a live example on its
first page, the [interactive demo](https://matthiaskoenig.github.io/voxstrata/demo/) and the
[viewer](https://matthiaskoenig.github.io/voxstrata/viewer/).

## Quick start

```bash
git clone https://github.com/matthiaskoenig/voxstrata && cd voxstrata
scripts/deps/build-native.sh opt && . deps/install/native-opt/env.sh
cargo build --release
target/release/voxstrata run testdata/studies/lobule_toy/study.json --out out
```

The requirements (Rust, MPI, wasi-sdk), the build modes and the tests are described in
[Installation](https://matthiaskoenig.github.io/voxstrata/installation/) and
[Development](https://matthiaskoenig.github.io/voxstrata/development/), the command line and its
outputs in [Running a study](https://matthiaskoenig.github.io/voxstrata/usage/).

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
