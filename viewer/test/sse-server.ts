// A small `voxstrata serve` for the tests of the updates: `serve-1` as shipped (docs/serve.md), of
// one store. A connect to `/api/events` gets the snapshot (the store, then the runs), then what
// `announce` and `announceRun` send; `drop` ends every stream as the server does on shutdown;
// `/api/stores` lists the store; a read under `g/<generation>/` of a generation made again answers
// 410 Gone. Every request path is kept in `requests`.
import { createServer, type ServerResponse } from 'node:http'
import type { AddressInfo } from 'node:net'
import type { serve1, ServeMessage } from '@voxstrata/contract'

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
  streams(): number
  /** The href of the store as an absolute URL. */
  url(): string
  /** Changes the store and tells the streams open. */
  announce(patch: Partial<StoreEntry>): void
  /** Makes the store again: another generation, as written by `written`; the old one is gone. */
  remake(generation: string, written: number, tell?: boolean): void
  /** Tells the streams open a message as it is, whatever the store is now. */
  say(message: ServeMessage): void
  /** Tells the streams open of a run. */
  announceRun(run: RunRecord): void
  /** Writes `text` to the streams open as it is (no framing). */
  write(text: string): void
  /** The store is gone: not listed any more (its last event is `failed`). */
  remove(): void
  /**
   * The run of the store ends as `runs.rs` of the server sends it: the store's last event, `state`
   * `failed`, then the run's event.
   */
  endRun(state: 'failed' | 'stopped'): void
  /** Whether `/api/events` answers 503 (a server which is down) instead of a stream. */
  refuse(on: boolean): void
  /** Ends every stream, as a server which shuts down. */
  drop(): void
  close(): Promise<void>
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
  const streams = new Set<ServerResponse>()
  const requests: string[] = []
  const state = { entry: first, runs, refusing: false, removed: false }
  const send = (response: ServerResponse, message: ServeMessage): void => {
    response.write(`data: ${JSON.stringify(message)}\n\n`)
  }
  const json = (response: ServerResponse, body: unknown, status = 200): void => {
    response.writeHead(status, {
      'content-type': 'application/json',
      'access-control-allow-origin': '*',
    })
    response.end(JSON.stringify(body))
  }
  const server = createServer((request, response) => {
    const path = (request.url ?? '/').split('?')[0] ?? '/'
    requests.push(path)
    if (path === '/api') {
      if (api === 'html-404') {
        response.writeHead(404, { 'content-type': 'text/html' })
        response.end('<html><body>404 Not Found</body></html>')
      } else if (api === 'other') json(response, { type: 'other' })
      else {
        json(response, {
          type: 'info',
          format: 'serve-1',
          formats: ['result/4'],
          max_runs: 1,
          runs: true,
          voxstrata: '0.2.0',
        })
      }
    } else if (path === '/api/stores') {
      json(response, { type: 'stores', stores: state.removed ? [] : [state.entry] })
    } else if (path === '/api/runs') {
      json(response, { type: 'runs', runs: state.runs })
    } else if (path === '/api/events' && state.refusing) {
      response.writeHead(503).end()
    } else if (path === '/api/events') {
      response.writeHead(200, { 'content-type': 'text/event-stream', 'cache-control': 'no-store' })
      // a comment first, as the server's keep-alive: it flushes the headers
      response.write(': keepalive\n\n')
      streams.add(response)
      response.on('close', () => streams.delete(response))
      if (!state.removed) send(response, { ...state.entry, type: 'store' })
      for (const run of state.runs) send(response, { ...run, type: 'run' })
    } else if (path.startsWith('/g/')) {
      const current = path.startsWith(`/${state.entry.href}`)
      if (current) json(response, { zarr_format: 3 })
      else response.writeHead(410).end()
    } else {
      response.writeHead(404).end()
    }
  })
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  const base = `http://127.0.0.1:${String((server.address() as AddressInfo).port)}`
  return {
    base,
    get entry() {
      return state.entry
    },
    get runs() {
      return state.runs
    },
    requests,
    streams: () => streams.size,
    url: () => `${base}/${state.entry.href}`,
    announce(patch) {
      state.entry = { ...state.entry, ...patch }
      state.entry.state = state.entry.written >= state.entry.times ? 'done' : state.entry.state
      for (const stream of streams) send(stream, { ...state.entry, type: 'store' })
    },
    remake(generation, written, tell = true) {
      state.entry = entryAt(generation, written, state.entry.times)
      if (tell) for (const stream of streams) send(stream, { ...state.entry, type: 'store' })
    },
    say(message) {
      for (const stream of streams) send(stream, message)
    },
    announceRun(run) {
      state.runs = [run]
      for (const stream of streams) send(stream, { ...run, type: 'run' })
    },
    write(text) {
      for (const stream of streams) stream.write(text)
    },
    remove() {
      state.removed = true
      for (const stream of streams) send(stream, { ...state.entry, state: 'failed', type: 'store' })
    },
    endRun(ended) {
      state.entry = { ...state.entry, state: 'failed' }
      for (const stream of streams) send(stream, { ...state.entry, type: 'store' })
      const run = runOf(ended)
      state.runs = [run]
      for (const stream of streams) send(stream, { ...run, type: 'run' })
    },
    refuse(on) {
      state.refusing = on
    },
    drop() {
      for (const stream of [...streams]) stream.end()
    },
    close: () =>
      new Promise<void>((resolve) => {
        for (const stream of streams) stream.destroy()
        server.close(() => {
          resolve()
        })
        server.closeAllConnections()
      }),
  }
}
