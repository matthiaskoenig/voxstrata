// Each panel's own view settings in the viewer (PanelSettings.vue, ViewSettings.vue,
// panel-view.ts): the 3D fixture in two panels, one in the 3D view and one on the 2D slice, each
// with its own edges, tag outlines and vessel style; the toolbar and the slice bar as bulk
// controls with their mixed state; the URL which restores what the user set up.
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, test, type Locator, type Page } from '@playwright/test'
import { fixtureBox3d } from '../scripts/fixture-result'
import { serve, type Served } from '../scripts/serve'
import { firstFrames } from './first-load'

const BOX_N = 6
const TIMES = [0]
const SLICE = 'z:300'
const LAYERS = ['field:S', 'field:P']

let dir: string
let server: Served
let boxUrl: string

test.beforeAll(async () => {
  dir = await mkdtemp(join(tmpdir(), 'voxstrata-viewer-panel-settings-'))
  await fixtureBox3d(join(dir, 'box'), { n: BOX_N, times: TIMES, written: 1 })
  server = await serve(dir)
  boxUrl = `${server.url}box/result.zarr`
})

test.afterAll(async () => {
  await server.close()
  await rm(dir, { recursive: true, force: true })
})

/** Opens the app on the box with `query`, two panels, and waits for both drawn. */
async function open(page: Page, query = ''): Promise<void> {
  // the first page of the run waits on the dev server, which transforms the modules then: the
  // navigation is done once the document commits, and the store opens after it
  await page.goto(`/?result=${encodeURIComponent(boxUrl)}&vars=S,P${query}`, {
    waitUntil: 'commit',
  })
  await expect(page.locator('.viewer')).toHaveAttribute('data-state', 'ready', { timeout: 60_000 })
  await firstFrames(page, LAYERS)
}

/**
 * Opens the store again in the same page, as a host setting the element's `result` does: another
 * viewer on the session of the page, which keeps what the panels were last set to together.
 */
async function openAgain(page: Page): Promise<void> {
  const viewer = page.locator('.viewer')
  await page.evaluate(() => document.querySelector('voxstrata-viewer')?.setAttribute('result', ''))
  await expect(viewer).toHaveAttribute('data-state', 'empty')
  await page.evaluate((url) => {
    document.querySelector('voxstrata-viewer')?.setAttribute('result', url)
  }, boxUrl)
  await expect(viewer).toHaveAttribute('data-state', 'ready', { timeout: 60_000 })
  await firstFrames(page, LAYERS)
}

/** The scene each panel draws, in their order: `z:300` on the slice, `3d:z:300:below` in 3D. */
async function scenes(page: Page): Promise<string[]> {
  const text = (await page.locator('.viewer').getAttribute('data-drawn-slice')) ?? ''
  return text.split(' ')
}

/** Opens the settings of panel `k` and returns its popover. */
async function settings(page: Page, k: number): Promise<Locator> {
  const panel = page.locator('.view-panel').nth(k)
  await panel.hover()
  await panel.getByRole('button', { name: /^Settings of / }).click()
  const popover = panel.getByRole('dialog')
  await expect(popover).toBeVisible()
  return popover
}

/** Where `what` is on the page, which must be laid out there. */
async function boxOf(what: Locator): Promise<{
  x: number
  y: number
  width: number
  height: number
}> {
  const box = await what.boundingBox()
  if (box === null) throw new Error('the element is not laid out')
  return box
}

/** What the page's URL holds of `name`; empty when it holds none. */
async function param(page: Page, name: string): Promise<string> {
  return page.evaluate((key) => new URL(location.href).searchParams.get(key) ?? '', name)
}

