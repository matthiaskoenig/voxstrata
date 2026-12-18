// The stores and runs of a server in the viewer (`?store=<server root>`), on the replay server
// (scripts/replay-serve.ts, started here with the golden stores `fem-2d-lobule` and
// `voxel-lobule`, held until a test lets them write): the list follows the server's events, a store
// of it opens and draws each output time soon after it is written, a run started from the viewer
// streams, one stopped says so, and an address that is no server says that once. The same on
// `voxstrata serve` itself is e2e/serve-real.spec.ts.
import { expect, test, type Page } from '@playwright/test'
import { startReplay, type Replay } from '../scripts/replay-serve'
import { serve } from '../scripts/serve'
import { goldenDir } from '../test/golden'
import { openServer, reached, record, recorded, runRow, storeRow } from './serve-page'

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

/** The page of the server's list, with the replay's token in the fragment. */
const openList = (page: Page, base: string): Promise<void> => openServer(page, base, TOKEN)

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
  // each change as the viewer makes it, with its time: a step shown for less than Playwright's
  // gap between two polls is seen too
  await record(page, 'written', '.viewer', 'data-written')
  await record(page, 'last', 'input[aria-label="Time"]', 'max')
  // the updates are connected before the replay starts: each step is the server's to time
  await expect.poll(() => r.streams()).toBeGreaterThan(0)
  r.play('fem-2d-lobule')
  await expect(viewer).toHaveAttribute('data-written', '3', { timeout: 10_000 })
  await expect(slider).toHaveAttribute('max', '2')
  const steps = r.steps.filter(([path]) => path === 'fem-2d-lobule').map(([, , at]) => at)
  expect(steps).toHaveLength(3)
  const written = await recorded(page, 'written')
  // written never falls
  const counts = written.map(({ value }) => Number(value))
  expect(counts).toEqual([...counts].sort((a, b) => a - b))
  const shown = reached(written, [1, 2, 3])
  // the time bar gains each output time from the second on, from its first change (its end is 0
  // with none written as with one)
  const bar = [undefined, ...reached((await recorded(page, 'last')).slice(1), [1, 2])]
  for (const [i, at] of steps.entries()) {
    const time = `output time ${String(i + 1)}`
    expect(shown[i] ?? Infinity, time).toBeLessThanOrEqual(at + SHOWN_WITHIN_MS)
    if (i > 0) {
      expect(bar[i] ?? Infinity, `the time bar's ${time}`).toBeLessThanOrEqual(at + SHOWN_WITHIN_MS)
    }
  }
  await expect(page.locator('.time-end')).toHaveText('10 min')
})

test('a_growing_store_shows_its_first_picture_before_it_follows', async ({ page, baseURL }) => {
  const r = await start(baseURL ?? '')
  // the chunks of the first output time come late: the next output times are written before the
  // first picture is drawn
  let release: () => void = () => undefined
  const released = new Promise<void>((done) => (release = done))
  await page.route(/\/fields\/[^/]+\/c\/0\//, async (route) => {
    await released
    await route.continue()
  })
  await openList(page, r.base)
  await storeRow(page, 'fem-2d-lobule').getByRole('link').click()
  const viewer = page.locator('.viewer')
  await expect(viewer).toHaveAttribute('data-state', 'ready')
  await expect(viewer).toHaveAttribute('data-written', '0')
  await record(page, 'drawn', '.viewer', 'data-drawn')
  await expect.poll(() => r.streams()).toBeGreaterThan(0)
  r.play('fem-2d-lobule')
  await expect(viewer).toHaveAttribute('data-written', '3', { timeout: 10_000 })
  release()
  // the first picture is the first output time; then the view follows the newest
  await expect(viewer).toHaveAttribute('data-drawn', /@2$/)
  const drawn = (await recorded(page, 'drawn')).map(({ value }) => value).filter((v) => v)
  expect(drawn[0]).toMatch(/@0$/)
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
  await expect(store).toContainText('0 of 3')
  // each change of the row and of the run's state, as the list makes it (record)
  await record(page, 'listed', 'li.store[data-path="runs/lobule-1"] .count')
  await record(page, 'run', 'li.run', 'data-state')
  r.play('runs/lobule-1')
  await expect(store).toContainText('3 of 3', { timeout: 10_000 })
  await expect(run.locator('.state')).toHaveText('done')
  // the row went through each output time, while the run was running
  const listed = await recorded(page, 'listed')
  expect(listed.map(({ value }) => value)).toEqual(['0 of 3', '1 of 3', '2 of 3', '3 of 3'])
  const states = (await recorded(page, 'run')).map(({ value }) => value)
  expect(states.at(-1)).toBe('done')
  expect(states).toContain('running')
  const done = (await recorded(page, 'run')).find(({ value }) => value === 'done')?.at ?? 0
  expect(reached(listed, [1])[0] ?? Infinity).toBeLessThan(done)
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
  // held: the run goes, and writes nothing until it is stopped
  await expect(run.locator('.state')).toHaveText('running')
  await expect(storeRow(page, 'runs/one')).toContainText('0 of 3')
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

test('an_address_that_is_no_server_says_so_once', async ({ page }) => {
  // a static host of a store's directory: /api is an HTML 404
  const statics = await serve(goldenDir('fem-2d-lobule'))
  try {
    let api = 0
    page.on('request', (request) => {
      if (request.url().startsWith(`${statics.url}api`)) api++
    })
    await page.goto(`/?store=${encodeURIComponent(statics.url)}`)
    const alert = page.getByRole('alert')
    await expect(alert).toContainText(`No stores at ${statics.url.replace(/\/$/, '')}`)
    await expect(alert).toContainText('404')
    await expect(page.getByText('Trying again')).toHaveCount(0)
    await expect(page.getByRole('list', { name: 'Stores' })).toHaveCount(0)
    // the form opens a store instead
    await expect(page.getByLabel('Result URL')).toBeVisible()
    // asked once, not again after a back-off
    await page.waitForTimeout(1500)
    expect(api).toBe(1)
  } finally {
    await statics.close()
  }
})
