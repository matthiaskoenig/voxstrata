// A store on S3-compatible object storage opens by its URL: a bucket (s3rver, scripts/s3-local.ts)
// with the CORS rule of docs/viewer.md and anonymous read, on another origin than the page. The
// viewer reads it with explicit ranges (index-fetch.ts), never a suffix range, and sends no
// Authorization header to it: no token is set for its origin.
import { expect, test } from '@playwright/test'
import { startS3Local, STORES, type S3Local } from '../scripts/s3-local'

let s3: S3Local

test.beforeAll(async () => {
  s3 = await startS3Local()
})

test.afterAll(async () => {
  await s3.close()
})

for (const name of STORES) {
  test(`a_store_on_object_storage_opens_and_draws: ${name}`, async ({ page }) => {
    const errors: string[] = []
    page.on('console', (message) => {
      // a store without vessels (a lobule's): the browser logs the 404 of their group
      const absent = message.location().url.includes('/vessels/') && /\b404\b/.test(message.text())
      if (message.type() === 'error' && !absent) errors.push(message.text())
    })
    page.on('pageerror', (error) => errors.push(String(error)))
    const sent: { url: string; range: string | undefined; authorization: string | undefined }[] = []
    page.on('request', (request) => {
      if (!request.url().startsWith(s3.url)) return
      const headers = request.headers()
      sent.push({ url: request.url(), range: headers.range, authorization: headers.authorization })
    })

    await page.goto(`/?result=${encodeURIComponent(s3.store(name))}`)
    const viewer = page.locator('.viewer')
    await expect(viewer).toHaveAttribute('data-state', 'ready', { timeout: 30_000 })
    await expect(viewer).toHaveAttribute('data-drawn', /\S/, { timeout: 30_000 })

    expect(sent.length).toBeGreaterThan(0)
    expect(sent.filter((r) => r.authorization !== undefined)).toEqual([])
    expect(sent.filter((r) => r.range?.startsWith('bytes=-'))).toEqual([])
    expect(errors).toEqual([])
  })
}

// What the rule lets a page read, from the page's origin (what the viewer's reads depend on): the
// Content-Range of a range answer and the ETag are readable only where exposed, and a suffix
// range (the viewer's fallback, index-fetch.ts) is no CORS-safelisted header, so it needs `Range`
// allowed in the preflight.
test('a_page_reads_the_exposed_headers_and_asks_a_suffix_range', async ({ page }) => {
  await page.goto('/e2e/harness/render.html')
  const url = `${s3.store('voxel-lobule')}/zarr.json`
  const read = (range: string) =>
    page.evaluate(
      async ({ url, range }) => {
        const response = await fetch(url, { headers: { range } })
        return {
          status: response.status,
          contentRange: response.headers.get('content-range'),
          etag: response.headers.get('etag'),
        }
      },
      { url, range },
    )
  const explicit = await read('bytes=0-9')
  expect(explicit.status).toBe(206)
  expect(explicit.contentRange).toMatch(/^bytes 0-9\/\d+$/)
  expect(explicit.etag).toMatch(/^"/)
  const suffix = await read('bytes=-10')
  expect(suffix.status).toBe(206)
  expect(suffix.contentRange).toMatch(/^bytes \d+-\d+\/\d+$/)
})
