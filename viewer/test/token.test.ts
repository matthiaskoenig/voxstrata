// The token of `voxstrata serve` (src/source/token.ts): in a header of its origin only, never in a
// URL or in `localStorage`; a refusal asks once, and nothing is asked again on its own.
import { readFile } from 'node:fs/promises'
import { createServer, type Server } from 'node:http'
import type { AddressInfo } from 'node:net'
import { join } from 'node:path'
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, test, vi } from 'vitest'
import type { RequestFetch } from '../src/source/index-fetch'
import { openResult } from '../src/source/open'
import {
  setToken,
  takeFragmentToken,
  TokenRefused,
  tokenFor,
  withToken,
  type PageAddress,
} from '../src/source/token'
import { openCurrent, serverOf } from '../src/source/updates'
import { goldenDir } from './golden'

const TOKEN = 'a'.repeat(64)
const plain: RequestFetch = (request) => fetch(request)

/** A `sessionStorage` which is a map. */
function memoryStorage(): Storage {
  const map = new Map<string, string>()
  return {
    get length() {
      return map.size
    },
    clear: () => {
      map.clear()
    },
    getItem: (k: string) => map.get(k) ?? null,
    key: (i: number) => [...map.keys()][i] ?? null,
    removeItem: (k: string) => void map.delete(k),
    setItem: (k: string, v: string) => void map.set(k, v),
  }
}

let session: Storage
let local: Storage
beforeEach(() => {
  session = memoryStorage()
  local = memoryStorage()
  vi.stubGlobal('sessionStorage', session)
  vi.stubGlobal('localStorage', local)
})
afterEach(() => {
  vi.unstubAllGlobals()
})

/** A server of the golden store which wants `Bearer <TOKEN>` as `voxstrata serve` does. */
let server: Server
let base: string
let seen: { url: string; authorization: string | null }[]
beforeAll(async () => {
  const root = join(goldenDir('fem-2d-lobule'), 'result.zarr')
  server = createServer((req, res) => {
    const url = req.url ?? '/'
    seen.push({ url, authorization: req.headers.authorization ?? null })
    if (req.headers.authorization !== `Bearer ${TOKEN}`) {
      res.writeHead(401, { 'www-authenticate': 'Bearer realm="voxstrata serve"' }).end('no')
      return
    }
    readFile(join(root, url.replace(/^\/stores\/x\/result\.zarr/, '')))
      .then((bytes) => res.writeHead(200).end(bytes))
      .catch(() => res.writeHead(404).end())
  })
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  base = `http://127.0.0.1:${String((server.address() as AddressInfo).port)}`
})
afterAll(async () => {
  await new Promise((resolve) => server.close(resolve))
})
beforeEach(() => {
  seen = []
})

describe('the token', () => {
  test('the_token_goes_in_a_header_of_its_origin_only', async () => {
    setToken(base, TOKEN)
    const calls: Request[] = []
    const record: RequestFetch = (request) => {
      calls.push(request)
      return Promise.resolve(new Response('ok'))
    }
    const wrapped = withToken(record)
    await wrapped(new Request(`${base}/api`))
    await wrapped(new Request('http://127.0.0.2:1/api'))
    expect(calls[0]?.headers.get('authorization')).toBe(`Bearer ${TOKEN}`)
    expect(calls[1]?.headers.has('authorization')).toBe(false)
    for (const call of calls) expect(call.url).not.toContain(TOKEN)
    expect(tokenFor(base)).toBe(TOKEN)
    expect(tokenFor('http://127.0.0.2:1')).toBeUndefined()
  })

  test('a_refused_token_asks_once', async () => {
    const opened = openResult(`${base}/stores/x/result.zarr`)
    await expect(opened).rejects.toBeInstanceOf(TokenRefused)
    await expect(opened).rejects.toMatchObject({ origin: base })
    // one read of the root, no HEAD, no second try, no probe of /api
    expect(seen.map((s) => s.url)).toEqual(['/stores/x/result.zarr/zarr.json'])
    seen = []
    await expect(openCurrent(`${base}/stores/x/result.zarr`, plain)).rejects.toBeInstanceOf(
      TokenRefused,
    )
    expect(seen).toHaveLength(1)
    seen = []
    await expect(serverOf(`${base}/stores/x/result.zarr`, plain)).rejects.toBeInstanceOf(
      TokenRefused,
    )
    expect(seen).toHaveLength(1)
    // a wrong token is refused the same way, and is sent in a header only
    setToken(base, 'b'.repeat(64))
    seen = []
    await expect(openResult(`${base}/stores/x/result.zarr`)).rejects.toBeInstanceOf(TokenRefused)
    expect(seen).toHaveLength(1)
    expect(seen[0]?.url).not.toContain('b'.repeat(64))
  })

  test('a_store_opens_with_its_token', async () => {
    setToken(base, TOKEN)
    const source = await openResult(`${base}/stores/x/result.zarr`)
    expect(source.kind).toBe('store')
    expect(seen.length).toBeGreaterThan(0)
    for (const request of seen) {
      expect(request.authorization).toBe(`Bearer ${TOKEN}`)
      expect(request.url).not.toContain(TOKEN)
    }
  })

  test('a_401_of_another_server_is_no_token_request', async () => {
    const other: RequestFetch = () => Promise.resolve(new Response('no', { status: 401 }))
    const response = await withToken(other)(new Request(`${base}/api`))
    expect(response.status).toBe(401)
  })

  test('the_fragment_token_is_kept_and_removed', () => {
    const replaced: string[] = []
    const page = (hash: string): PageAddress => ({
      location: { href: '', hash, pathname: '/app/', search: `?store=${base}/` },
      history: { replaceState: (_s, _t, url) => void replaced.push(String(url)) },
    })
    takeFragmentToken(page(`#token=${TOKEN}`), `${base}/`)
    expect(tokenFor(base)).toBe(TOKEN)
    expect(replaced).toEqual([`/app/?store=${base}/`])
    // other fragment parameters stay
    takeFragmentToken(page(`#a=1&token=${TOKEN}`), `${base}/`)
    expect(replaced[1]).toBe(`/app/?store=${base}/#a=1`)
    // no store URL, no origin to keep it for: dropped, and removed from the address
    session.clear()
    takeFragmentToken(page(`#token=${TOKEN}`), undefined)
    expect(tokenFor(base)).toBeUndefined()
    expect(replaced[2]).toBe(`/app/?store=${base}/`)
  })

  test('the_token_never_reaches_local_storage', () => {
    setToken(base, TOKEN)
    expect(local.length).toBe(0)
    expect(session.getItem(`voxstrata-token:${base}`)).toBe(TOKEN)
  })
})
