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

/** A value of the page as it changed: the value and when, ms since the epoch. */
export interface Change {
  at: number
  value: string | null
}

/**
 * Records, from now on, each change of the attribute `attribute` (or, without one, the text) of
 * the first element of the viewer that matches `selector`, as `name`: a MutationObserver in the
 * page takes each value as the page sets it, with the time (`performance.timeOrigin + now()`,
 * comparable with `Date.now()` here). So a value which stands for less than the gap between two
 * polls of Playwright is seen too, and the times are the viewer's, not the poll's. The first
 * change is the value now.
 */
export async function record(
  page: Page,
  name: string,
  selector: string,
  attribute?: string,
): Promise<void> {
  await page.evaluate(
    ({ name, selector, attribute }) => {
      const root = document.querySelector('voxstrata-viewer')?.shadowRoot ?? document
      const read = (): string | null => {
        const element = root.querySelector(selector)
        if (!element) return null
        return attribute ? element.getAttribute(attribute) : element.textContent
      }
      const changes: { at: number; value: string | null }[] = []
      const w = window as unknown as { recorded?: Record<string, typeof changes> }
      w.recorded = { ...w.recorded, [name]: changes }
      let last = read()
      changes.push({ at: performance.timeOrigin + performance.now(), value: last })
      new MutationObserver(() => {
        const value = read()
        if (value === last) return
        last = value
        changes.push({ at: performance.timeOrigin + performance.now(), value })
      }).observe(root, { subtree: true, childList: true, attributes: true, characterData: true })
    },
    { name, selector, attribute },
  )
}

/** The changes recorded as `name` so far (`record`). */
export function recorded(page: Page, name: string): Promise<Change[]> {
  return page.evaluate(
    (name) => (window as unknown as { recorded?: Record<string, Change[]> }).recorded?.[name] ?? [],
    name,
  )
}

/**
 * When the count `n` of a recorded `<n> of <total>` (a store's row) or of a number (an attribute)
 * first reached each of `counts`: undefined for one it never reached.
 */
export function reached(changes: Change[], counts: number[]): (number | undefined)[] {
  const numbers = changes.map(({ at, value }) => {
    const n = /(\d+) of \d+/.exec(value ?? '')?.[1] ?? value
    return { at, n: n === null || n === '' ? NaN : Number(n) }
  })
  return counts.map((count) => numbers.find(({ n }) => n >= count)?.at)
}
