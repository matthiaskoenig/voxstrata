// Real SBML/WASM runs through the public HCC page, including its downloaded result/5 store.
import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { existsSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, test } from '@playwright/test'
import { unzipSync } from 'fflate'
import { serve, type Served } from '../scripts/serve'
import { BUNDLE_MS, bundleSite, REPO } from './live-site'

const hasBuild = [
  'target/wasm/voxstrata.wasm',
  'deps/install/sbmlsim-js/compiler.wasm',
  'deps/install/sbmlsim-js/mathlib.wasm',
  'wasm/js/sbmlsim-core/compile.mjs',
  'wasm/js/sbmlsim-core/kernel.mjs',
].every((file) => existsSync(join(REPO, file)))
test.skip(!hasBuild, 'no browser build: scripts/wasm/build.sh --browser')
test.describe.configure({ timeout: 120_000 })

let dir: string
let served: Served | undefined
test.beforeAll(async () => {
  test.setTimeout(BUNDLE_MS + 30_000)
  dir = await mkdtemp(join(tmpdir(), 'voxstrata-hcc-browser-'))
  await bundleSite(dir)
  served = await serve(dir)
})
test.afterAll(async () => {
  await served?.close()
  if (dir) await rm(dir, { recursive: true, force: true })
})

test('a rotated tumor runs, draws in 3D and downloads all voxel fractions', async ({ page }) => {
  const errors: string[] = []
  page.on('pageerror', (error) => errors.push(error.message))
  await page.goto(`${served?.url ?? ''}demo/hcc/`)
  await expect(page.locator('#run')).toBeEnabled()
  await page.locator('#model').selectOption('continuous')
  await page.locator('#grid').selectOption('10')
  await page.locator('#run').click()
  const form = page.locator('#hcc')
  await expect(form).toHaveAttribute('data-complete', 'true', { timeout: 90_000 })
  await expect(form).toHaveAttribute('data-error', '')
  await expect(form).toHaveAttribute('data-written', '196')
  expect(Number(await form.getAttribute('data-initial-mm3'))).toBeCloseTo(0.06912, 8)
  // Independent native CPU result with the same 10³ grid, rotated seed and output schedule.
  expect(Number(await form.getAttribute('data-current-mm3'))).toBeCloseTo(0.02384896, 7)
  await expect(page.getByRole('combobox', { name: '3D mode', exact: true })).toBeVisible()
  await expect(page.locator('[data-drawn]').first()).toHaveAttribute('data-drawn', /@195/, {
    timeout: 60_000,
  })

  const downloaded = page.waitForEvent('download')
  await page.locator('#download').click()
  const download = await downloaded
  const path = await download.path()
  if (!path) throw new Error('result archive was not saved')
  const files = unzipSync(await readFile(path))
  const root = JSON.parse(new TextDecoder().decode(files['result.zarr/zarr.json'])) as {
    attributes: { voxstrata: { contract: string; times: number[] } }
  }
  expect(root.attributes.voxstrata.contract).toBe('result/5')
  expect(root.attributes.voxstrata.times.at(-1)).toBe(28 * 86400)
  expect(files['result.zarr/inputs/composition.json']).toBeDefined()
  expect(files['result.zarr/inputs/hcc_lenvatinib.xml']).toBeDefined()
  const phases = ['ext', 'sensitive', 'resistant', 'dead', 'liver'].map((name) => {
    const bytes = files[`result.zarr/fields/cells.f_voxel_${name}/0/c/195/0/0/0`]
    if (!bytes) throw new Error('missing phase ' + name)
    return new Float32Array(Uint8Array.from(bytes).buffer)
  })
  for (let i = 0; i < 1000; i++) {
    const values = phases.map((phase) => phase[i] ?? NaN)
    expect(values.every((v) => Number.isFinite(v) && v >= 0 && v <= 1)).toBe(true)
    expect(values.reduce((a, b) => a + b, 0)).toBeCloseTo(1, 6)
  }
  for (const axis of ['x', 'y', 'z']) {
    expect(files[`result.zarr/properties/velocity_${axis}/0/c/0/0/0`]).toBeDefined()
    expect(files[`result.zarr/fields/flux.lenvatinib.${axis}/0/c/195/0/0/0`]).toBeDefined()
  }
  expect(errors).toEqual([])
})

