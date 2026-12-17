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
