// The token of `voxstrata serve` in the page: a server which wants one (scripts/serve.ts `token`)
// is asked for it in one field, which keeps its place and its focus through the retry and after a
// refusal; the token of a link's fragment opens the store without asking.
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, test, type Page } from '@playwright/test'
import { fixtureGrid, writeFixtureResult } from '../scripts/fixture-result'
import { serve, type Served } from '../scripts/serve'

const TOKEN = 'c'.repeat(64)
let dir: string
let server: Served
let store: string

test.beforeAll(async () => {
  dir = await mkdtemp(join(tmpdir(), 'voxstrata-viewer-token-'))
  const { vertices, triangles } = fixtureGrid()
  await writeFixtureResult(join(dir, 'mesh'), { vertices, triangles, times: [0, 60], written: 2 })
  server = await serve(dir, { token: TOKEN })
  store = `${server.url}mesh/result.zarr`
})

test.afterAll(async () => {
  await server.close()
  await rm(dir, { recursive: true, force: true })
})

/** The id of the element in focus in the viewer's shadow root. */
const focused = (page: Page): Promise<string | undefined> =>
  page.evaluate(
    () => document.querySelector('voxstrata-viewer')?.shadowRoot?.activeElement?.id ?? undefined,
  )

test('the_token_field_keeps_its_place_through_a_retry_and_a_refusal', async ({ page }) => {
  const seen: string[] = []
  page.on('request', (request) => {
    if (request.url().startsWith(server.url)) seen.push(request.url())
  })
  // each read waits a little: the retry is under way long enough to look at
  await page.route(`${server.url}**`, async (route) => {
    await new Promise((resolve) => setTimeout(resolve, 400))
    await route.continue()
  })
  await page.goto(`/?result=${encodeURIComponent(store)}`)
  const field = page.getByLabel(/^Token for /)
  await expect(field).toBeVisible()
  await expect(page.getByText(/wants a token to open/)).toContainText('voxstrata serve at')
  await expect(page.getByRole('alert')).toHaveCount(0)
  // the same element all along
  await field.evaluate((el) => {
    ;(el as HTMLElement & { mark?: number }).mark = 1
  })
  await field.fill('b'.repeat(64))
  await field.press('Enter')
  await expect(field).toBeDisabled()
  await expect(page.getByText(/^Opening /)).toHaveCount(0)
  await expect(page.locator('form[aria-busy="true"]')).toHaveCount(1)
  await expect(page.getByRole('alert')).toContainText('refused that token')
  await expect(field).toBeEnabled()
  expect(await focused(page)).toBe('token')
  expect(await field.evaluate((el) => (el as HTMLElement & { mark?: number }).mark)).toBe(1)
  // its text is selected
  expect(await field.evaluate((el) => (el as HTMLInputElement).selectionEnd)).toBe(64)
  // the token never went in a URL
  for (const url of seen) expect(url).not.toContain('b'.repeat(64))
  await field.fill(TOKEN)
  await field.press('Enter')
  await expect(page.locator('[data-state="ready"]')).toBeVisible()
})

test('cancel_leaves_the_field_with_a_neutral_note', async ({ page }) => {
  await page.goto(`/?result=${encodeURIComponent(store)}`)
  const field = page.getByLabel(/^Token for /)
  await expect(field).toBeVisible()
  await field.press('Escape')
  await expect(page.getByText(/^Not opened: /)).toBeVisible()
  await expect(page.getByRole('alert')).toHaveCount(0)
  await expect(page.getByPlaceholder('https://…/result.zarr')).toBeVisible()
})

test('the_token_of_the_fragment_opens_the_store_and_leaves_the_address', async ({ page }) => {
  await page.goto(`/?result=${encodeURIComponent(store)}#token=${TOKEN}`)
  await expect(page.locator('[data-state="ready"]')).toBeVisible()
  expect(page.url()).not.toContain('token')
  expect(page.url()).not.toContain('#')
  // a stale token (the server began again with another): asked again, with the refusal said
  await page.evaluate(() => {
    sessionStorage.clear()
  })
  await page.goto('about:blank')
  await page.goto(`/?result=${encodeURIComponent(store)}#token=${'d'.repeat(64)}`)
  await expect(page.getByRole('alert')).toContainText('refused that token')
})