test('stop cancels a run and a zero-dose diffusion control can start afterward', async ({
  page,
}) => {
  await page.goto(`${served?.url ?? ''}demo/hcc/`)
  await page.locator('#model').selectOption('continuous')
  await page.locator('#grid').selectOption('30')
  await page.locator('#days').fill('168')
  // Stop in the same event turn while the worker is loading its modules.
  await page.evaluate(async () => {
    const root = document.querySelector('voxstrata-viewer')?.shadowRoot
    root?.querySelector<HTMLButtonElement>('#run')?.click()
    await Promise.resolve()
    root?.querySelector<HTMLButtonElement>('#stop')?.click()
  })
  await expect(page.locator('#hcc')).toHaveAttribute('data-running', 'false')
  await expect(page.locator('#run')).toBeEnabled()
  await page.locator('#grid').selectOption('10')
  await page.locator('#days').fill('1')
  await page.locator('#dose').fill('0')
  await page.locator('#flow').selectOption('diffusion')
  await page.locator('#run').click()
  const form = page.locator('#hcc')
  await expect(form).toHaveAttribute('data-complete', 'true', { timeout: 90_000 })
  await expect(form).toHaveAttribute('data-error', '')
  await expect(form).toHaveAttribute('data-written', '169')
  expect(Number(await form.getAttribute('data-current-mm3'))).toBeGreaterThan(
    Number(await form.getAttribute('data-initial-mm3')),
  )
})

test('resource limits and two-thread execution report actual runtime data', async ({ page }) => {
  test.skip(await page.evaluate(() => navigator.hardwareConcurrency < 2), 'needs two logical CPUs')
  await page.goto(`${served?.url ?? ''}demo/hcc/`)
  await expect(page.locator('#run')).toBeEnabled()
  expect(await page.evaluate(() => crossOriginIsolated)).toBe(true)
  await page.locator('#model').selectOption('continuous')
  await page.locator('#grid').selectOption('10')
  await page.locator('#resources > summary').click()
  await page.locator('#grid').selectOption('30')
  await page.locator('#days').fill('168')
  await page.locator('#result-memory').selectOption('32')
  await expect(page.locator('#run')).toBeDisabled()
  await expect(page.locator('#resources [role="alert"]')).toContainText('311.9 MiB')
  await page.locator('#grid').selectOption('10')
  await page.locator('#days').fill('28')
  await page.locator('#cores').fill('2')
  await page.locator('#wasm-memory').selectOption('64')
  await page.locator('#gpu-memory').selectOption('32')
  await page.locator('#run').click()
  const form = page.locator('#hcc')
  await expect(form).toHaveAttribute('data-complete', 'true', { timeout: 90_000 })
  await expect(form).toHaveAttribute('data-error', '')
  await expect(form).toHaveAttribute('data-cores', '2')
  expect(Number(await form.getAttribute('data-pooled'))).toBeGreaterThan(0)
  expect(Number(await form.getAttribute('data-memory'))).toBeGreaterThan(0)
  expect(Number(await form.getAttribute('data-memory'))).toBeLessThanOrEqual(64 * 1024 ** 2)
  expect(Number(await form.getAttribute('data-current-mm3'))).toBeCloseTo(0.02384896, 7)
  await expect(page.locator('#run-info')).toContainText('Numerical simulation')
  await expect(page.locator('#run-info')).toContainText('WASM memory')
  await expect(page.locator('[data-drawn]').first()).toHaveAttribute('data-drawn', /@195/, {
    timeout: 60_000,
  })
  const downloading = page.waitForEvent('download')
  await page.locator('#download').click()
  const path = await (await downloading).path()
  if (!path) throw new Error('result archive was not saved')
  const files = unzipSync(await readFile(path))
  const runtime = JSON.parse(
    new TextDecoder().decode(files['result.zarr/inputs/runtime.json']),
  ) as { actual: { cores: number; memoryBytes: number }; resources: { wasmMiB: number } }
  expect(runtime.actual.cores).toBe(2)
  expect(runtime.resources.wasmMiB).toBe(64)
  const metadata = JSON.parse(new TextDecoder().decode(files['result.zarr/zarr.json'])) as {
    attributes: { voxstrata: { provenance: { run: { threads: number } } } }
  }
  expect(metadata.attributes.voxstrata.provenance.run.threads).toBe(2)
})

test('without isolation the page offers one CPU thread and explains why', async ({ page }) => {
  await page.goto(`${served?.url ?? ''}demo/hcc/?coi=0`)
  await expect(page.locator('#run')).toBeEnabled()
  await page.locator('#resources > summary').click()
  await expect(page.locator('#resources')).toContainText('Parallel workers are unavailable')
  await expect(page.locator('#cores')).toBeDisabled()
  await expect(page.locator('#cores')).toHaveValue('1')
  await expect(page.locator('#cores')).toHaveAttribute('max', '1')
})

