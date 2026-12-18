// The token of `voxstrata serve` (docs/serve.md): the server wants `Authorization: Bearer <token>`
// on every request unless it was started with `--no-token`. The viewer keeps one token per origin
// for the session (`sessionStorage`, never `localStorage`) and sends it in that header only, never
// in a URL. A decoding worker has no `sessionStorage`: it is given the token in the message that
// opens its reader (`setToken` there keeps it in memory).
import type { RequestFetch } from './index-fetch'

/** The key of an origin's token in `sessionStorage`. */
const KEY = 'voxstrata-token:'

/** The tokens held in memory, where there is no `sessionStorage` (a worker). */
const held = new Map<string, string>()

/** What the server's 401 says of itself. */
const REALM = 'Bearer realm="voxstrata serve"'

/** The server refused the request: it wants a token, or not this one. */
export class TokenRefused extends Error {
  readonly origin: string

  constructor(origin: string) {
    super(`the server at ${origin} wants a token, or refused the one given`)
    this.name = 'TokenRefused'
    this.origin = origin
  }
}

function session(): Storage | undefined {
  try {
    return (globalThis as { sessionStorage?: Storage }).sessionStorage
  } catch {
    return undefined
  }
}

/** The token of `origin` (`http://127.0.0.1:8787`), if there is one. */
export function tokenFor(origin: string): string | undefined {
  // a URL of a registered scheme has no origin: it has no token (readers.ts)
  if (origin === 'null') return undefined
  try {
    const stored = session()?.getItem(KEY + origin)
    if (stored) return stored
  } catch {
    // a page which may not read its storage keeps its tokens in memory
  }
  return held.get(origin)
}

/** Keeps `token` for `origin`, for the session. */
export function setToken(origin: string, token: string): void {
  if (origin === 'null') return
  try {
    const storage = session()
    if (storage) {
      storage.setItem(KEY + origin, token)
      return
    }
  } catch {
    // memory is enough
  }
  held.set(origin, token)
}

/** The origin of `url` (absolute, or relative to the page), or undefined where it has none. */
export function originOf(url: string): string | undefined {
  try {
    const base = (globalThis as { location?: Location }).location?.href
    const origin = new URL(url, base).origin
    return origin === 'null' ? undefined : origin
  } catch {
    return undefined
  }
}

/**
 * `fetch` with the token of the request's origin in an `Authorization` header (none to another
 * origin, none in the URL), and a 401 of `voxstrata serve` as `TokenRefused`: nothing is asked
 * again on it.
 */
export function withToken(fetch: RequestFetch): RequestFetch {
  return async (request) => {
    const origin = new URL(request.url).origin
    const token = tokenFor(origin)
    let sent = request
    if (token && !request.headers.has('authorization')) {
      const headers = new Headers(request.headers)
      headers.set('authorization', `Bearer ${token}`)
      // a redirect would carry the header to another origin: it is an error instead
      sent = new Request(request, { headers, redirect: 'error' })
    }
    const response = await fetch(sent)
    if (response.status === 401 && response.headers.get('www-authenticate') === REALM) {
      void response.body?.cancel().catch(() => undefined)
      throw new TokenRefused(origin)
    }
    return response
  }
}

/** What the page's address and history are, for `takeFragmentToken`. */
export interface PageAddress {
  location: Pick<Location, 'href' | 'hash' | 'pathname' | 'search'>
  history: Pick<History, 'replaceState'>
}

/**
 * The token of the fragment (`#token=<hex>`, as `voxstrata serve` prints it): kept for the origin
 * of `store` (the URL the page opens) and removed from the address bar. Called before any request
 * is made. The token is dropped where the page opens no store of a URL.
 */
export function takeFragmentToken(page: PageAddress, store: string | null | undefined): void {
  const fragment = new URLSearchParams(page.location.hash.replace(/^#/, ''))
  const token = fragment.get('token')
  if (token === null) return
  fragment.delete('token')
  const origin = store ? originOf(store) : undefined
  if (token && origin) setToken(origin, token)
  const rest = fragment.toString()
  page.history.replaceState(
    null,
    '',
    page.location.pathname + page.location.search + (rest ? `#${rest}` : ''),
  )
}

/**
 * The address of a file of a store for a link of the page: `url` where its origin has no token, else
 * `#`: a navigation sends no header, so the server would answer its 401 page. The page's own click
 * fetches the bytes with the header and offers them as a blob.
 */
export function linkTo(url: string | undefined): string {
  if (!url) return '#'
  const origin = originOf(url)
  return origin && tokenFor(origin) ? '#' : url
}
