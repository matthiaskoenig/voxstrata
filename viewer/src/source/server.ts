// The client of a server's stores and runs: `voxstrata serve` (docs/serve.md, `serve-1` of
// docs/contracts.md) lists its stores at `/api/stores` and its runs at `/api/runs`, starts a run
// on a POST and stops it on a DELETE, and pushes their changes on `/api/events`. A store opens on
// its `href`, relative to the server's root. Every request carries the token of the server's
// origin (token.ts); a refused one is `TokenRefused`, another answer that is no success a
// `ServerError` with the server's message.
import type { serve1, ServeMessage } from '@voxstrata/contract'
import type { RequestFetch } from './index-fetch'
import { TokenRefused, withToken } from './token'
import { RECONNECT_DELAYS, readEvents } from './updates'

type RunRecord = serve1.RunRecord
type RunRequest = serve1.RunRequest
type ServeInfo = serve1.ServeInfo
type StoreEntry = serve1.StoreEntry

/** An answer of the server that is no success: its status and what it said. */
export class ServerError extends Error {
  readonly status: number

  constructor(status: number, message: string) {
    super(message)
    this.name = 'ServerError'
    this.status = status
  }
}

/** `base` without a trailing slash. */
function root(base: string): string {
  return base.replace(/\/+$/, '')
}

/** The URL a store opens on: its `href` under the server's root. */
export function storeUrl(base: string, entry: StoreEntry): string {
  return `${root(base)}/${entry.href}`
}

/** The answers of 4xx which say "later", not "never": a request timeout, too many requests. */
const LATER = new Set([408, 429])

/**
 * Whether `error` ends a watch of the server for good: an answer of 4xx but 401, 408 and 429 (a
 * static host's 404, a refused Host or origin), or a 2xx whose body is no `serve-1` answer (an
 * `/api` of another kind, a listing that is none): the same address answers the same again, and
 * a host which is no server is said once, not asked in a loop. A network error, a 5xx, a timeout
 * (408) and a rate limit (429) are tried again.
 */
export function isFinal(error: unknown): boolean {
  if (!(error instanceof ServerError)) return false
  if (error.status >= 500 || error.status === 401 || LATER.has(error.status)) return false
  return true
}

/**
 * The error of the server's answer to `path`: its message where it is `{"type": "error",
 * "message"}`, else the status.
 */
async function failure(response: Response, path: string): Promise<ServerError> {
  let message = `${path}: ${String(response.status)} ${response.statusText}`.trim()
  try {
    const body = (await response.json()) as Partial<ServeMessage>
    if (body.type === 'error' && typeof body.message === 'string') message = body.message
  } catch {
    // no JSON: the status says it
  }
  return new ServerError(response.status, message)
}

/** The message of `path` on the server, the request made by `init`; rejects on an error. */
async function call(
  base: string,
  path: string,
  plain: RequestFetch,
  init: RequestInit = {},
): Promise<ServeMessage> {
  const fetch = withToken(plain)
  const headers = new Headers(init.headers)
  headers.set('accept', 'application/json')
  const response = await fetch(new Request(`${root(base)}${path}`, { ...init, headers }))
  if (!response.ok) throw await failure(response, path)
  try {
    return (await response.json()) as ServeMessage
  } catch {
    throw new ServerError(response.status, `${path}: no JSON`)
  }
}

/** What the server is (`GET /api`). */
export async function serverInfo(base: string, fetch: RequestFetch): Promise<ServeInfo> {
  const message = await call(base, '/api', fetch)
  if (message.type !== 'info' || (message.format as string) !== 'serve-1')
    throw new ServerError(200, '/api: no voxstrata serve (serve-1) answers there')
  return message
}

/** The stores the server lists (`GET /api/stores`). */
export async function listStores(base: string, fetch: RequestFetch): Promise<StoreEntry[]> {
  const message = await call(base, '/api/stores', fetch)
  if (message.type !== 'stores') throw new ServerError(200, '/api/stores: not a listing')
  return message.stores
}

