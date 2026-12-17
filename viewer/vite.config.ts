import vue from '@vitejs/plugin-vue'
import { searchForWorkspaceRoot } from 'vite'
import { defineConfig } from 'vitest/config'

// Every component is compiled as a custom element's (`features.customElement`): the viewer lives
// in the shadow root of `<voxstrata-viewer>` (src/element.ts), into which Vue puts the styles of
// all of them.
//
// The build (`npm run build`) is the module of the viewer's pages, `src/main.ts`, as
// `dist/voxstrata-viewer.js`, and the element alone, `src/embed.ts`, as
// `dist/voxstrata-viewer-element.js` (the landing page of the docs embeds it): stable names, which
// the pages of the docs load (the chunks they import carry a hash), with the styles inside;
// scripts/wasm/bundle.sh places it beside the live page. The viewer opens the stores of the finite
// elements and of the voxel engine alike. Its URLs are relative to the module (`base: './'`),
// wherever a page loads it from. The largest chunks are the codecs of numcodecs with their
// WebAssembly (zstd, blosc), which load only when a store or slide needs them. The CSS stays as
// written for the browsers with WebGPU (`cssTarget`): for older targets the minifier would rewrite
// `light-dark()` into variables which only a `color-scheme` of the same stylesheet sets, and the
// shadow root's tokens would be lost.
//
// The live demo's study is testdata/studies/live/demo.study.json of the repository, which
// @voxstrata/wasm ships in live/ too (scripts/contract/pack-wasm.sh): the dev server serves that
// directory beside its own root (`server.fs.allow`).
//
// The dev server's page (index.html) takes the viewer's icons from the identity's set
// of the docs, docs/assets/brand/voxstrata-viewer, served at the root (`publicDir`); the build
// leaves them out (`copyPublicDir: false`): the pages of the docs link the site's copy.
//
// The benchmark of the 3D renderers (bench/, with vtk.js, a devDependency) is served by the dev
// server only: the build has the inputs below and never reaches it (bench/README.md).
//
// The tests run in Node against stores served over HTTP by the test itself (scripts/serve.ts),
// so that the source reads them as the viewer does. At most two workers: the local runs share the
// machine with the simulations (docs/development.md). The test files share their workers
// (`isolate: false`): none of them mocks, stubs or changes the state of a module.
export default defineConfig({
  plugins: [vue({ features: { customElement: true } })],
  base: './',
  publicDir: '../docs/assets/brand/voxstrata-viewer',
  // the pages' console stays in the browser: the end-to-end tests read it themselves, and the
  // messages the lost-device tests provoke on purpose are no news in the runner's output
  server: {
    forwardConsole: false,
    fs: { allow: [searchForWorkspaceRoot(process.cwd()), '../testdata/studies/live'] },
  },
  build: {
    target: 'es2022',
    sourcemap: true,
    outDir: 'dist',
    copyPublicDir: false,
    cssTarget: ['chrome123', 'edge123', 'firefox120', 'safari17.5'],
    chunkSizeWarningLimit: 800,
    rolldownOptions: {
      input: {
        'voxstrata-viewer': 'src/main.ts',
        'voxstrata-viewer-element': 'src/embed.ts',
      },
      output: {
        // the voxel engine (voxel/) a chunk of its own beside the viewer's module, which imports
        // it: one module of both would be past the chunks' bound
        codeSplitting: { groups: [{ name: 'voxel-engine', test: /[\\/]viewer[\\/]voxel[\\/]/ }] },
        entryFileNames: '[name].js',
        chunkFileNames: 'chunks/[name]-[hash].js',
        assetFileNames: 'assets/[name]-[hash][extname]',
      },
    },
  },
  test: {
    environment: 'node',
    include: ['test/**/*.test.ts'],
    maxWorkers: 2,
    isolate: false,
    // a test's time limit catches a hang, not a slow machine: the timing gates measure speed
    // (e2e/*.perf.ts). On the machine shared with simulations, the CPU-bound tests of 0.3 to
    // 0.6 s (the arrows' and the flow's feet, the resampling's memory, the store's refusals)
    // took 5.4 to 6.9 s with ten busy loops on each of the run's CPUs, past the default 5 s.
    testTimeout: 60_000,
    hookTimeout: 60_000,
  },
})
