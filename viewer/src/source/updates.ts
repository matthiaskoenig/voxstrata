// What tells the viewer that a store has more: `voxstrata serve` pushes its stores' and runs'
// changes as Server-Sent Events (docs/serve.md, `serve-1` of docs/contracts.md), read here with
// `fetch` and a stream reader, never `EventSource`, so that a header can carry the token; any other
// host is polled, as a store written by a run on a file server always was.
import type { serve1, ServeMessage } from '@voxstrata/contract'
import type { RequestFetch } from './index-fetch'
import { openResult } from './open'
import type { ResultSource } from './types'

type RunRecord = serve1.RunRecord
type StoreEntry = serve1.StoreEntry

/** How far a store is, as the viewer is told: `failed` and `stopped` are final too. */
export interface Update {
  /** The output times written so far. */
  written: number
  state: 'running' | 'done' | 'failed' | 'stopped'
}

export interface Updates {
  /**
   * Calls `fn` with each update, and at once with the last one if there is one; returns its
   * removal.
   */
  subscribe(fn: (u: Update) => void): () => void
  /** Ends the updates (and their requests); no `fn` is called after it. */
  close(): void
}

/** The server a store is on: its base URL, the store's path in its listing and its generation. */
export interface ServerRef {
  /** The URL of the server's root, without a trailing slash. */
  base: string
  /** The `path` of the store's entry in `/api/stores`. */
  store: string
  /** The generation in the href; undefined for an href of the form `<base>/stores/<path>/...`. */
  generation?: string
}

/** The back-off of a dropped stream, ms: each step once, the last again and again. */
export const RECONNECT_DELAYS = [1000, 2000, 4000, 8000, 16000, 30000]

/** How long `serverOf` waits for `/api`, ms. */
const PROBE_MS = 3000

/** The updates of a source: a list of subscribers which keeps the last update. */
class Channel implements Updates {
  private readonly listeners = new Set<(u: Update) => void>()
  private last: Update | undefined
  private ended = false
  private readonly onClose: () => void

  constructor(onClose: () => void = () => undefined) {
    this.onClose = onClose
  }

  /** Whether `close` was called. */
  isClosed(): boolean {
    return this.ended
  }

  emit(update: Update): void {
    if (this.ended) return
    this.last = update
    for (const fn of [...this.listeners]) fn(update)
  }

  subscribe(fn: (u: Update) => void): () => void {
    if (this.ended) return () => undefined
    this.listeners.add(fn)
    if (this.last) fn(this.last)
    return () => {
      this.listeners.delete(fn)
    }
  }

  close(): void {
    if (this.ended) return
    this.ended = true
    this.listeners.clear()
    this.onClose()
  }
}

/** The source's output times are all written. */
function finished(source: ResultSource): boolean {
  if (source.written() >= source.times.length) return true
  return source.kind === 'voxel'
    ? source.complete()
    : source.kind === 'store' && source.meta.complete
}

/** No updates at all: a source which grows by itself (a run in the browser) has none to tell. */
function silentUpdates(): Updates {
  return new Channel()
}

/**
 * The polling of a host which is no server: `source.refresh()` every `ms` until the store is
 * complete, each time followed by an update. A complete store gets its one `done` and no request.
 * `refresh` is what is called to look (default `source.refresh()`).
 */
export function pollUpdates(
  source: ResultSource,
  ms = 5000,
  refresh: () => Promise<void> = () => source.refresh(),
): Updates {
  let timer: ReturnType<typeof setTimeout> | undefined
  const channel = new Channel(() => {
    clearTimeout(timer)
  })
  const report = (): boolean => {
    const done = finished(source)
    channel.emit({ written: source.written(), state: done ? 'done' : 'running' })
    return done
  }
  const next = (): void => {
    timer = setTimeout(() => {
      void refresh().then(
        () => {
          if (!channel.isClosed() && !report()) next()
        },
        () => {
          // a refresh which failed is tried again; its error is the caller's to show
          if (!channel.isClosed()) next()
        },
      )
    }, ms)
  }
  if (finished(source)) queueMicrotask(report)
  else next()
  return channel
}

/** The forms of a store's href: `<base>/g/<generation>/stores/<path>/result.zarr`, or without. */
const HREF_GENERATION = /^(.*?)\/g\/([0-9a-f]{12})\/stores\/(.+)\/result\.zarr\/?$/
const HREF_PLAIN = /^(.*?)\/stores\/(.+)\/result\.zarr\/?$/