/** The runs the server keeps (`GET /api/runs`). */
export async function listRuns(base: string, fetch: RequestFetch): Promise<RunRecord[]> {
  const message = await call(base, '/api/runs', fetch)
  if (message.type !== 'runs') throw new ServerError(200, '/api/runs: not a listing')
  return message.runs
}

/** A message without its `type`: the entry or record it carries. */
function bare<T extends { type: string }>(message: T): Omit<T, 'type'> {
  const rest: Partial<T> = { ...message }
  delete rest.type
  return rest as Omit<T, 'type'>
}

/** The record of a run (`{"type": "run"}`), without its type. */
function recordOf(message: ServeMessage): RunRecord {
  if (message.type !== 'run') throw new ServerError(200, 'the answer is no run')
  return bare(message)
}

/** Starts a run (`POST /api/runs`): its record, `starting`. */
export async function startRun(
  base: string,
  request: RunRequest,
  fetch: RequestFetch,
): Promise<RunRecord> {
  return recordOf(
    await call(base, '/api/runs', fetch, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(request),
    }),
  )
}

/** Stops the run `id` (`DELETE /api/runs/<id>`): its record as it was; `stopped` follows. */
export async function stopRun(base: string, id: string, fetch: RequestFetch): Promise<RunRecord> {
  return recordOf(
    await call(base, `/api/runs/${encodeURIComponent(id)}`, fetch, { method: 'DELETE' }),
  )
}

/** A server as the viewer sees it now. */
export interface ServerView {
  /** What it is, once read. */
  info?: ServeInfo
  /** Its stores, in its order. */
  stores: StoreEntry[]
  /** Its runs, the newest first. */
  runs: RunRecord[]
  /** `connecting` at first, `live` while its events come, `reconnecting` after a drop. */
  state: 'connecting' | 'live' | 'reconnecting'
}

export interface WatchOptions {
  /** Told of each change of the view. */
  onChange: (view: ServerView) => void
  /**
   * Told of what keeps the view from the server: a refused token (`TokenRefused`, which ends the
   * watch: the viewer asks for the token), an answer that is no server's (`final`, see `isFinal`:
   * the watch ends), or an error of a connection (tried again).
   */
  onError?: (error: unknown, final: boolean) => void
  /** The back-off of a dropped stream, ms (default `RECONNECT_DELAYS`), the last one repeated. */
  delays?: readonly number[]
  /** A stream with no byte for this long (ms) is dropped and read again (default 45 s). */
  idleMs?: number
}

const ORDER: Record<RunRecord['state'], number> = {
  starting: 0,
  running: 1,
  done: 2,
  failed: 2,
  stopped: 2,
}

/**
 * The newer of two entries of a store: another generation is the later one's; within one,
 * `written` never falls and an end is not undone (a snapshot read after a listing is older).
 */
function newerStore(was: StoreEntry | undefined, next: StoreEntry): StoreEntry {
  if (was?.generation !== next.generation) return next
  if (next.written < was.written) return was
  if (was.state !== 'running' && next.state === 'running') return was
  return next
}

/** The newer of two records of a run: the one with more states, or a later state. */
function newerRun(was: RunRecord | undefined, next: RunRecord): RunRecord {
  if (!was) return next
  if (next.states.length < was.states.length) return was
  if (next.states.length === was.states.length && ORDER[next.state] < ORDER[was.state]) return was
  return next
}

/** When a run started, ms (its first state). */
function startOf(run: RunRecord): number {
  const at = Date.parse(run.states[0]?.at ?? '')
  return Number.isNaN(at) ? 0 : at
}

/**
 * Follows the server at `base`: its listings, then each change its `/api/events` pushes. A stream
 * which ends, fails or is silent for too long is read again after the back-off, and the listings
 * read again then replace what was held (a store removed meanwhile goes, and an older event of it
 * does not bring it back). A store's `failed` event lists the stores again, as it may be gone. A
 * refused token, or an address that is no server (`isFinal`), ends the watch and is told once.
 * Returns its end.
 */
