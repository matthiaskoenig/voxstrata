// Readers by URL scheme: where a store's location is a URL whose scheme is registered here,
// `readerOf` (location.ts) reads it through the registered factory (a brick service, object
// storage); `http:` and `https:` keep zarrita's FetchStore. The factory gets the page's
// `RequestFetch`, the token of the server's origin already on its requests, and attaches none
// itself. The token of `voxstrata serve` belongs to its http(s) origins only: a registered scheme
// authenticates itself, and a URL of one has no origin, so a `#token=` is never kept for it and none
// is sent to a worker for it.
//
// Registration happens in two contexts, the page and every decode worker (voxel/bricks/pool.ts
// sends a worker the location as its string, never a reader: a factory is a function and cannot be
// posted). So a scheme is registered by a module which every reading imports: location.ts, through
// which the page (main.ts, embed.ts) and every decode worker read a store, imports `./schemes`
// (src/source/schemes.ts), where `registerReader` calls belong. A test registers in its own thread,
// which is the worker's too.
import type * as zarr from 'zarrita'
import type { RequestFetch } from './index-fetch'

/** The reader of the store at `href`, its every request through `fetch`. */
export type ReaderFactory = (href: string, fetch: RequestFetch) => zarr.AsyncReadable

/** The schemes the viewer reads itself. */
const BUILT_IN = new Set(['http:', 'https:'])

const factories = new Map<string, ReaderFactory>()

/** Registers `factory` for the URLs of `protocol` (with its colon, `'bricks+https:'`), once. */
export function registerReader(protocol: string, factory: ReaderFactory): void {
  if (!/^[a-z][a-z0-9+.-]*:$/.test(protocol)) {
    throw new Error(`the protocol ${JSON.stringify(protocol)} is a scheme and a colon, 'name:'`)
  }
  if (BUILT_IN.has(protocol)) throw new Error(`the protocol ${protocol} is read by the viewer`)
  if (factories.has(protocol)) throw new Error(`a reader of ${protocol} is registered already`)
  factories.set(protocol, factory)
}

/** The factory registered for the scheme of the absolute URL `href`, if any. */
export function readerFor(href: string): ReaderFactory | undefined {
  const scheme = /^[a-z][a-z0-9+.-]*:/i.exec(href)?.[0]
  return scheme ? factories.get(scheme.toLowerCase()) : undefined
}

/** Removes the reader of `protocol`: for a test to leave the registry as it found it. */
export function unregisterReaderForTests(protocol: string): void {
  factories.delete(protocol)
}