function parseHref(href: string): ServerRef | undefined {
  let url: URL
  try {
    url = new URL(href, (globalThis as { location?: Location }).location?.href)
  } catch {
    return undefined
  }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') return undefined
  const prefix = url.origin
  const generation = HREF_GENERATION.exec(url.pathname)
  const plain = generation ? undefined : HREF_PLAIN.exec(url.pathname)
  const found = generation ?? plain
  if (!found) return undefined
  const store = (generation ? found[3] : found[2]) ?? ''
  let path: string
  try {
    path = store.split('/').map(decodeURIComponent).join('/')
  } catch {
    return undefined
  }
  const ref: ServerRef = { base: prefix + (found[1] ?? ''), store: path }
  if (generation?.[2]) ref.generation = generation[2]
  return ref
}

/**
 * The server `href` is a store of: `GET <base>/api` names it `serve-1`. Undefined for any other
 * host or address (an HTML 404, a CORS error, JSON of another kind, no answer in 3 s), without an
 * error.
 */
export async function serverOf(href: string, fetch: RequestFetch): Promise<ServerRef | undefined> {
  const ref = parseHref(href)
  if (!ref) return undefined
  const stop = new AbortController()
  const timer = setTimeout(() => {
    stop.abort()
  }, PROBE_MS)
  try {
    const response = await fetch(
      new Request(`${ref.base}/api`, {
        headers: { accept: 'application/json' },
        signal: stop.signal,
      }),
    )
    if (!response.ok) return undefined
    const info = (await response.json()) as Partial<ServeMessage> & { format?: unknown }
    return info.type === 'info' && info.format === 'serve-1' ? ref : undefined
  } catch {
    return undefined
  } finally {
    clearTimeout(timer)
  }
}

export interface ServerUpdatesOptions {
  /** The back-off of a dropped stream, ms (default `RECONNECT_DELAYS`), the last one repeated. */
  delays?: readonly number[]
  /** What looks for new times (default `source.refresh()`); a rejection is not fatal. */
  refresh?: () => Promise<void>
  /**
   * Opens the store at `href` (absolute) again, once its generation changed; the source it
   * returns is the one the updates follow from then on (default `openResult` with `fetch`).
   */
  reopen?: (href: string) => Promise<ResultSource>
}

/** An answer of the server which says the store's files are those of another generation. */
const GONE = 410

/**
 * The updates of the store `server.store` as `/api/events` pushes them. A `store` event which
 * raises `written` makes the source refresh, then an update follows. A new generation (an event's,
 * or a 410 on a read under the old one) relists `/api/stores`, reopens the source on the entry's
 * href and restarts `written` at the entry's. A store `failed`, or a run of it `failed` or
 * `stopped`, ends the updates with that state. A stream the server ends is read again after the
 * back-off, and its snapshot with one refresh catches up with what came in between.
 */
