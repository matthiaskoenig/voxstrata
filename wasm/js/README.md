# @voxstrata/wasm

The live browser API of [voxstrata](https://github.com/matthiaskoenig/voxstrata): the simulator
built for WebAssembly (`voxstrata.wasm`), its JavaScript glue, the batched kernel of
[sbmlsim-core](https://github.com/matthiaskoenig/sbmlsim-core) for the cell models, and the inputs
of the live runs. Plain ECMAScript without dependencies and without APIs of Node: it runs in
browsers, in workers and in Node (>= 22).

Every voxstrata release publishes this package at its own version: `@voxstrata/wasm@0.2.0` is
the browser build of voxstrata v0.2.0, and `live/` holds the inputs that build reads. Pin it
exactly:

```bash
npm install --save-exact @voxstrata/wasm
```

## Contents

| Import | What |
|---|---|
| `@voxstrata/wasm` | `createSimulation`, `createKernelPool` and `lobuleScene` (`voxstrata.mjs`, typed by `voxstrata.d.ts`) |
| `@voxstrata/wasm/voxstrata.wasm` | the simulator, a WASI preview 1 reactor which imports its memory (up to 4 GiB) |
| `@voxstrata/wasm/pool.mjs`, `@voxstrata/wasm/kernel-worker.mjs` | the kernel pool and its worker, which integrate the cells on several cores (the page must be cross-origin isolated) |
| `@voxstrata/wasm/sbmlsim-core/compile.mjs`, `.../kernel.mjs` | sbmlsim-core's compiler of a cell model's kernel (`kernel/2`) and its instantiation |
| `@voxstrata/wasm/sbmlsim-core/compiler.wasm`, `.../mathlib.wasm` | the modules they take |
| `@voxstrata/wasm/live/slab_h75.scene.json`, `.../slab.scene.json` | the 3D slabs of the live demo, one lobule 75 um and 150 um high (`scene/1`) |
| `@voxstrata/wasm/live/demo.study.json` | the live demo's study (`study/1`) without its end and output times: S and P with perfusion and the SPT cells |
| `@voxstrata/wasm/live/spt_liver_cell.xml` | the cell model of the study (SBML) |
| `@voxstrata/wasm/artifacts.env` | the build record: the voxstrata version and commit, sbmlsim-core's revision, and the paths of the three modules relative to the package |

## A run

In Node:

```js
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { createSimulation } from '@voxstrata/wasm';
import scene from '@voxstrata/wasm/live/slab_h75.scene.json' with { type: 'json' };
import demo from '@voxstrata/wasm/live/demo.study.json' with { type: 'json' };

// The demo's study has no end and output times of its own: here 5 min, an output every minute.
const study = { ...demo, time: { ...demo.time, end: 300, outputs: [0, 60, 120, 180, 240, 300] } };
const file = (name) => fileURLToPath(import.meta.resolve(`@voxstrata/wasm/${name}`));
const sim = await createSimulation({
  voxstrata: await readFile(file('voxstrata.wasm')),
  compiler: await readFile(file('sbmlsim-core/compiler.wasm')),
  mathlib: await readFile(file('sbmlsim-core/mathlib.wasm')),
  sbml: await readFile(file('live/spt_liver_cell.xml'), 'utf8'),
  scene,
  study,
});
for (let index = sim.step(); index !== null; index = sim.step()) {
  console.log(sim.time, sim.field('S'));
}
sim.free();
```

In a page, the same files come from where the bundle serves them (`createSimulation` takes their
bytes or compiled `WebAssembly.Module`s). The
[contracts documentation](https://github.com/matthiaskoenig/voxstrata/blob/main/docs/contracts.md)
describes the live API, `scene/1` and `study/1`.

## License

MIT (`LICENSE`), except for the libraries linked into the WebAssembly modules (PETSc, libCEED,
Mmg, f2cblaslapack, wasi-libc, compiler-rt, the Rust standard library and the Rust crates of
`voxstrata.wasm`, `compiler.wasm` and `mathlib.wasm`, among them some under Apache-2.0 and Zlib,
and Mmg under LGPL-3.0-or-later) and the cell model
`live/spt_liver_cell.xml` (CC BY-SA 4.0): `LICENSE-THIRD-PARTY` names each with its license and
its texts, `GPL-3.0.txt` and `LGPL-3.0.txt` are Mmg's license. The release's
`voxstrata-sources-<version>.tar`, whose URL the notice gives, holds Mmg's source with the patches
and the build scripts, to build `voxstrata.wasm` again with a changed Mmg.
