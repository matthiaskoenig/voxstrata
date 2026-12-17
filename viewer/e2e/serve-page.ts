// The page of a server's stores and runs (`?store=`), for e2e/serve.spec.ts and
// e2e/serve-real.spec.ts: the list opened with a token, and its rows.
import { expect, type Locator, type Page } from '@playwright/test'

/** Opens the list of the server at `base` with `token` in the fragment, as the server prints it. */
export async function openServer(page: Page, base: string, token: string): Promise<void> {
  await page.goto(`/?store=${encodeURIComponent(`${base}/`)}#token=${token}`)
  await expect(page.locator('[data-server-state="live"]')).toBeVisible()
}

/** The row of the store at `path`. */
export const storeRow = (page: Page, path: string): Locator =>
  page.locator(`li.store[data-path="${path}"]`)

/** The row of the run into `out`. */
export const runRow = (page: Page, out: string): Locator =>
  page.locator('li.run').filter({ has: page.getByText(out, { exact: true }) })