export function watchServer(
  base: string,
  plain: RequestFetch,
  options: WatchOptions,
): { close: () => void } {
  const fetch = withToken(plain)
  const delays = options.delays?.length ? options.delays : RECONNECT_DELAYS
  const idleMs = options.idleMs ?? 45_000
  const stop = new AbortController()
  let info: ServeInfo | undefined
  let state: ServerView['state'] = 'connecting'
  let stores = new Map<string, StoreEntry>()
  let runs = new Map<string, RunRecord>()
  /** The generations of stores a listing dropped: an older event of one is not taken. */
  const gone = new Set<string>()
  /** Whether the watch ended (closed, or a token refused). */
  const ended = (): boolean => stop.signal.aborted

  const changed = (): void => {
    if (ended()) return
    options.onChange({
      ...(info ? { info } : {}),
      stores: [...stores.values()],
      runs: [...runs.values()].sort((a, b) => startOf(b) - startOf(a)),
      state,
    })
  }
  const apply = (message: ServeMessage): void => {
    if (message.type === 'store') {
      const entry = bare(message)
      if (gone.has(entry.generation)) return
      stores.set(entry.path, newerStore(stores.get(entry.path), entry))
      changed()
      // a store removed is announced once more, as failed: the listing says whether it is gone
      if (entry.state === 'failed') void relistSoon()
    } else if (message.type === 'run') {
      const run = bare(message)
      runs.set(run.id, newerRun(runs.get(run.id), run))
      changed()
    }
  }
  /** Reads the listings, which replace what is held (what came meanwhile kept where newer). */
  const relist = async (): Promise<void> => {
    info ??= await serverInfo(base, fetch)
    const [listed, records] = await Promise.all([
      listStores(base, fetch),
      info.runs ? listRuns(base, fetch) : Promise.resolve([]),
    ])
    const next = new Map(listed.map((e) => [e.path, newerStore(stores.get(e.path), e)]))
    for (const [path, entry] of stores) {
      if (next.get(path)?.generation !== entry.generation) gone.add(entry.generation)
    }
    stores = next
    runs = new Map(records.map((r) => [r.id, newerRun(runs.get(r.id), r)]))
  }
  /** The listing read again while the stream goes on; a failure leaves the view as it is. */
  let relisting: Promise<void> | undefined
  const relistSoon = (): Promise<void> =>
    (relisting ??= relist()
      .then(changed, () => undefined)
      .finally(() => {
        relisting = undefined
      }))
  /** One connection, read to its end; true if it delivered a message. */
  const connect = async (): Promise<boolean> => {
    const conn = new AbortController()
    const abort = (): void => {
      conn.abort()
    }
    stop.signal.addEventListener('abort', abort, { once: true })
    let idle: ReturnType<typeof setTimeout> | undefined
    try {
      // what answers at the address: a server, else the watch ends (no events of a static host)
      info ??= await serverInfo(base, fetch)
      const response = await fetch(
        new Request(`${root(base)}/api/events`, {
          headers: { accept: 'text/event-stream' },
          signal: conn.signal,
        }),
      )
      if (!response.ok || !response.body) {
        void response.body?.cancel().catch(() => undefined)
        throw await failure(response, '/api/events')
      }
      // the stream is open: what changes from now on comes as events
      await relist()
      state = 'live'
      changed()
      return await readEvents(response.body, {
        beforeRead: () => {
          clearTimeout(idle)
          idle = setTimeout(abort, idleMs)
        },
        onMessage: (message) => {
          clearTimeout(idle)
          apply(message)
          return ended()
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
    while (!ended()) {
      try {
        if (await connect()) attempt = 0
      } catch (error) {
        if (ended()) return
        // a refused token is asked for once, and an address that is no server ends it too
        if (error instanceof TokenRefused || isFinal(error)) {
          options.onError?.(error, true)
          stop.abort()
          return
        }
        options.onError?.(error, false)
      }
      if (ended()) return
      if (state === 'live') {
        state = 'reconnecting'
        changed()
      }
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
  return {
    close: () => {
      stop.abort()
    },
  }
}
