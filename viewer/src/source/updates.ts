// What tells the viewer that a store has more: `voxstrata serve` pushes its stores' and runs'
// changes as Server-Sent Events (docs/serve.md, `serve-1` of docs/contracts.md), read here with
// `fetch` and a stream reader, never `EventSource`, so that a header can carry the token; any other
// host is polled, as a store written by a run on a file server always was.
import type { serve1, ServeMessage } from '@voxstrata/contract'
import type { RequestFetch } from './index-fetch'
import { openResult } from './open'
import { TokenRefused, withToken } from './token'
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

/** Updates which their source tells itself: `emit` gives each subscriber the update. */
export interface UpdateChannel extends Updates {
  emit(update: Update): void
}

/**
 * The updates a source tells itself (a run in the browser, as its worker posts them); `onClose` is
 * called once with `close`.
 */
export function updateChannel(onClose?: () => void): UpdateChannel {
  return new Channel(onClose)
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
  onError?: (e: unknown) => void,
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
        (e: unknown) => {
          // a refresh which failed is tried again; its error is the caller's to show
          onError?.(e)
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

/** `href` as an absolute URL (relative to the page in a browser). */
function absolute(href: string): URL {
  return new URL(href, (globalThis as { location?: Location }).location?.href)
}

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
export async function serverOf(
  href: string,
  plain: RequestFetch,
  timeoutMs = PROBE_MS,
): Promise<ServerRef | undefined> {
  const fetch = withToken(plain)
  const ref = parseHref(href)
  if (!ref) return undefined
  const stop = new AbortController()
  let timer: ReturnType<typeof setTimeout> | undefined
  const late = new Promise<undefined>((resolve) => {
    timer = setTimeout(() => {
      stop.abort()
      resolve(undefined)
    }, timeoutMs)
  })
  const read = async (): Promise<ServerRef | undefined> => {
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
    } catch (error) {
      // a server which wants a token is a server: the viewer asks for it
      if (error instanceof TokenRefused) throw error
      return undefined
    }
  }
  try {
    // a fetch which does not end with its signal does not hold the viewer either
    return await Promise.race([read(), late])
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
   * Told of a refresh which failed and is not one of a generation made again; of the reads between
   * two connections only the second which fails in a row, as `<origin> cannot be reached; trying
   * again.` (a server which restarts is down for the first).
   */
  onError?: (e: unknown) => void
  /**
   * Opens the store at `href` (absolute) again, once its generation changed; the source it
   * returns is the one the updates follow from then on (default `openResult` with `fetch`).
   */
  reopen?: (href: string) => Promise<ResultSource>
  /** Told of the source opened again, once the updates follow it. */
  onReopen?: (source: ResultSource) => void
  /** A stream with no byte for this long (ms) is dropped and read again (default 45 s). */
  idleMs?: number
  /** How long a store which failed waits for its run's last state (ms, default 1000). */
  runWaitMs?: number
  /** How long a request of the server's JSON or a probe of the store may take (ms, default 10 s). */
  requestMs?: number
}

/**
 * Reads an event stream of the server to its end: each frame's `data:` lines, joined, as a
 * message to `onMessage` (a frame that is no JSON is skipped), until it returns true, when the
 * stream is cancelled. `beforeRead` is called before each read (an idle timer). CRLF and CR end a
 * line too. True if a frame with data came.
 */
export async function readEvents(
  body: ReadableStream<Uint8Array>,
  handlers: {
    onMessage: (message: ServeMessage) => Promise<boolean> | boolean
    beforeRead?: () => void
  },
): Promise<boolean> {
  const reader = body.getReader()
  const decoder = new TextDecoder()
  let buffer = ''
  let got = false
  for (;;) {
    handlers.beforeRead?.()
    const { done, value } = await reader.read()
    if (done) return got
    buffer += decoder.decode(value, { stream: true })
    // a CR at the end may be the first half of a CRLF
    buffer = buffer.replace(/\r\n/g, '\n').replace(/\r(?!$)/g, '\n')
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
      if (await handlers.onMessage(message)) {
        void reader.cancel().catch(() => undefined)
        return got
      }
    }
  }
}

/** An answer of the server which says the store's files are those of another generation. */
const GONE = 410

/** The server sends a keep-alive comment every 15 s: three missed are a dead connection. */
const IDLE_MS = 45000

/** How long a request of the server's JSON or a probe of the store may take, ms. */
const REQUEST_MS = 10000

/** The run of a store as its records say: the newest by the time of its last state. */
function newestRun(runs: Iterable<RunRecord>): RunRecord | undefined {
  let best: RunRecord | undefined
  let bestAt = -Infinity
  for (const run of runs) {
    const at = Date.parse(run.states.at(-1)?.at ?? '')
    const time = Number.isNaN(at) ? -Infinity : at
    if (!best || time >= bestAt) {
      best = run
      bestAt = time
    }
  }
  return best
}

/**
 * The updates of the store `server.store` as `/api/events` pushes them. A `store` event which
 * raises `written` makes the source refresh, then an update follows. A new generation (an event's,
 * or a 410 on a read under the old one) relists `/api/stores`, reopens the source on the entry's
 * href and restarts `written` at the entry's. A store `failed` (it vanished or its run ended
 * short) or missing from the listing ends the updates as `failed`, or `stopped` where the newest
 * run of the store was stopped: the run records only give that reason, they do not end anything
 * (the snapshot of a connect holds every record the server ever kept). A stream the server ends,
 * which is silent for too long or which cannot be opened is read again after the back-off, and its
 * snapshot with one refresh and one listing catches up with what came in between. Between two
 * connections the store is refreshed once, before the back-off's wait: where the events never come
 * (a proxy which refuses or buffers them), the store is polled at the back-off's rate.
 */
export function serverUpdates(
  server: ServerRef,
  source: ResultSource,
  plain: RequestFetch,
  options: ServerUpdatesOptions = {},
): Updates {
  const fetch = withToken(plain)
  const delays = options.delays?.length ? options.delays : RECONNECT_DELAYS
  const reopen =
    options.reopen ?? ((href: string): Promise<ResultSource> => openResult(href, { fetch }))
  const idleMs = options.idleMs ?? IDLE_MS
  const runWaitMs = options.runWaitMs ?? 1000
  const requestMs = options.requestMs ?? REQUEST_MS
  const stop = new AbortController()
  let waiting: ReturnType<typeof setTimeout> | undefined
  const channel = new Channel(() => {
    clearTimeout(waiting)
    stop.abort()
  })
  let current = source
  let generation = server.generation
  // where the files of the generation held are
  let held = source.href
  // the most written seen in this generation
  let seen = source.written()
  let emitted = source.written()
  let catchUp = false
  // the connections started: after the first, the store may have changed while none was open
  let started = 0
  // the records of the runs of the store, by id
  const runs = new Map<string, RunRecord>()
  // the store failed and its run's last state is awaited
  let failedAt: number | undefined
  // the reads between two connections which failed in a row
  let pollsFailed = 0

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
  /**
   * `read` with a signal which aborts with the updates or after `requestMs`: a request which hangs
   * does not hold the updates (a fetch which ignores its signal neither).
   */
  const timed = async <T>(read: (signal: AbortSignal) => Promise<T>): Promise<T> => {
    const request = new AbortController()
    const abort = (): void => {
      request.abort()
    }
    stop.signal.addEventListener('abort', abort, { once: true })
    let timer: ReturnType<typeof setTimeout> | undefined
    const late = new Promise<never>((_, reject) => {
      timer = setTimeout(() => {
        abort()
        reject(new Error(`no answer in ${String(requestMs)} ms`))
      }, requestMs)
    })
    try {
      return await Promise.race([read(request.signal), late])
    } finally {
      clearTimeout(timer)
      stop.signal.removeEventListener('abort', abort)
    }
  }
  const getJson = (path: string): Promise<ServeMessage> =>
    timed(async (signal) => {
      const response = await fetch(
        new Request(server.base + path, { headers: { accept: 'application/json' }, signal }),
      )
      if (!response.ok) throw new Error(`${path}: ${String(response.status)}`)
      return (await response.json()) as ServeMessage
    })
  /** Whether the files under the generation we hold are gone (410). */
  const gone = async (): Promise<boolean> => {
    try {
      return await timed(async (signal) => {
        const probe = await fetch(
          new Request(new URL('zarr.json', absolute(held.endsWith('/') ? held : `${held}/`)), {
            signal,
          }),
        )
        void probe.body?.cancel().catch(() => undefined)
        return probe.status === GONE
      })
    } catch {
      return false
    }
  }
  const remember = (run: RunRecord): void => {
    if (run.store === server.store) runs.set(run.id, run)
  }
  const reasonEnds = (run: RunRecord | undefined): Update['state'] | undefined => {
    if (!run) return 'failed'
    if (run.state === 'stopped') return 'stopped'
    if (run.state === 'starting' || run.state === 'running') return undefined
    return 'failed'
  }
  /**
   * The store failed: it ends as `failed`, or `stopped` as its run's record says. The run's last
   * event follows the store's, so a run still going is awaited for `runWaitMs`.
   */
  const storeFailed = async (): Promise<void> => {
    if (failedAt !== undefined || channel.isClosed()) return
    if (runs.size === 0) {
      try {
        const all = await getJson('/api/runs')
        if (all.type === 'runs') for (const run of all.runs) remember(run)
      } catch {
        // the reason is the run's, a store which failed is failed without it
      }
    }
    const written = seen
    const state = reasonEnds(newestRun(runs.values()))
    if (state) {
      finish({ written, state })
      return
    }
    failedAt = written
    waiting = setTimeout(() => {
      finish({ written, state: 'failed' })
    }, runWaitMs)
  }
  const onRun = (run: RunRecord): void => {
    remember(run)
    if (failedAt === undefined || run.store !== server.store) return
    const state = reasonEnds(newestRun(runs.values()))
    if (state) finish({ written: failedAt, state })
  }
  /** Relists the stores and reopens on the entry's href: `written` restarts at the entry's. */
  const newGeneration = async (): Promise<void> => {
    const listing = await getJson('/api/stores')
    if (listing.type !== 'stores') throw new Error('/api/stores: not a listing')
    const entry = listing.stores.find((s) => s.path === server.store)
    if (!entry) {
      await storeFailed()
      return
    }
    if (entry.state === 'failed') {
      seen = entry.written
      await storeFailed()
      return
    }
    const href = `${server.base}/${entry.href}`
    const next = await reopen(href)
    if (channel.isClosed()) {
      // the viewer is gone: a store opened for it is closed
      if (next.kind === 'voxel') next.close()
      return
    }
    generation = entry.generation
    held = href
    current = next
    seen = entry.written
    emitted = -1
    runs.clear()
    options.onReopen?.(next)
    settle(entry)
  }
  /** Reports an entry of the generation held: an update, and the end if it is done. */
  const settle = (entry: StoreEntry): void => {
    if (entry.state === 'done') finish({ written: Math.max(seen, entry.written), state: 'done' })
    else emit(seen, 'running')
  }
  const onStore = async (entry: StoreEntry): Promise<void> => {
    if (entry.path !== server.store) return
    if (entry.generation !== generation) {
      await newGeneration()
      return
    }
    if (entry.state === 'failed') {
      seen = Math.max(seen, entry.written)
      await storeFailed()
      return
    }
    const before = seen
    const grew = entry.written > seen
    seen = Math.max(seen, entry.written)
    if (grew || catchUp || entry.state === 'done') {
      catchUp = false
      try {
        await refresh()
      } catch (e) {
        // a read of a generation made again fails with 410: its successor is the entry's
        if (await gone()) {
          await newGeneration()
          return
        }
        // else the next event reads again
        seen = before
        options.onError?.(e)
        return
      }
    }
    settle(entry)
  }
  const onMessage = async (message: ServeMessage): Promise<void> => {
    if (message.type === 'store') await onStore(message)
    else if (message.type === 'run') onRun(message)
  }
  /**
   * Between two connections: the store is read once, as a host which is no server would be, and
   * what it has is told. A read under a generation made again (410) reopens on its successor.
   */
  const poll = async (): Promise<void> => {
    if (failedAt !== undefined) return
    try {
      await refresh()
    } catch (e) {
      if (channel.isClosed()) return
      try {
        if (await gone()) {
          await newGeneration()
          return
        }
      } catch (error) {
        pollFailed(error)
        return
      }
      pollFailed(e)
      return
    }
    pollsFailed = 0
    if (channel.isClosed()) return
    seen = Math.max(seen, current.written())
    if (finished(current)) finish({ written: seen, state: 'done' })
    else emit(seen, 'running')
  }
  /**
   * A read between two connections failed: a refused token is told at once, anything else from the
   * second in a row on, as the server not reached (one which restarts is down between them).
   */
  const pollFailed = (error: unknown): void => {
    if (error instanceof TokenRefused) {
      options.onError?.(error)
      return
    }
    if (++pollsFailed < 2) return
    options.onError?.(new Error(`${originOf(server.base)} cannot be reached; trying again.`))
  }
  /** After a reconnect: the store may have been removed or made again while it was down. */
  const verify = async (): Promise<void> => {
    const listing = await getJson('/api/stores')
    if (listing.type !== 'stores') return
    const entry = listing.stores.find((s) => s.path === server.store)
    if (!entry) await storeFailed()
    else if (entry.generation !== generation) await newGeneration()
  }

  /** Reads one connection to its end; true if it delivered a message. */
  const connect = async (): Promise<boolean> => {
    const again = started++ > 0
    const conn = new AbortController()
    const abort = (): void => {
      conn.abort()
    }
    stop.signal.addEventListener('abort', abort, { once: true })
    // the headers count as the first bytes: a stream which does not even answer is dropped too
    let idle: ReturnType<typeof setTimeout> | undefined = setTimeout(abort, idleMs)
    try {
      const response = await fetch(
        new Request(`${server.base}/api/events`, {
          headers: { accept: 'text/event-stream' },
          signal: conn.signal,
        }),
      )
      if (!response.ok || !response.body) {
        void response.body?.cancel().catch(() => undefined)
        throw new Error(`events: ${String(response.status)}`)
      }
      catchUp = true
      if (again) await verify()
      return await readEvents(response.body, {
        beforeRead: () => {
          clearTimeout(idle)
          idle = setTimeout(abort, idleMs)
        },
        onMessage: async (message) => {
          clearTimeout(idle)
          await onMessage(message)
          return channel.isClosed()
        },
      })
    } finally {
      clearTimeout(idle)
      stop.signal.removeEventListener('abort', abort)
      conn.abort()
    }
  }

  const run = async (): Promise<void> => {
    let attempt = 0
    while (!channel.isClosed()) {
      try {
        if (await connect()) {
          attempt = 0
          pollsFailed = 0
        }
      } catch (error) {
        if (channel.isClosed()) return
        // a refused token is not asked again with a back-off: the updates end, the error is told
        if (error instanceof TokenRefused) {
          options.onError?.(error)
          channel.close()
          return
        }
      }
      if (channel.isClosed()) return
      // the events may never come (a proxy which refuses or buffers them): the store is polled
      await poll()
      if (channel.isClosed()) return
      const wait = delays[Math.min(attempt, delays.length - 1)] ?? 1000
      attempt++
      await new Promise<void>((resolve) => {
        const done = (): void => {
          clearTimeout(timer)
          stop.signal.removeEventListener('abort', done)
          resolve()
        }
        const timer = setTimeout(done, wait)
        stop.signal.addEventListener('abort', done, { once: true })
      })
    }
  }
  void run()
  return channel
}

/** The origin of `base` (`http://127.0.0.1:8787`); `base` itself where it is no URL. */
function originOf(base: string): string {
  return URL.canParse(base) ? new URL(base).origin : base
}

/**
 * The updates of a store which is read (not one of a run in the browser, whose worker tells its
 * own, live.ts): the server's if the store is on one; else polling. `fetch` carries every request
 * of the server, the token with it.
 */
export async function updatesFor(
  source: ResultSource,
  fetch: RequestFetch,
  options: ServerUpdatesOptions & { pollMs?: number } = {},
): Promise<Updates> {
  const server = await serverOf(source.href, fetch)
  if (server) return serverUpdates(server, source, fetch, options)
  return pollUpdates(source, options.pollMs, options.refresh, options.onError)
}

/**
 * Opens the store at `href` as it is now: a store made again since the href was given (a bookmark
 * of `g/<generation>/...`, which answers 410 Gone) is opened on the href of the current
 * generation. Returns the source and the href it was opened on. Rejects with the first error
 * where the host is no server or has no newer generation.
 */
export async function openCurrent(
  href: string,
  plain: RequestFetch,
): Promise<{ source: ResultSource; href: string }> {
  const fetch = withToken(plain)
  try {
    return { source: await openResult(href, { fetch }), href }
  } catch (first) {
    // a refused token asks the user, it is not probed again
    if (first instanceof TokenRefused) throw first
    const server = await serverOf(href, fetch)
    if (!server?.generation) throw first
    let entry: StoreEntry | undefined
    try {
      const response = await fetch(new Request(`${server.base}/api/stores`))
      const listing = (await response.json()) as ServeMessage
      if (listing.type === 'stores') entry = listing.stores.find((s) => s.path === server.store)
    } catch {
      throw first
    }
    if (!entry || entry.generation === server.generation) throw first
    const now = `${server.base}/${entry.href}`
    return { source: await openResult(now, { fetch }), href: now }
  }
}
