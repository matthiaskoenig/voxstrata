// The stores and runs of a server in the viewer (`?store=<server root>`), on the replay server
// (scripts/replay-serve.ts, started here with the golden stores `fem-2d-lobule` and
// `voxel-lobule`) and once on `voxstrata serve` itself where the binary is built: the list follows
// the server's events, a store of it opens and draws each output time soon after it is written, a
// run started from the viewer streams, and one stopped says so.
import { spawn, type ChildProcess } from 'node:child_process'
import { existsSync } from 'node:fs'
import { cp, mkdir, mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { expect, test, type Page } from '@playwright/test'
import { startReplay, type Replay } from '../scripts/replay-serve'
import { goldenDir } from '../test/golden'

const TOKEN = 'a'.repeat(64)
const STEP_MS = 1000
/** How soon after the server writes an output time the viewer shows it, ms. */
const SHOWN_WITHIN_MS = 1500

let replay: Replay | undefined

async function start(origin: string, hold = true): Promise<Replay> {
  replay = await startReplay({
    stores: [goldenDir('fem-2d-lobule'), goldenDir('voxel-lobule')],
    stepMs: STEP_MS,
    token: TOKEN,
    cors: [origin],
    runs: true,
    hold,
  })
  return replay
}

test.afterEach(async () => {
  await replay?.close()
  replay = undefined
})

/** The page of the server's list, with its token in the fragment, as the server prints it. */
async function openList(page: Page, base: string, token = TOKEN): Promise<void> {
  await page.goto(`/?store=${encodeURIComponent(`${base}/`)}#token=${token}`)
  await expect(page.locator('[data-server-state="live"]')).toBeVisible()
}

const storeRow = (page: Page, path: string) => page.locator(`li.store[data-path="${path}"]`)
const runRow = (page: Page, out: string) =>
  page.locator('li.run').filter({ has: page.getByText(out, { exact: true }) })

test('a_server_root_lists_its_stores', async ({ page, baseURL }) => {
  const r = await start(baseURL ?? '')
  await openList(page, r.base)
  // the token left the address bar
  expect(page.url()).not.toContain('token')
  await expect(page.getByText(`Stores of voxstrata serve at ${r.base}`)).toBeVisible()
  const fem = storeRow(page, 'fem-2d-lobule')
  await expect(fem).toContainText('finite elements')
  await expect(fem).toContainText('0 of 3')
  await expect(fem.locator('.state')).toHaveText('running')
  const voxel = storeRow(page, 'voxel-lobule')
  await expect(voxel).toContainText('voxels')
  await expect(voxel).toContainText('0 of 2')
  // the list follows the server's events
  r.play('voxel-lobule')
  await expect(voxel).toContainText('2 of 2')
  await expect(voxel.locator('.state')).toHaveText('done')
  // each store links to the viewer on its href
  const href = await fem.getByRole('link', { name: 'fem-2d-lobule' }).getAttribute('href')
  const opened = new URL(href ?? '', page.url())
  expect(opened.searchParams.get('store')).toBeNull()
  expect(opened.searchParams.get('result')).toBe(
    `${r.base}/${r.stores().find((s) => s.path === 'fem-2d-lobule')?.href ?? ''}`,
  )
  await expect(page.getByText('No runs yet.')).toBeVisible()
})

test('a_server_which_wants_a_token_asks_for_it_once', async ({ page, baseURL }) => {
  const r = await start(baseURL ?? '')
  await page.goto(`/?store=${encodeURIComponent(`${r.base}/`)}`)
  const field = page.getByLabel(`Token for ${r.base}`)
  await expect(field).toBeFocused()
  await expect(page.getByText(/wants a token to list its stores/)).toBeVisible()
  await expect(page.getByRole('alert')).toHaveCount(0)
  await field.fill('b'.repeat(64))
  await field.press('Enter')
  await expect(page.getByRole('alert')).toContainText('refused that token')
  await expect(field).toBeFocused()
  await field.fill(TOKEN)
  await field.press('Enter')
  await expect(page.locator('[data-server-state="live"]')).toBeVisible()
  await expect(storeRow(page, 'fem-2d-lobule')).toBeVisible()
})

test('a_store_of_a_server_streams_its_output_times', async ({ page, baseURL }) => {
  const r = await start(baseURL ?? '')
  await openList(page, r.base)
  await storeRow(page, 'fem-2d-lobule').getByRole('link').click()
  const viewer = page.locator('.viewer')
  await expect(viewer).toHaveAttribute('data-state', 'ready')
  await expect(viewer).toHaveAttribute('data-written', '0')
  const slider = page.getByRole('slider', { name: 'Time' })
  // the updates are connected before the replay starts: each step is the server's to time
  await expect.poll(() => r.streams()).toBeGreaterThan(0)
  r.play('fem-2d-lobule')
  const seen: number[] = []
  for (const written of [1, 2, 3]) {
    await expect(viewer).toHaveAttribute('data-written', String(written), { timeout: 10_000 })
    seen.push(Date.now())
    // the time bar gains the output time
    await expect(slider).toHaveAttribute('max', String(written - 1))
  }
  const steps = r.steps.filter(([path]) => path === 'fem-2d-lobule').map(([, , at]) => at)
  expect(steps).toHaveLength(3)
  for (const [i, at] of steps.entries()) {
    expect(seen[i] ?? Infinity, `output time ${String(i + 1)}`).toBeLessThanOrEqual(
      at + SHOWN_WITHIN_MS,
    )
  }
  await expect(page.locator('.time-end')).toHaveText('10 min')
})

test('a_run_started_from_the_viewer_streams', async ({ page, baseURL }) => {
  const r = await start(baseURL ?? '')
  await openList(page, r.base)
  const opener = page.getByRole('button', { name: 'New run' })
  await opener.click()
  const dialog = page.getByRole('dialog', { name: 'New run' })
  await expect(dialog).toBeVisible()
  // the study's field has the focus; Escape closes, the focus is back on the opener
  await expect(dialog.getByLabel('Study')).toBeFocused()
  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()
  await expect(opener).toBeFocused()
  await opener.click()
  await dialog.getByLabel('Study').fill('fem-2d-lobule.study.json')
  await dialog.getByLabel('Output').fill('runs/lobule-1')
  // the voxel edge is asked for with the voxel engine only
  await expect(dialog.getByLabel('Voxel edge, µm')).toHaveCount(0)
  await dialog.getByLabel('Engine').selectOption('voxel')
  await expect(dialog.getByLabel('Voxel edge, µm')).toBeVisible()
  await dialog.getByLabel('Engine').selectOption('')
  await dialog.getByLabel('Threads').fill('2')
  // Enter starts it
  await dialog.getByLabel('Output').press('Enter')
  await expect(dialog).toBeHidden()
  const run = runRow(page, 'runs/lobule-1')
  await expect(run).toBeVisible()
  await expect(run.locator('.state')).toHaveText(/starting|running/)
  // its store is listed as it is written, and the run ends done
  const store = storeRow(page, 'runs/lobule-1')
  await expect(store).toContainText('1 of 3')
  await expect(run.locator('.state')).toHaveText('running')
  await expect(store).toContainText('3 of 3', { timeout: 10_000 })
  await expect(run.locator('.state')).toHaveText('done')
  await expect(run.getByRole('button', { name: /^Stop/ })).toHaveCount(0)
  // the run's name opens its store
  await run.getByRole('link', { name: 'runs/lobule-1' }).click()
  await expect(page.locator('.viewer')).toHaveAttribute('data-state', 'ready')
  await expect(page.locator('.viewer')).toHaveAttribute('data-written', '3')
})

test('a_stopped_run_says_so', async ({ page, baseURL }) => {
  const r = await start(baseURL ?? '')
  await openList(page, r.base)
  const startOne = async (out: string) => {
    await page.getByRole('button', { name: 'New run' }).click()
    const dialog = page.getByRole('dialog', { name: 'New run' })
    await dialog.getByLabel('Study').fill('fem-2d-lobule')
    await dialog.getByLabel('Output').fill(out)
    await dialog.getByRole('button', { name: 'Start' }).click()
    return dialog
  }
  const first = await startOne('runs/one')
  await expect(first).toBeHidden()
  const run = runRow(page, 'runs/one')
  await expect(storeRow(page, 'runs/one')).toContainText('1 of 3')
  // a second run is one too many: the server says so under the form, not in an alert box
  const second = await startOne('runs/two')
  const refusal = second.getByRole('alert')
  await expect(refusal).toHaveText(
    '1 runs are going, the most allowed. Stop a run, or wait until one ends.',
  )
  await expect(second).toBeVisible()
  await second.getByRole('button', { name: 'Cancel' }).click()
  await expect(second).toBeHidden()
  await run.getByRole('button', { name: 'Stop run runs/one' }).click()
  await expect(run.locator('.state')).toHaveText('stopped')
  await expect(storeRow(page, 'runs/one').locator('.state')).toHaveText('stopped')
  // its store, opened, says the run was stopped and keeps what it wrote
  await storeRow(page, 'runs/one').getByRole('link').click()
  await expect(page.locator('.viewer')).toHaveAttribute('data-state', 'ready')
  await expect(page.getByText(/the run was stopped/)).toBeVisible()
})

/** The native binary: `VOXSTRATA_BIN`, else the release build of the Cargo target directory. */
const REPO = resolve(dirname(fileURLToPath(import.meta.url)), '../..')
const BINARY =
  process.env.VOXSTRATA_BIN ??
  join(process.env.CARGO_TARGET_DIR ?? join(REPO, 'target'), 'release/voxstrata')

test('the_real_server_streams_a_run', async ({ page, baseURL }) => {
  test.skip(!existsSync(BINARY), `no ${BINARY}`)
  test.setTimeout(180_000)
  // the golden study with the scene and the cell model it names, in a directory of their own
  const dir = await mkdtemp(join(tmpdir(), 'voxstrata-serve-e2e-'))
  let child: ChildProcess | undefined
  try {
    await mkdir(join(dir, 'golden'))
    await cp(
      join(REPO, 'testdata/golden/fem-2d-lobule.study.json'),
      join(dir, 'golden/fem-2d-lobule.study.json'),
    )
    await cp(join(REPO, 'testdata/studies/lobules'), join(dir, 'studies/lobules'), {
      recursive: true,
    })
    await mkdir(join(dir, 'models'))
    await cp(
      join(REPO, 'testdata/models/spt_liver_cell.xml'),
      join(dir, 'models/spt_liver_cell.xml'),
    )
    const server = spawn(BINARY, ['serve', dir, '--bind', '127.0.0.1:0', '--cors', baseURL ?? ''], {
      stdio: ['ignore', 'pipe', 'pipe'],
      env: { ...process.env, HWLOC_COMPONENTS: '-gl' },
    })
    child = server
    const [listening, viewerLine] = await new Promise<string[]>((done, fail) => {
      let out = ''
      server.stdout.on('data', (chunk: Buffer) => {
        out += chunk.toString()
        const lines = out.split('\n')
        if (lines.length > 2) done(lines.slice(0, 2))
      })
      server.on('exit', (code) => {
        fail(new Error(`voxstrata serve exited ${String(code)}`))
      })
    })
    const addr = (listening ?? '').replace(/^listening on /, '')
    const token = /#token=([0-9a-f]+)$/.exec(viewerLine ?? '')?.[1] ?? ''
    expect(token).toHaveLength(64)
    await openList(page, `http://${addr}`, token)
    await page.getByRole('button', { name: 'New run' }).click()
    const dialog = page.getByRole('dialog', { name: 'New run' })
    await dialog.getByLabel('Study').fill('golden/fem-2d-lobule.study.json')
    await dialog.getByLabel('Output').fill('runs/lobule-1')
    await dialog.getByLabel('Threads').fill('2')
    await dialog.getByLabel('Output').press('Enter')
    await expect(dialog).toBeHidden()
    const run = runRow(page, 'runs/lobule-1')
    await expect(run.locator('.state')).toHaveText(/^(done|failed)/, { timeout: 150_000 })
    await expect(run.locator('.state')).toHaveText('done')
    await expect(storeRow(page, 'runs/lobule-1')).toContainText('3 of 3')
    await storeRow(page, 'runs/lobule-1').getByRole('link').click()
    await expect(page.locator('.viewer')).toHaveAttribute('data-state', 'ready')
    await expect(page.locator('.viewer')).toHaveAttribute('data-written', '3')
  } finally {
    child?.kill('SIGTERM')
    await rm(dir, { recursive: true, force: true })
  }
})
