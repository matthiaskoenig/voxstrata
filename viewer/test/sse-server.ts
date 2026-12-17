// A small `voxstrata serve` for the tests of the updates, driven by hand: the protocol of the replay
// server (scripts/replay-serve.ts `startServe`, `serve-1` as shipped) with one store of no files,
// whose every key under its current generation reads `{"zarr_format": 3}`. A connect to
// `/api/events` gets the snapshot (the store, then the runs), then what `announce` and
// `announceRun` send; `drop` ends every stream as the server does on shutdown; `/api/stores` lists
// the store; a read under `g/<generation>/` of a generation made again answers 410 Gone. `/api`
// can answer as a static host instead. Every request path is kept in `requests`.
import type { serve1, ServeMessage } from '@voxstrata/contract'
import { startServe } from '../scripts/replay-serve'

type RunRecord = serve1.RunRecord
type StoreEntry = serve1.StoreEntry

/** How `/api` answers: as a server, as a static host (an HTML 404) or with JSON of another kind. */
export type ApiKind = 'serve' | 'html-404' | 'other'

export interface SseServer {
  /** The URL of the server, without a trailing slash. */
  base: string
  /** The store as listed now. */
  entry: StoreEntry
  /** The runs as the snapshot lists them. */
  runs: RunRecord[]
  /** The paths of the requests so far, `GET /api/events`. */
  requests: string[]
  /** The streams open now. */
  streams: () => number
  /** The href of the store as an absolute URL. */
  url(): string
  /** Changes the store and tells the streams open. */
  announce(patch: Partial<StoreEntry>): void
  /** Makes the store again: another generation, as written by `written`; the old one is gone. */
  remake(generation: string, written: number, tell?: boolean): void
  /** Tells the streams open a message as it is, whatever the store is now. */
  say: (message: ServeMessage) => void
  /** Tells the streams open of a run. */
  announceRun(run: RunRecord): void
  /** Writes `text` to the streams open as it is (no framing). */
  write: (text: string) => void
  /** The store is gone: not listed any more (its last event is `failed`). */
  remove(): void
  /**
   * The run of the store ends as `runs.rs` of the server sends it: the store's last event, `state`
   * `failed`, then the run's event.
   */
  endRun(state: 'failed' | 'stopped'): void
  /**
   * How `/api/events` answers instead of a stream: `true` 503 (a server which is down), a status of
   * its own (a proxy's 502), `'silent'` a stream which never sends a byte (a proxy which buffers
   * it); `false` a stream again.
   */
  refuse(how: boolean | number | 'silent'): void
  /** Ends every stream, as a server which shuts down. */
  drop: () => void
  close: () => Promise<void>
}

export function entryAt(generation: string, written: number, times = 5): StoreEntry {
  return {
    path: 'lobule',
    format: 'result/4',
    written,
    times,
    state: written >= times ? 'done' : 'running',
    generation,
    href: `g/${generation}/stores/lobule/result.zarr`,
  }
}

export function runOf(state: RunRecord['state'], store = 'lobule'): RunRecord {
  return {
    id: 'r1',
    study: 'study.json',
    out: 'out',
    store,
    state,
    states: [{ state, at: '2026-12-17T10:15:00Z' }],
    log_tail: [],
  }
}

export async function startServer(
  api: ApiKind = 'serve',
  first: StoreEntry = entryAt('aaaaaaaaaaaa', 1),
  runs: RunRecord[] = [],
): Promise<SseServer> {
  const requests: string[] = []
  const state: { entry: StoreEntry; refusing: boolean | number | 'silent' } = {
    entry: first,
    refusing: false,
  }
  const core = await startServe({
    token: null,
    maxRuns: 1,
    runs: {
      start: () => ({ status: 409, body: { type: 'error', message: 'no runs here' } }),
      stop: (id) => ({ status: 404, body: { type: 'error', message: `no run ${id}` } }),
    },
    file: () => Promise.resolve({ bytes: Buffer.from('{"zarr_format":3}'), final: false }),
    intercept(path, _request, response) {
      requests.push(path)
      if (path === '/api' && api === 'html-404') {
        response.writeHead(404, { 'content-type': 'text/html' })
        response.end('<html><body>404 Not Found</body></html>')
        return true
      }
      if (path === '/api' && api === 'other') {
        response.writeHead(200, { 'content-type': 'application/json' })
        response.end(JSON.stringify({ type: 'other' }))
        return true
      }
      const refusing = state.refusing
      if (path === '/api/events' && refusing !== false) {
        if (refusing === 'silent') {
          response.writeHead(200, { 'content-type': 'text/event-stream' })
          response.flushHeaders()
        } else {
          response.writeHead(refusing === true ? 503 : refusing).end()
        }
        return true
      }
      return false
    },
  })
  core.setStore(first, false)
  for (const run of runs) core.setRun(run, false)
  const setEntry = (entry: StoreEntry, tell: boolean): void => {
    state.entry = entry
    core.setStore(entry, tell)
  }
  return {
    base: core.base,
    get entry() {
      return state.entry
    },
    get runs() {
      return core.runs()
    },
    requests,
    streams: core.streams,
    url: () => `${core.base}/${state.entry.href}`,
    announce(patch) {
      const entry = { ...state.entry, ...patch }
      entry.state = entry.written >= entry.times ? 'done' : entry.state
      setEntry(entry, true)
    },
    remake(generation, written, tell = true) {
      setEntry(entryAt(generation, written, state.entry.times), tell)
    },
    say: core.say,
    announceRun(run) {
      core.setRun(run)
    },
    write: core.write,
    remove() {
      core.removeStore(state.entry.path)
    },
    endRun(ended) {
      setEntry({ ...state.entry, state: 'failed' }, true)
      core.setRun(runOf(ended))
    },
    refuse(how) {
      state.refusing = how
    },
    drop: core.drop,
    close: core.close,
  }
}
