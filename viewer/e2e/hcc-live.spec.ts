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