test('default CPU allocation and the All shortcut use the reported CPU count', async ({ page }) => {
  await page.goto(`${served?.url ?? ''}demo/hcc/`)
  await expect(page.locator('#run')).toBeEnabled()
  await page.locator('#model').selectOption('continuous')
  await page.locator('#grid').selectOption('10')
  const available = await page.evaluate(() => navigator.hardwareConcurrency || 1)
  await page.locator('#resources > summary').click()
  await expect(page.locator('#cores')).toHaveValue(String(Math.min(8, available)))
  await expect(page.locator('#cores')).toHaveAttribute('max', String(available))
  if (available > 1) await page.locator('#all-cpus').click()
  await expect(page.locator('#cores')).toHaveValue(String(available))
  await page.locator('#run').click()
  const form = page.locator('#hcc')
  await expect(form).toHaveAttribute('data-complete', 'true', { timeout: 90000 })
  await expect(form).toHaveAttribute('data-error', '')
  await expect(form).toHaveAttribute('data-cores', String(available))
  expect(Number(await form.getAttribute('data-current-mm3'))).toBeCloseTo(0.02384896, 7)
})

test('exclusive HCC has categorical states, conservative phases and exact lineage export', async ({
  page,
}) => {
  await page.goto(`${served?.url ?? ''}demo/hcc/`)
  await expect(page.locator('#run')).toBeEnabled()
  await expect(page.locator('#model')).toHaveValue('exclusive')
  await expect(page.locator('#grid')).toHaveValue('20')
  await page.locator('#run').click()
  const form = page.locator('#hcc')
  await expect(form).toHaveAttribute('data-complete', 'true', { timeout: 90000 })
  await expect(form).toHaveAttribute('data-error', '')
  await expect(form).toHaveAttribute('data-written', '30')
  expect(Number(await form.getAttribute('data-initial-mm3'))).toBeCloseTo(0.081, 9)
  expect(Number(await form.getAttribute('data-current-mm3'))).toBeCloseTo(0.0297, 9)
  await expect(page.locator('[data-drawn]').first()).toHaveAttribute('data-drawn', /@29/, {
    timeout: 60000,
  })
  const downloading = page.waitForEvent('download')
  await page.locator('#download').click()
  const path = await (await downloading).path()
  if (!path) throw new Error('result archive was not saved')
  const files = unzipSync(await readFile(path))
  const image = (name: string) => {
    const bytes = files[`result.zarr/fields/${name}/0/c/29/0/0/0`]
    if (!bytes) throw new Error('missing image ' + name)
    return new Float32Array(Uint8Array.from(bytes).buffer)
  }
  const state = image('cells.state')
  const phases = ['ext', 'liver', 'sensitive', 'resistant', 'dead', 'vacant'].map((n) =>
    image('cells.f_voxel_' + n),
  )
  const counts = [0, 0, 0, 0, 0]
  for (let i = 0; i < 8000; i++) {
    const code = state[i] ?? NaN
    expect(Number.isInteger(code) && code >= 0 && code <= 4).toBe(true)
    counts[code] = (counts[code] ?? 0) + 1
    expect(phases.reduce((v, p) => v + (p[i] ?? NaN), 0)).toBeCloseTo(1, 6)
    expect(
      [phases[2]?.[i], phases[3]?.[i], phases[4]?.[i]].filter((v) => v !== undefined && v > 0)
        .length,
    ).toBeLessThanOrEqual(1)
  }
  expect(counts).toEqual([7969, 1, 10, 9, 11])
  expect(files['result.zarr/diagnostics/cell_id/c/29/0/0/0']).toBeDefined()
  expect(files['result.zarr/diagnostics/parent/c/29/0/0/0']).toBeDefined()
  const final = JSON.parse(new TextDecoder().decode(files['result.zarr/diagnostics/29.json'])) as {
    balance: { fluidResidual: number; fluidIn: number; soluteResidual: number; soluteIn: number }
  }
  expect(Math.abs(final.balance.fluidResidual) / final.balance.fluidIn).toBeLessThan(1e-8)
  expect(Math.abs(final.balance.soluteResidual) / final.balance.soluteIn).toBeLessThan(1e-8)
  // Flow is timed, including phase-volume replacement flow, rather than a static property copy.
  expect(files['result.zarr/fields/velocity_x/0/c/29/0/0/0']).toBeDefined()
  expect(files['result.zarr/fields/flux.lenvatinib.x/0/c/29/0/0/0']).toBeDefined()
})
