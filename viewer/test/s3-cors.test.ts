// The CORS rule of docs/viewer.md for a bucket on S3 or R2 is the one the e2e test of a store on
// object storage runs against (scripts/s3-local.ts), and it allows what the viewer's reads need.
// The viewer's page of the docs is in the simulator's checkout: without it, the tests of the docs
// are skipped.
import { existsSync, readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'
import { CORS_RULE, corsXml } from '../scripts/s3-local'

const DOCS = fileURLToPath(new URL('../../docs/viewer.md', import.meta.url))

describe('the CORS rule of a bucket', () => {
  const docs = existsSync(DOCS) ? readFileSync(DOCS, 'utf8') : undefined
  const jsonBlocks = (): unknown[] =>
    [...(docs ?? '').matchAll(/```json\n([\s\S]*?)```/g)].map(
      (m) => JSON.parse(m[1] ?? '') as unknown,
    )
  const count = (json: unknown): number =>
    jsonBlocks().filter((b) => JSON.stringify(b) === JSON.stringify(json)).length

  it.skipIf(!docs)('is_the_json_of_the_docs', () => {
    expect(count(CORS_RULE)).toBe(1)
  })

  it.skipIf(!docs)('is_the_array_of_the_r2_dashboard_in_the_docs', () => {
    expect(count(CORS_RULE.CORSRules)).toBe(1)
  })

  it('allows_what_the_viewer_reads', () => {
    const [rule] = CORS_RULE.CORSRules
    expect(rule?.AllowedMethods).toEqual(expect.arrayContaining(['GET', 'HEAD']))
    expect(rule?.AllowedHeaders).toContain('Range')
    // index-fetch.ts reads these from a response
    expect(rule?.ExposeHeaders).toEqual(
      expect.arrayContaining(['Content-Range', 'Content-Length', 'Content-Encoding', 'ETag']),
    )
  })

  it('is_given_to_the_server_as_xml', () => {
    expect(corsXml()).toContain('<ExposeHeader>Content-Range</ExposeHeader>')
    expect(corsXml()).toContain('<AllowedMethod>HEAD</AllowedMethod>')
  })
})
