import { defineConfig } from '@playwright/test'

// The end-to-end tests: Chromium with WebGPU, on SwiftShader (the CPU implementation of Vulkan
// that Chromium ships), against the pages of the Vite dev server. `--enable-unsafe-webgpu` turns
// WebGPU on where Chromium does not by default (Linux); `--use-webgpu-adapter=swiftshader` takes
// SwiftShader also on a machine with a GPU, so that the pixels are the same everywhere. Without
// `--use-angle=swiftshader`, `--enable-features=Vulkan` and `--use-vulkan=swiftshader`, a frame
// presented to a canvas ends the GPU instance ("A valid external Instance reference no longer
// exists"), while drawing into a texture works. On a machine with a GPU the first two are enough;
// one without (the CI runners) needs the third as well. One worker: the local runs share the
// machine with the simulations (docs/development.md).
//
// Two projects: `e2e` (the specs, CI and scripts/check.sh) and `perf` (the timing gates, local
// only: scripts/check.sh runs it, CI does not), which launches its own browsers on the machine's
// GPU where it has one.
//
// The dev server's port comes from `VOXSTRATA_VIEWER_PORT` (default 5181): worktrees that run their
// tests at the same time each take a port of their own, and `--strictPort` fails a run whose port
// is taken instead of testing the pages of another worktree's server.
const PORT = devServerPort(process.env.VOXSTRATA_VIEWER_PORT)

function devServerPort(value: string | undefined): number {
  if (value === undefined || value === '') return 5181
  const port = Number(value)
  if (!Number.isInteger(port) || port < 1 || port > 65535)
    throw new Error(`VOXSTRATA_VIEWER_PORT must be a port number, not ${JSON.stringify(value)}`)
  return port
}

export default defineConfig({
  testDir: 'e2e',
  // the store of voxstrata run, once for all workers (where the native binary exists)
  globalSetup: './e2e/global-setup.ts',
  outputDir: 'test-results',
  workers: 1,
  fullyParallel: false,
  forbidOnly: !!process.env.CI,
  reporter: process.env.CI ? 'github' : 'line',
  timeout: 60_000,
  // What an assertion waits for (a frame drawn, a value read, a store loaded) is drawn by
  // SwiftShader on the CPU, which a loaded machine or a CI runner slows several times over:
  // assertions that pass within a second locally waited out Playwright's default 5 s there (the
  // iso-surfaces of a page just loaded, the lines of a vessel style, the range of a flat store).
  // A passing assertion returns as soon as it holds, so the longer bound costs only failures.
  expect: { timeout: 15_000 },
  use: {
    baseURL: `http://127.0.0.1:${String(PORT)}`,
    browserName: 'chromium',
    launchOptions: {
      args: [
        '--enable-unsafe-webgpu',
        '--use-webgpu-adapter=swiftshader',
        '--use-angle=swiftshader',
        '--enable-features=Vulkan',
        '--use-vulkan=swiftshader',
      ],
    },
  },
  projects: [
    { name: 'e2e', testMatch: /.*\.spec\.ts$/ },
    { name: 'perf', testMatch: /.*\.perf\.ts$/ },
  ],
  webServer: {
    command: `node node_modules/vite/bin/vite.js --host 127.0.0.1 --port ${String(PORT)} --strictPort`,
    url: `http://127.0.0.1:${String(PORT)}/e2e/harness/render.html`,
    reuseExistingServer: false,
    // without updates of changed files (vite.config.ts)
    env: { VOXSTRATA_VIEWER_E2E: '1' },
    stdout: 'ignore',
    stderr: 'pipe',
  },
})