export function serverUpdates(
  server: ServerRef,
  source: ResultSource,
  fetch: RequestFetch,
  options: ServerUpdatesOptions = {},
): Updates {
  const delays = options.delays?.length ? options.delays : RECONNECT_DELAYS
  const reopen =
    options.reopen ?? ((href: string): Promise<ResultSource> => openResult(href, { fetch }))
  const stop = new AbortController()
  const channel = new Channel(() => {
    stop.abort()
  })
  let current = source
  let generation = server.generation
  // the most written seen in this generation
  let seen = source.written()
  let emitted = source.written()
  let catchUp = false

  const refresh = (): Promise<void> => (options.refresh ?? (() => current.refresh()))()
  const finish = (update: Update): void => {
    channel.emit(update)
    channel.close()
  }
  const emit = (written: number, state: Update['state']): void => {
    if (written > emitted || state !== 'running') {
      emitted = Math.max(emitted, written)
      channel.emit({ written: emitted, state })
    }
  }
  const getJson = async (path: string): Promise<ServeMessage> => {
    const response = await fetch(new Request(server.base + path, { signal: stop.signal }))
    if (!response.ok) throw new Error(`${path}: ${String(response.status)}`)
    return (await response.json()) as ServeMessage
  }
  /** Whether the files under the generation we hold are gone (410). */
  const gone = async (): Promise<boolean> => {
    if (!generation) return false
    try {
      const probe = await fetch(
        new Request(`${server.base}/g/${generation}/stores/${server.store}/result.zarr/zarr.json`, {
          signal: stop.signal,
        }),
      )
      void probe.body?.cancel().catch(() => undefined)
      return probe.status === GONE
    } catch {
      return false
    }
  }
  /** Relists the stores and reopens on the entry's href: `written` restarts at the entry's. */
  const newGeneration = async (): Promise<void> => {
    const listing = await getJson('/api/stores')
    if (listing.type !== 'stores') return
    const entry = listing.stores.find((s) => s.path === server.store)
    if (!entry) return
    generation = entry.generation
    seen = entry.written
    emitted = -1
    if (entry.state === 'failed') {
      finish({ written: entry.written, state: 'failed' })
      return
    }
    current = await reopen(`${server.base}/${entry.href}`)
    settle(entry)
  }
  /** Reports an entry of the generation held: an update, and the end if it is final. */
  const settle = (entry: StoreEntry): void => {
    if (entry.state === 'failed') finish({ written: seen, state: 'failed' })
    else if (entry.state === 'done')
      finish({ written: Math.max(seen, entry.written), state: 'done' })
    else emit(seen, 'running')
  }
  const onStore = async (entry: StoreEntry): Promise<void> => {
    if (entry.path !== server.store) return
    if (entry.generation !== generation) {
      await newGeneration()
      return
    }
    if (entry.state === 'failed') {
      finish({ written: seen, state: 'failed' })
      return
    }
    const before = seen
    const grew = entry.written > seen
    seen = Math.max(seen, entry.written)
    if (grew || catchUp || entry.state === 'done') {
      catchUp = false
      try {
        await refresh()
      } catch {
        // a read of a generation made again fails with 410: its successor is the entry's
        if (await gone()) {
          await newGeneration()
          return
        }
        // else the next event reads again
        seen = before
        return
      }
    }
    settle(entry)
  }
  const onRun = (run: RunRecord): void => {
    if (run.store !== server.store) return
    if (run.state === 'stopped' || run.state === 'failed') {
      finish({ written: Math.max(seen, 0), state: run.state })
    }
  }
  const onMessage = async (message: ServeMessage): Promise<void> => {
    if (message.type === 'store') await onStore(message)
    else if (message.type === 'run') onRun(message)
  }

  /** Reads one connection to its end; true if it delivered a message. */
  const connect = async (): Promise<boolean> => {
    const response = await fetch(
      new Request(`${server.base}/api/events`, {
        headers: { accept: 'text/event-stream' },
        signal: stop.signal,
      }),
    )
    if (!response.ok || !response.body) {
      void response.body?.cancel().catch(() => undefined)
      throw new Error(`events: ${String(response.status)}`)
    }
    catchUp = true
    const reader = response.body.getReader()
    const decoder = new TextDecoder()
    let buffer = ''
    let got = false
    for (;;) {
      const { done, value } = await reader.read()
      if (done) return got
      buffer += decoder.decode(value, { stream: true }).replace(/\r\n?/g, '\n')
      for (let end = buffer.indexOf('\n\n'); end >= 0; end = buffer.indexOf('\n\n')) {
        const frame = buffer.slice(0, end)
        buffer = buffer.slice(end + 2)
        const data = frame
          .split('\n')
          .filter((line) => line.startsWith('data:'))
          .map((line) => line.slice(5).replace(/^ /, ''))
          .join('\n')
        if (!data) continue
        got = true
        let message: ServeMessage
        try {
          message = JSON.parse(data) as ServeMessage
        } catch {
          continue
        }
        await onMessage(message)
        if (channel.isClosed()) {
          void reader.cancel().catch(() => undefined)
          return got
        }
      }
    }
  }

  const run = async (): Promise<void> => {
    let attempt = 0
    while (!channel.isClosed()) {
      try {
        if (await connect()) attempt = 0
      } catch {
        if (channel.isClosed()) return
      }
      if (channel.isClosed()) return
      const wait = delays[Math.min(attempt, delays.length - 1)] ?? 1000
      attempt++
      await new Promise<void>((resolve) => {
        const timer = setTimeout(resolve, wait)
        stop.signal.addEventListener('abort', () => {
          clearTimeout(timer)
          resolve()
        })
      })
    }
  }
  void run()
  return channel
}

/**
 * The updates of `source`: the server's if its store is on one, else a source which grows by itself
 * has none to tell (a run in the browser), else polling. `fetch` carries every request of the
 * server, the token with it.
 */
export async function updatesFor(
  source: ResultSource,
  fetch: RequestFetch,
  options: ServerUpdatesOptions & { pollMs?: number } = {},
): Promise<Updates> {
  const server = await serverOf(source.href, fetch)
  if (server) return serverUpdates(server, source, fetch, options)
  if (source.kind === 'live') return silentUpdates()
  return pollUpdates(source, options.pollMs, options.refresh)
}