test.describe('the settings of a panel', () => {
  // SwiftShader draws two panels of a 3D fixture on the CPU: a page takes its time
  test.slow()

  test('a panel opens in the 3D view while the other keeps the 2D slice', async ({ page }) => {
    await open(page, `&slice=${SLICE}&view=3d;2d`)
    expect(await scenes(page)).toEqual([`3d:${SLICE}:below`, SLICE])
    // the first panel draws in 3D, the second on the slice
    await expect(page.locator('.view-panel').nth(0).locator('.mesh-view3d')).toBeVisible()
    await expect(page.locator('.view-panel').nth(1).locator('.mesh-view')).toBeVisible()
    // the slice bar's 2D/3D switch is of both panels: neither is checked while they differ
    const flat = page.getByRole('radio', { name: '2D slice' })
    const solid = page.getByRole('radio', { name: '3D view' })
    await expect(flat).toHaveAttribute('aria-checked', 'false')
    await expect(solid).toHaveAttribute('aria-checked', 'false')
    // the 3D mode is offered while a panel shows the 3D view
    await expect(page.getByRole('combobox', { name: '3D mode' })).toBeVisible()
  })

  test("a panel's own view goes into the URL and a link restores it", async ({ page }) => {
    await open(page, `&slice=${SLICE}`)
    expect(await scenes(page)).toEqual([SLICE, SLICE])
    const popover = await settings(page, 1)
    await popover.getByRole('radio', { name: '3D view' }).click()
    await expect
      .poll(async () => (await scenes(page))[1], { timeout: 20_000 })
      .toBe(`3d:${SLICE}:below`)
    expect(await scenes(page)).toEqual([SLICE, `3d:${SLICE}:below`])
    expect(await param(page, 'view')).toBe('2d;3d')
    // the link shows the same two views again
    await page.reload()
    await expect(page.locator('.viewer')).toHaveAttribute('data-state', 'ready', {
      timeout: 60_000,
    })
    await expect
      .poll(async () => (await scenes(page)).join(' '), { timeout: 20_000 })
      .toBe(`${SLICE} 3d:${SLICE}:below`)
  })

  test('each panel has its own edges, and the toolbar shows the mixed state', async ({ page }) => {
    await open(page, `&slice=${SLICE}`)
    const bulk = page.getByRole('checkbox', { name: 'Edges' })
    // a mesh's edges are on in both panels at first
    await expect(bulk).toBeChecked()
    expect(await param(page, 'edges')).toBe('')
    const popover = await settings(page, 0)
    await popover.getByRole('checkbox', { name: 'Edges' }).uncheck()
    await expect.poll(() => param(page, 'edges'), { timeout: 10_000 }).toBe('0;1')
    // the toolbar's box is neither on nor off while the panels differ
    await page.keyboard.press('Escape')
    await expect(bulk).not.toBeChecked()
    expect(await bulk.evaluate((box: HTMLInputElement) => box.indeterminate)).toBe(true)
    // the toolbar writes both panels
    await bulk.check()
    await expect.poll(() => param(page, 'edges'), { timeout: 10_000 }).toBe('1')
    expect(await bulk.evaluate((box: HTMLInputElement) => box.indeterminate)).toBe(false)
  })

  test('a panel gives every panel its settings', async ({ page }) => {
    await open(page, `&slice=${SLICE}`)
    const popover = await settings(page, 1)
    await popover.getByRole('radio', { name: '3D view' }).click()
    await popover.getByRole('checkbox', { name: 'Edges' }).uncheck()
    await expect.poll(() => param(page, 'edges'), { timeout: 10_000 }).toBe('1;0')
    await popover.getByRole('button', { name: 'Apply to all panels' }).click()
    await expect.poll(() => param(page, 'edges'), { timeout: 10_000 }).toBe('0')
    expect(await param(page, 'view')).toBe('3d')
    await expect
      .poll(async () => (await scenes(page)).join(' '), { timeout: 20_000 })
      .toBe(`3d:${SLICE}:below 3d:${SLICE}:below`)
  })

  test('a panel which gives its settings to all sets the edges of the session', async ({
    page,
  }) => {
    await open(page, `&slice=${SLICE}`)
    const popover = await settings(page, 0)
    await popover.getByRole('checkbox', { name: 'Edges' }).uncheck()
    await popover.getByRole('button', { name: 'Apply to all panels' }).click()
    await expect.poll(() => param(page, 'edges'), { timeout: 10_000 }).toBe('0')
    await page.keyboard.press('Escape')
    // the panels were last set to no edges together: a panel added in the store opened next has
    // none either, as one added after the toolbar's box has
    await openAgain(page)
    await page.getByRole('button', { name: 'Add variable' }).click()
    await page
      .getByRole('group', { name: 'Cell values' })
      .getByRole('menuitem', { name: /^protein/ })
      .click()
    await firstFrames(page, [...LAYERS, 'cells:protein'])
    expect(await param(page, 'edges')).toBe('0')
  })

  test('each panel outlines its own tags', async ({ page }) => {
    await open(page, `&slice=${SLICE}`)
    const popover = await settings(page, 0)
    // by name, the second panel's walls among them: the tags chosen stay over a page's own
    await popover.getByRole('checkbox', { name: 'central wall' }).uncheck()
    await expect
      .poll(() => param(page, 'tags'), { timeout: 10_000 })
      .toBe('portal_wall;central_wall,portal_wall')
    await popover.getByRole('checkbox', { name: 'portal wall' }).uncheck()
    await expect
      .poll(() => param(page, 'tags'), { timeout: 10_000 })
      .toBe('none;central_wall,portal_wall')
    // the other panel keeps its own
    await page.keyboard.press('Escape')
    const other = await settings(page, 1)
    await expect(other.getByRole('checkbox', { name: 'central wall' })).toBeChecked()
  })

  test('a setting a panel cannot draw is disabled with the reason', async ({ page }) => {
    await open(page, `&slice=${SLICE}&view=2d;3d`)
    // the 3D mode is of the 3D view alone
    const flat = await settings(page, 0)
    await expect(flat.getByRole('combobox', { name: '3D mode' })).toBeDisabled()
    await expect(flat.getByRole('combobox', { name: '3D mode' })).toHaveAttribute(
      'title',
      /2D slice/,
    )
    await page.keyboard.press('Escape')
    const solid = await settings(page, 1)
    await expect(solid.getByRole('combobox', { name: '3D mode' })).toBeEnabled()
    // this result has no perfusion: no pressure lines, no flow arrows, no flow lines
    await expect(solid.getByRole('checkbox', { name: 'Pressure lines' })).toHaveCount(0)
  })

  test('the settings close on Escape and on a click outside', async ({ page }) => {
    await open(page, `&slice=${SLICE}`)
    const panel = page.locator('.view-panel').nth(0)
    const popover = await settings(page, 0)
    await page.keyboard.press('Escape')
    await expect(popover).toBeHidden()
    // the button keeps the focus, so that the keyboard stays where it was
    await expect(panel.getByRole('button', { name: /^Settings of / })).toBeFocused()
    await settings(page, 0)
    await page.locator('.tools').click({ position: { x: 2, y: 2 } })
    await expect(panel.getByRole('dialog')).toBeHidden()
  })

  test('an open popover covers the button of the panel under it', async ({ page }) => {
    // narrow enough that the panels stand one over the other, the popover of the one above
    // reaching over the button of the one below
    const width = 900
    await page.setViewportSize({ width, height: 900 })
    await open(page, `&slice=${SLICE}`)
    const popover = await settings(page, 0)
    const next = page
      .locator('.view-panel')
      .nth(1)
      .getByRole('button', { name: /^Settings of / })
    // the popover hangs from the panel above, which does not move, while the button below rises
    // by half of what the window loses: short enough and the two meet, whatever the panel holds
    const short = await boxOf(next)
    const high = await boxOf(popover)
    const gap = short.y + short.height - (high.y + high.height)
    if (gap > 0) await page.setViewportSize({ width, height: Math.round(900 - 2 * (gap + 20)) })
    const over = await boxOf(popover)
    const button = await boxOf(next)
    const x = button.x + button.width / 2
    const y = button.y + button.height / 2
    // the test says nothing unless the two really overlap at that point
    expect(x).toBeGreaterThan(over.x)
    expect(x).toBeLessThan(over.x + over.width)
    expect(y).toBeGreaterThan(over.y)
    expect(y).toBeLessThan(over.y + over.height)
    const covered = await popover.evaluate(
      (el, at) => {
        const root = el.getRootNode() as Document | ShadowRoot
        const top = root.elementFromPoint(at.x, at.y)
        return top !== null && el.contains(top)
      },
      { x, y },
    )
    expect(covered).toBe(true)
  })

  test('one panel has no settings button, the tool bar being its own', async ({ page }) => {
    // nothing of the controls lies over a lone picture: the tool bar holds that panel's settings
    await page.goto(`/?result=${encodeURIComponent(boxUrl)}&vars=S&slice=${SLICE}`, {
      waitUntil: 'commit',
    })
    await expect(page.locator('.viewer')).toHaveAttribute('data-state', 'ready', {
      timeout: 60_000,
    })
    await firstFrames(page, ['field:S'])
    await expect(page.getByRole('button', { name: /^Settings of / })).toHaveCount(0)
    await expect(page.getByRole('checkbox', { name: 'Edges', exact: true })).toBeVisible()
  })
})
