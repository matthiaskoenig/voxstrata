// A replay of `voxstrata serve` (docs/serve.md, `serve-1` of docs/contracts.md) for the tests,
// without the Rust binary. `startServe` is the protocol: the access rules of the server as shipped
// (a token unless there is none, the Host of a loopback server, the Origin of a change, JSON for a
// POST, CORS for the origins listed), `/api`, `/api/stores`, `/api/events` (the snapshot, then
// each change, and a keep-alive comment every 15 s), `/api/runs` and the files of each store under
// `g/<generation>/stores/<path>/result.zarr` (410 under an older generation) and
// `stores/<path>/result.zarr`, with ranges. `startReplay` serves golden stores on it as runs that
// are going: each starts at `written` 0, its root attributes rewritten, and writes one output time
// more every `stepMs`, with the matching `store` events; the chunks of the times not written yet
// answer 404. With `runs`, a POST starts a replay of a golden store as a run (`starting`,
// `running`, `done`), which DELETE stops. As a script:
//
//   node --experimental-strip-types scripts/replay-serve.ts --store <golden dir>... \
//     [--step-ms 500] [--port 0] [--token <t> | --no-token] [--runs] [--cors <origin>...]
//
// prints `listening on <addr>`, then `viewer: <url>`, as `voxstrata serve` does, and serves until
// stopped. test/sse-server.ts drives the same protocol by hand for the tests of the updates.
import { createHash, randomBytes } from 'node:crypto'
import { readFile, stat } from 'node:fs/promises'
import { createServer, type IncomingMessage, type ServerResponse } from 'node:http'
import type { AddressInfo } from 'node:net'
import { basename, join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import type { serve1, ServeMessage } from '@voxstrata/contract'

type RunRecord = serve1.RunRecord
type RunRequest = serve1.RunRequest
type ServeInfo = serve1.ServeInfo
type StoreEntry = serve1.StoreEntry
type RunState = RunRecord['state']

/** The viewer's site, whose URL with the server's address the server prints at its start. */
export const VIEWER = 'https://matthiaskoenig.github.io/voxstrata-viewer/'

/** The keep-alive comment of an event stream, every 15 s as the server sends it. */
const KEEPALIVE_MS = 15_000

/** What the server's 401 says of itself. */
const CHALLENGE = 'Bearer realm="voxstrata serve"'

const ALLOWED_HEADERS =
  'authorization, range, content-type, if-none-match, if-range, if-modified-since'
const EXPOSED_HEADERS =
  'content-range, etag, content-length, last-modified, accept-ranges, www-authenticate'

const IMMUTABLE = 'public, max-age=31536000, immutable'
const REVALIDATE = 'no-cache'

/** A file of a store as the server answers it. */
export interface StoreFile {
  bytes: Uint8Array
  /** Whether it is final (`immutable`): a chunk of an output time below `written`. */
  final: boolean
}

/** The answer of a run's start or stop: a status and its message. */
export interface RunAnswer {
  status: number
  body: ServeMessage
}

/** What starts and stops the runs of a server whose `maxRuns` is above 0. */
export interface RunControl {
  /** Starts a run of a request which is well formed (its options checked). */
  start(request: RunRequest): RunAnswer
  /** Stops the run `id`. */
  stop(id: string): RunAnswer
}

export interface ServeOptions {
  /** The token every request carries; `null` for none (`--no-token`); else one made at the start. */
  token?: string | null
  /** The origins of pages allowed to read the server (`--cors`). */
  cors?: string[]
  /** The port (default: a free one). */
  port?: number
  /** The viewer's site the printed URL opens (default the viewer's own). */
  viewer?: string
  /** The interval of the keep-alive comments, ms (default 15 s). */
  keepaliveMs?: number
}

export interface CoreOptions extends ServeOptions {
  /** The most runs going at once; 0 (the default) turns the routes of the runs off. */
  maxRuns?: number
  /** The file `key` of the store at `path` (of its current generation), undefined for none. */
  file?: (path: string, key: string) => Promise<StoreFile | undefined>
  /** The runs' start and stop, where `maxRuns` is above 0. */
  runs?: RunControl
  /**
   * Answers a request before the routes, after the access rules (a test's own answers): true where
   * it did.
   */
  intercept?: (path: string, request: IncomingMessage, response: ServerResponse) => boolean
}

export interface ServeCore {
  /** The server's root URL, without a trailing slash (`http://127.0.0.1:8787`). */
  base: string
  /** The address it listens on, `127.0.0.1:8787`. */
  addr: string
  /** The token it wants, undefined for none. */
  token: string | undefined
  /** The viewer's URL that opens it, with the token in the fragment where the server made it. */
  viewer: string
  /** The stores listed now. */
  stores(): StoreEntry[]
  /** The runs' records now. */
  runs(): RunRecord[]
  /** Lists `entry` (in place of the one at its path) and tells the streams. */
  setStore(entry: StoreEntry, tell?: boolean): void
  /** The store at `path` is gone: its last event (`failed`, as last seen), and it is not listed. */
  removeStore(path: string): void
  /** Keeps `run` (in place of the one of its id) and tells the streams. */
  setRun(run: RunRecord, tell?: boolean): void
  /** Tells the streams open a message as it is. */
  say: (message: ServeMessage) => void
  /** Writes `text` to the streams open as it is (no framing). */
  write: (text: string) => void
  /** The streams open now. */
  streams: () => number
  /** Ends every stream, as a server which shuts down. */
  drop: () => void
  close: () => Promise<void>
}

/**
 * An origin as a browser sends it (the scheme and the host in lowercase, without the scheme's
 * default port), undefined for what is no origin (a path, a trailing slash, another scheme).
 */
export function normalizeOrigin(origin: string): string | undefined {
  if (!/^https?:\/\/(\[[0-9a-f:.]+\]|[a-z0-9.-]+)(:\d{1,5})?$/i.test(origin)) return undefined
  try {
    return new URL(origin).origin
  } catch {
    return undefined
  }
}

/** Whether `host` (a Host header) names this machine: 127.0.0.1, localhost or [::1], any port. */
function isLocalHost(host: string): boolean {
  const match = /^(\[[^\]]*\]|[^:]*)(?::(\d+))?$/.exec(host)
  if (!match) return false
  const name = (match[1] ?? '').toLowerCase()
  return name === '127.0.0.1' || name === 'localhost' || name === '[::1]'
}

/** The time now, UTC as RFC 3339 to the second (`2026-12-17T10:15:00Z`). */
function now(): string {
  return new Date().toISOString().replace(/\.\d+Z$/, 'Z')
}

/** A state reached now. */
export function reached(state: RunState): serve1.RunStateAt {
  return { state, at: now() }
}

/** The stamp of a run's id, `20261217T101500`. */
function stamp(): string {
  return now().replace(/[-:]/g, '').replace(/Z$/, '')
}

/** `path` with each component percent-encoded where it needs to be. */
export function encodePath(path: string): string {
  return path.split('/').map(encodeURIComponent).join('/')
}

function error(message: string): ServeMessage {
  return { type: 'error', message }
}

/**
 * The parts of a request path under a store: `[generation, path, key]` of
 * `/g/<generation>/stores/<path>/result.zarr/<key>` (generation undefined for
 * `/stores/<path>/result.zarr/<key>`), undefined for another path or a path trick.
 */
function storePath(raw: string): [string | undefined, string, string] | undefined {
  const generation = /^\/g\/([0-9a-f]{12})(\/stores\/.*)$/.exec(raw)
  const rest = generation ? (generation[2] ?? '') : raw
  const found = /^\/stores\/(.+?)\/result\.zarr\/(.+)$/.exec(rest)
  if (!found) return undefined
  let parts: string[]
  try {
    parts = `${found[1] ?? ''}/result.zarr/${found[2] ?? ''}`.split('/').map(decodeURIComponent)
  } catch {
    return undefined
  }
  if (parts.some((p) => p === '' || p === '.' || p === '..' || p.includes('/') || p.includes('\\')))
    return undefined
  const at = parts.indexOf('result.zarr')
  return [generation?.[1], parts.slice(0, at).join('/'), parts.slice(at + 1).join('/')]
}

/** The keys of a `RunRequest`: any other is refused, as the server's `deny_unknown_fields`. */
const REQUEST_KEYS = new Set(['type', 'study', 'out', 'engine', 'voxel_um', 'threads'])

/** The request in a body, or why it is none (400), as the server's `parse_request` and checks. */
export function parseRunRequest(body: string): RunRequest | string {
  let value: unknown
  try {
    value = JSON.parse(body)
  } catch (e) {
    return `not JSON: ${e instanceof Error ? e.message : String(e)}`
  }
  if (typeof value !== 'object' || value === null || Array.isArray(value))
    return 'not a run request: not an object'
  const v = value as Record<string, unknown>
  if ('type' in v && v.type !== 'run_request') return 'not a run request'
  for (const key of Object.keys(v)) {
    if (!REQUEST_KEYS.has(key)) return `not a run request: unknown field \`${key}\``
  }
  if (typeof v.study !== 'string') return 'not a run request: missing field `study`'
  if (typeof v.out !== 'string') return 'not a run request: missing field `out`'
  const request: RunRequest = { type: 'run_request', study: v.study, out: v.out }
  if (v.engine !== undefined && v.engine !== null) {
    if (v.engine !== 'fem' && v.engine !== 'voxel')
      return `not a run request: unknown variant ${JSON.stringify(v.engine)}`
    request.engine = v.engine
  }
  if (v.voxel_um !== undefined && v.voxel_um !== null) {
    if (typeof v.voxel_um !== 'number') return 'not a run request: voxel_um: not a number'
    request.voxel_um = v.voxel_um
  }
  if (v.threads !== undefined && v.threads !== null) {
    if (typeof v.threads !== 'number' || !Number.isInteger(v.threads) || v.threads < 0)
      return 'not a run request: threads: not an unsigned integer'
    request.threads = v.threads
  }
  if (request.voxel_um !== undefined && request.voxel_um !== null) {
    const um = request.voxel_um
    if (!(Number.isFinite(um) && um > 0)) return `voxel_um ${String(um)}: must be a number above 0`
    if (request.engine !== 'voxel') return 'voxel_um needs "engine": "voxel"'
  }
  if (request.threads === 0) return 'threads 0: must be at least 1'
  return request
}

/** The tag of `bytes`, as the server tags a document by its bytes. */
function etagOf(bytes: Uint8Array): string {
  return `"${createHash('sha256').update(bytes).digest('hex').slice(0, 16)}"`
}

/** Reads a request's body, as text. */
function bodyOf(request: IncomingMessage): Promise<string> {
  return new Promise((done, fail) => {
    const chunks: Buffer[] = []
    request.on('data', (chunk: Buffer) => chunks.push(chunk))
    request.on('end', () => {
      done(Buffer.concat(chunks).toString('utf8'))
    })
    request.on('error', fail)
  })
}

/** Starts a server of `serve-1` on 127.0.0.1, its stores and runs set by the caller. */
export async function startServe(options: CoreOptions = {}): Promise<ServeCore> {
  const token =
    options.token === null ? undefined : (options.token ?? randomBytes(32).toString('hex'))
  const made = options.token === undefined
  const origins = new Set(
    (options.cors ?? []).flatMap((o) => {
      const normal = normalizeOrigin(o)
      return normal ? [normal] : []
    }),
  )
  const maxRuns = options.maxRuns ?? 0
  const stores = new Map<string, StoreEntry>()
  const runs = new Map<string, RunRecord>()
  const streams = new Set<ServerResponse>()
  const keepaliveMs = options.keepaliveMs ?? KEEPALIVE_MS

  const frame = (message: ServeMessage): string => `data: ${JSON.stringify(message)}\n\n`
  const tell = (message: ServeMessage): void => {
    const text = frame(message)
    for (const stream of streams) if (!stream.writableEnded) stream.write(text)
  }

  const handle = async (request: IncomingMessage, response: ServerResponse): Promise<void> => {
    const method = request.method ?? 'GET'
    const host = request.headers.host ?? ''
    const json = (
      status: number,
      body: ServeMessage,
      headers: Record<string, string> = {},
    ): void => {
      const text = JSON.stringify(body)
      response.writeHead(status, {
        'content-type': 'application/json',
        'content-length': String(Buffer.byteLength(text)),
        ...headers,
      })
      response.end(method === 'HEAD' ? undefined : text)
    }
    // the Host of a loopback server: this machine's names only (DNS rebinding)
    if (!isLocalHost(host)) {
      json(
        403,
        error(
          `the host ${JSON.stringify(host)} is not this machine: a server on a loopback address ` +
            'answers 127.0.0.1, localhost, [::1] and the address it is bound to only',
        ),
      )
      return
    }
    const origin = request.headers.origin
    const safe = method === 'GET' || method === 'HEAD' || method === 'OPTIONS'
    if (!safe && origin !== undefined) {
      const normal = normalizeOrigin(origin)
      const own = normalizeOrigin(`http://${host}`)
      if (!normal || !(origins.has(normal) || normal === own)) {
        json(
          403,
          error(
            `a change from a page of ${JSON.stringify(origin)} is refused: the server allows ` +
              'the origins of --cors',
          ),
        )
        return
      }
    }
    // CORS of an origin listed, on every answer from here on (a refused token too)
    const allowed = origin !== undefined && origins.has(normalizeOrigin(origin) ?? '')
    if (allowed) {
      response.setHeader('access-control-allow-origin', origin)
      response.setHeader('access-control-expose-headers', EXPOSED_HEADERS)
    }
    response.setHeader(
      'vary',
      'origin, access-control-request-method, access-control-request-headers',
    )
    if (
      method === 'OPTIONS' &&
      origin !== undefined &&
      request.headers['access-control-request-method']
    ) {
      const headers: Record<string, string> = {}
      if (allowed) {
        headers['access-control-allow-methods'] = 'GET,POST,DELETE,OPTIONS'
        headers['access-control-allow-headers'] = ALLOWED_HEADERS
        headers['access-control-max-age'] = '7200'
        if (request.headers['access-control-request-private-network'] === 'true')
          headers['access-control-allow-private-network'] = 'true'
      }
      response.writeHead(204, headers).end()
      return
    }
    if (token !== undefined) {
      const given = /^bearer (.*)$/i.exec(request.headers.authorization ?? '')?.[1]?.trim()
      if (given !== token) {
        json(401, error('a token is needed: send the header Authorization: Bearer <token>'), {
          'www-authenticate': CHALLENGE,
        })
        return
      }
    }
    if (method === 'POST') {
      const kind = (request.headers['content-type'] ?? '').split(';')[0]?.trim().toLowerCase()
      if (kind !== 'application/json') {
        json(415, error('a POST takes a body of Content-Type: application/json'))
        return
      }
    }
    const raw = (request.url ?? '/').split('?')[0] ?? '/'
    if (options.intercept?.(raw, request, response)) return
    const read = method === 'GET' || method === 'HEAD'
    if (raw === '/api' && read) {
      const info: ServeInfo = {
        format: 'serve-1',
        formats: ['result/4', 'result/5'],
        max_runs: maxRuns,
        runs: maxRuns > 0,
        voxstrata: '0.2.0-rc.3',
      }
      json(200, { type: 'info', ...info })
    } else if (raw === '/api/stores' && read) {
      json(200, { type: 'stores', stores: [...stores.values()] })
    } else if (raw === '/api/events' && read) {
      response.writeHead(200, {
        'content-type': 'text/event-stream',
        'cache-control': 'no-cache',
        'x-accel-buffering': 'no',
      })
      response.flushHeaders()
      streams.add(response)
      const keepalive = setInterval(() => {
        if (response.writableEnded) clearInterval(keepalive)
        else response.write(': keepalive\n\n')
      }, keepaliveMs)
      response.on('close', () => {
        clearInterval(keepalive)
        streams.delete(response)
      })
      for (const entry of stores.values()) response.write(frame({ ...entry, type: 'store' }))
      for (const run of runs.values()) response.write(frame({ ...run, type: 'run' }))
    } else if (raw === '/api/runs' || raw.startsWith('/api/runs/')) {
      if (maxRuns === 0 || !options.runs) {
        json(404, error('runs are not started through this server (--max-runs 0)'))
        return
      }
      let id: string | undefined
      try {
        id = raw === '/api/runs' ? undefined : decodeURIComponent(raw.slice('/api/runs/'.length))
      } catch {
        // a path that is no percent-encoding names no run
        json(404, error(`no run ${raw.slice('/api/runs/'.length)}`))
        return
      }
      if (id === undefined && read) json(200, { type: 'runs', runs: [...runs.values()] })
      else if (id === undefined && method === 'POST') {
        const parsed = parseRunRequest(await bodyOf(request))
        if (typeof parsed === 'string') json(400, error(parsed))
        else {
          const answer = options.runs.start(parsed)
          json(answer.status, answer.body)
        }
      } else if (id !== undefined && read) {
        const run = runs.get(id)
        if (run) json(200, { ...run, type: 'run' })
        else json(404, error(`no run ${id}`))
      } else if (id !== undefined && method === 'DELETE') {
        const answer = options.runs.stop(id)
        json(answer.status, answer.body)
      } else response.writeHead(405).end()
    } else if (read && (raw.startsWith('/g/') || raw.startsWith('/stores/'))) {
      await answerFile(raw, request, response)
    } else {
      response.writeHead(404).end()
    }
  }

  const answerFile = async (
    raw: string,
    request: IncomingMessage,
    response: ServerResponse,
  ): Promise<void> => {
    const parts = storePath(raw)
    const entry = parts ? stores.get(parts[1]) : undefined
    if (!parts || !entry) {
      response.writeHead(404).end()
      return
    }
    const [generation, path, key] = parts
    const gone = (): void => {
      const text = JSON.stringify(
        error(
          `the store '${path}' was made again: its generation is ${entry.generation}, list the ` +
            'stores for its files',
        ),
      )
      response.writeHead(410, { 'content-type': 'application/json', 'cache-control': REVALIDATE })
      response.end(text)
    }
    if (generation !== undefined && generation !== entry.generation) {
      gone()
      return
    }
    const found = await options.file?.(path, key)
    if (!found) {
      response.writeHead(404).end()
      return
    }
    // made again while it was read
    if (generation !== undefined && stores.get(path)?.generation !== generation) {
      gone()
      return
    }
    const bytes = found.bytes
    const etag = etagOf(bytes)
    const headers: Record<string, string> = {
      etag,
      'cache-control': found.final && generation !== undefined ? IMMUTABLE : REVALIDATE,
      'accept-ranges': 'bytes',
      'content-type':
        key === 'zarr.json' || key.endsWith('/zarr.json')
          ? 'application/json'
          : 'application/octet-stream',
    }
    if (request.headers['if-none-match'] === etag) {
      response.writeHead(304, headers).end()
      return
    }
    const asked = /^bytes=(\d*)-(\d*)$/.exec(request.headers.range ?? '')
    const n = bytes.length
    if (asked && (asked[1] !== '' || asked[2] !== '')) {
      const start = asked[1] === '' ? Math.max(0, n - Number(asked[2])) : Number(asked[1])
      const end = asked[1] === '' || asked[2] === '' ? n - 1 : Math.min(n - 1, Number(asked[2]))
      if (start > end || start >= n) {
        response.writeHead(416, { ...headers, 'content-range': `bytes */${String(n)}` }).end()
        return
      }
      const part = bytes.subarray(start, end + 1)
      response.writeHead(206, {
        ...headers,
        'content-length': String(part.length),
        'content-range': `bytes ${String(start)}-${String(end)}/${String(n)}`,
      })
      response.end(request.method === 'HEAD' ? undefined : part)
      return
    }
    response.writeHead(200, { ...headers, 'content-length': String(n) })
    response.end(request.method === 'HEAD' ? undefined : bytes)
  }

  const server = createServer((request, response) => {
    handle(request, response).catch((e: unknown) => {
      if (!response.headersSent) response.writeHead(500)
      response.end(String(e))
    })
  })
  await new Promise<void>((done, fail) => {
    server.once('error', fail)
    server.listen(options.port ?? 0, '127.0.0.1', done)
  })
  const addr = `127.0.0.1:${String((server.address() as AddressInfo).port)}`
  const base = `http://${addr}`
  const viewer =
    `${options.viewer ?? VIEWER}?store=${base}/` + (made && token ? `#token=${token}` : '')
  return {
    base,
    addr,
    token,
    viewer,
    stores: () => [...stores.values()],
    runs: () => [...runs.values()],
    setStore(entry, announce = true) {
      stores.set(entry.path, entry)
      if (announce) tell({ ...entry, type: 'store' })
    },
    removeStore(path) {
      const entry = stores.get(path)
      if (!entry) return
      stores.delete(path)
      tell({ ...entry, state: 'failed', type: 'store' })
    },
    setRun(run, announce = true) {
      runs.set(run.id, run)
      if (announce) tell({ ...run, type: 'run' })
    },
    say: tell,
    write(text) {
      for (const stream of streams) if (!stream.writableEnded) stream.write(text)
    },
    streams: () => streams.size,
    drop() {
      for (const stream of [...streams]) {
        streams.delete(stream)
        stream.end()
      }
    },
    close: () =>
      new Promise<void>((done) => {
        for (const stream of streams) stream.destroy()
        server.close(() => {
          done()
        })
        server.closeAllConnections()
      }),
  }
}

/** A golden store: its directory, format, output times and root documents as written. */
interface Golden {
  /** The case's name, its directory's (`fem-2d-lobule`). */
  name: string
  /** The directory holding `result.zarr`. */
  dir: string
  format: 'result/4' | 'result/5'
  times: number
  /** The study file it was written of (`fem-2d-lobule.study.json`). */
  study: string
  /** The root's `zarr.json`, parsed. */
  root: Record<string, unknown>
  /** `run/zarr.json` of a result/4 store, parsed. */
  run?: Record<string, unknown> | undefined
}

async function readJson(path: string): Promise<Record<string, unknown>> {
  return JSON.parse(await readFile(path, 'utf8')) as Record<string, unknown>
}

async function golden(dir: string): Promise<Golden> {
  const root = await readJson(join(dir, 'result.zarr', 'zarr.json'))
  const attributes = (root.attributes ?? {}) as Record<string, unknown>
  const voxel = attributes.voxstrata as Record<string, unknown> | undefined
  if (voxel?.contract === 'result/5') {
    const provenance = voxel.provenance as
      { simulation?: { study?: { name?: string } } } | undefined
    return {
      name: basename(dir),
      dir,
      format: 'result/5',
      times: (voxel.times as unknown[]).length,
      study: provenance?.simulation?.study?.name ?? `${basename(dir)}.study.json`,
      root,
    }
  }
  if (attributes.version !== 'result/4') throw new Error(`${dir}: no result/4 or result/5 store`)
  return {
    name: basename(dir),
    dir,
    format: 'result/4',
    times: (attributes.times as unknown[]).length,
    study: typeof attributes.study === 'string' ? attributes.study : `${basename(dir)}.study.json`,
    root,
    run: await readJson(join(dir, 'result.zarr', 'run', 'zarr.json')).catch(() => undefined),
  }
}

/** The arrays of vessel pieces of a result/5 store, which have no output time. */
const VESSEL_ARRAYS = new Set(['start', 'end', 'radius', 'tree', 'flow'])

/** The output time a chunk of `key` is of (the server's final keys), undefined for none. */
export function timeIndex(format: string, key: string): number | undefined {
  const p = key.split('/')
  const index = (s: string | undefined): boolean => s !== undefined && /^\d+$/.test(s)
  let t: string | undefined
  if (format === 'result/4') {
    if ((p[0] === 'fields' || p[0] === 'cells') && p.length === 5 && p[2] === 'c' && p[4] === '0')
      t = p[3]
    else if (p[0] === 'raster' && p.length === 7 && p[3] === 'c' && index(p[2])) t = p[4]
  } else if (format === 'result/5') {
    if (p[0] === 'fields' && p.length === 8 && p[3] === 'c' && index(p[2])) t = p[4]
    else if (p[0] === 'vessels' && p.length === 5 && p[2] === 'c' && !VESSEL_ARRAYS.has(p[1] ?? ''))
      t = p[3]
  }
  return index(t) ? Number(t) : undefined
}

/** The root document of `g` as written up to `written`: `written`, and not ended before the end. */
function rootAt(g: Golden, written: number): Record<string, unknown> {
  const root = structuredClone(g.root)
  const attributes = root.attributes as Record<string, unknown>
  const done = written >= g.times
  if (g.format === 'result/4') {
    attributes.written = written
    attributes.complete = done
  } else {
    const voxel = attributes.voxstrata as Record<string, unknown>
    voxel.written = written
    const run = (voxel.provenance as { run?: Record<string, unknown> } | undefined)?.run
    if (run && !done) delete run.ended_utc
  }
  return root
}

/** The run group of a result/4 store as written up to `written`: no end before the end. */
function runAt(g: Golden, written: number): Record<string, unknown> | undefined {
  if (!g.run) return undefined
  const run = structuredClone(g.run)
  if (written < g.times) delete (run.attributes as Record<string, unknown>).finished
  return run
}

/** A store replayed: the golden store it shows, how far it is and its generation. */
interface Replayed {
  golden: Golden
  path: string
  written: number
  generation: string
  /** The next step's timer, while it is written. */
  timer?: ReturnType<typeof setTimeout> | undefined
  /** The run writing it, if one of the server does. */
  run?: string
  /** Its run was stopped: it writes no more. */
  stopped?: boolean
}

export interface ReplayOptions extends ServeOptions {
  /** The golden stores' directories (each holding `result.zarr`), served by their names. */
  stores: string[]
  /** The time between two output times written, ms (default 500). */
  stepMs?: number
  /** Whether a POST starts a replay as a run (`--runs`); at most `maxRuns` at once (default 1). */
  runs?: boolean
  maxRuns?: number
  /**
   * The stores, and the store of each run once it appears, wait at `written` 0 until `play` (a
   * test that times each step, or stops a run before it ends).
   */
  hold?: boolean
}

export interface Replay extends ServeCore {
  /** Starts the writing of the stores held (all, or the one at `path`, a run's `out` too). */
  play(path?: string): void
  /** When each store reached each `written`, ms of `Date.now()`: `[path, written, at]`. */
  steps: [string, number, number][]
}

let generations = 0

/** A generation of its own: 12 hex digits, as the server's (of the format, a start and a count). */
function generationOf(format: string): string {
  generations++
  return createHash('sha256')
    .update(`${format}\n${now()}\n${String(process.pid)}.${String(generations)}`)
    .digest('hex')
    .slice(0, 12)
}

/** Whether `out` is a plain relative path under the served directory. */
function plainPath(out: string): boolean {
  if (!out || out.startsWith('/') || out.includes('\\')) return false
  return out.split('/').every((p) => p !== '' && p !== '.' && p !== '..')
}

/** Starts a replay of the golden stores of `options.stores` (see the top of the file). */
export async function startReplay(options: ReplayOptions): Promise<Replay> {
  const goldens = await Promise.all(options.stores.map((dir) => golden(resolve(dir))))
  const stepMs = options.stepMs ?? 500
  const maxRuns = options.runs ? (options.maxRuns ?? 1) : 0
  const replayed = new Map<string, Replayed>()
  /** The outputs of the runs started: each is made once. */
  const outs = new Set<string>()
  const steps: [string, number, number][] = []
  let counter = 0
  /** The timers of the runs starting, by id: a stop before the store appears ends them. */
  const starting = new Map<string, ReturnType<typeof setTimeout>>()

  const entryOf = (r: Replayed): StoreEntry => ({
    path: r.path,
    format: r.golden.format,
    written: r.written,
    times: r.golden.times,
    state: r.written >= r.golden.times ? 'done' : 'running',
    generation: r.generation,
    href: `g/${r.generation}/stores/${encodePath(r.path)}/result.zarr`,
  })

  const file = async (path: string, key: string): Promise<StoreFile | undefined> => {
    const r = replayed.get(path)
    if (!r) return undefined
    const written = r.written
    if (key === 'zarr.json')
      return { bytes: Buffer.from(JSON.stringify(rootAt(r.golden, written))), final: false }
    if (key === 'run/zarr.json' && r.golden.run) {
      const run = runAt(r.golden, written)
      return { bytes: Buffer.from(JSON.stringify(run)), final: false }
    }
    const t = timeIndex(r.golden.format, key)
    // a chunk of an output time not written yet is absent, as on the disk of a run going
    if (t !== undefined && t >= written) return undefined
    const local = join(r.golden.dir, 'result.zarr', ...key.split('/'))
    const found = await stat(local).catch(() => undefined)
    if (!found?.isFile()) return undefined
    return { bytes: await readFile(local), final: t !== undefined }
  }

  const control: RunControl = {
    start(request) {
      const g = goldens.find(
        (x) =>
          request.study === x.name ||
          request.study === `${x.name}.study.json` ||
          request.study === x.study ||
          request.study.endsWith(`/${x.study}`),
      )
      if (!g)
        return {
          status: 400,
          body: error(`study ${JSON.stringify(request.study)}: not a file under the directory`),
        }
      const out = request.out
      if (!plainPath(out))
        return {
          status: 400,
          body: error(`out ${JSON.stringify(out)}: not a path under the directory`),
        }
      if (out.split('/').includes('result.zarr'))
        return {
          status: 400,
          body: error(`out ${JSON.stringify(out)}: inside a store (result.zarr)`),
        }
      for (const path of replayed.keys()) {
        if (out.startsWith(`${path}/`))
          return {
            status: 400,
            body: error(`out ${JSON.stringify(out)}: inside the directory of the store "${path}"`),
          }
      }
      if (outs.has(out) || replayed.has(out))
        return { status: 400, body: error(`out ${JSON.stringify(out)}: exists already`) }
      const going = core.runs().filter((r) => r.state === 'starting' || r.state === 'running')
      if (going.length >= maxRuns)
        return {
          status: 409,
          body: error(`${String(maxRuns)} runs are going, the most allowed`),
        }
      outs.add(out)
      const id = `${stamp()}-${String(counter++).padStart(3, '0')}`
      const record: RunRecord = {
        id,
        study: request.study,
        out,
        store: null,
        state: 'starting',
        states: [reached('starting')],
        exit: null,
        log_tail: [`voxstrata run ${request.study} --out ${out}`],
      }
      core.setRun(record)
      // the store appears a step later: the run is `running` once it is there
      const timer = setTimeout(() => {
        const current = core.runs().find((r) => r.id === id)
        if (current?.state !== 'starting') return
        const r: Replayed = {
          golden: g,
          path: out,
          written: 0,
          generation: generationOf(g.format),
          run: id,
        }
        replayed.set(out, r)
        core.setStore(entryOf(r))
        core.setRun({
          ...current,
          store: out,
          state: 'running',
          states: [...current.states, reached('running')],
        })
        if (!options.hold) schedule(r)
      }, stepMs)
      starting.set(id, timer)
      return { status: 201, body: { ...record, type: 'run' } }
    },
    stop(id) {
      const run = core.runs().find((r) => r.id === id)
      if (!run) return { status: 404, body: error(`no run ${id}`) }
      if (run.state !== 'starting' && run.state !== 'running')
        return { status: 409, body: error(`run ${id} is not going`) }
      // the process has its signal: it writes no more output time from now on
      clearTimeout(starting.get(id))
      const r = [...replayed.values()].find((x) => x.run === id)
      if (r) {
        clearTimeout(r.timer)
        r.timer = undefined
        r.stopped = true
      }
      // as the process ends a moment after its signal: its store's last event, then the run's;
      // the end is decided then, once (a second DELETE meanwhile finds it ended)
      setTimeout(() => {
        const latest = core.runs().find((x) => x.id === id)
        if (latest?.state !== 'starting' && latest?.state !== 'running') return
        if (r) core.setStore({ ...entryOf(r), state: 'failed' })
        core.setRun({
          ...latest,
          state: 'stopped',
          states: [...latest.states, reached('stopped')],
          exit: null,
          log_tail: [...latest.log_tail, 'stopped'],
        })
      }, 20)
      return { status: 202, body: { ...run, type: 'run' } }
    },
  }
  /** Writes the output times of `r`, one every `stepMs` from now, on a clock that does not drift. */
  const schedule = (r: Replayed): void => {
    const start = Date.now()
    let k = 0
    const step = (): void => {
      k++
      r.written++
      steps.push([r.path, r.written, Date.now()])
      const entry = entryOf(r)
      core.setStore(entry)
      if (r.written >= r.golden.times) {
        r.timer = undefined
        const run = r.run ? core.runs().find((x) => x.id === r.run) : undefined
        if (run)
          core.setRun({
            ...run,
            state: 'done',
            states: [...run.states, reached('done')],
            exit: 0,
            log_tail: [...run.log_tail, 'done'],
          })
        return
      }
      r.timer = setTimeout(step, Math.max(0, start + (k + 1) * stepMs - Date.now()))
    }
    r.timer = setTimeout(step, stepMs)
  }

  const core = await startServe({ ...options, maxRuns, file, runs: control })
  for (const g of goldens) {
    const r: Replayed = { golden: g, path: g.name, written: 0, generation: generationOf(g.format) }
    replayed.set(g.name, r)
    core.setStore(entryOf(r), false)
    if (!options.hold) schedule(r)
  }
  const close = core.close
  return {
    ...core,
    steps,
    play(path) {
      for (const r of replayed.values()) {
        const held = r.timer === undefined && r.written === 0 && !r.stopped
        if ((path === undefined || r.path === path) && held) schedule(r)
      }
    },
    close: async () => {
      for (const r of replayed.values()) clearTimeout(r.timer)
      for (const timer of starting.values()) clearTimeout(timer)
      await close()
    },
  }
}

/** The options of the command line, or why they are wrong. */
export function parseArgs(args: string[]): ReplayOptions | string {
  const options: ReplayOptions = { stores: [] }
  for (let i = 0; i < args.length; i++) {
    const arg = args[i]
    const many = (into: string[]): void => {
      while (i + 1 < args.length && !(args[i + 1] ?? '').startsWith('--'))
        into.push(args[++i] ?? '')
    }
    const number = (): number | undefined => {
      const value = args[++i]
      return value !== undefined && /^\d+$/.test(value) ? Number(value) : undefined
    }
    if (arg === '--store') many(options.stores)
    else if (arg === '--cors') many((options.cors ??= []))
    else if (arg === '--runs') options.runs = true
    else if (arg === '--no-token') options.token = null
    else if (arg === '--token') {
      const value = args[++i]
      if (!value) return '--token takes the token'
      options.token = value
    } else if (arg === '--viewer') {
      const value = args[++i]
      if (!value) return '--viewer takes the URL of the viewer'
      options.viewer = value
    } else if (arg === '--step-ms' || arg === '--port' || arg === '--max-runs') {
      const value = number()
      if (value === undefined) return `${arg} takes a number`
      if (arg === '--step-ms') options.stepMs = value
      else if (arg === '--port') options.port = value
      else options.maxRuns = value
    } else return `unknown option ${String(arg)}`
  }
  if (options.stores.length === 0) return 'no --store given'
  return options
}

// run as a script: replay the golden stores until stopped
if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const parsed = parseArgs(process.argv.slice(2))
  if (typeof parsed === 'string') {
    console.error(`replay-serve: ${parsed}`)
    console.error(
      'usage: node --experimental-strip-types scripts/replay-serve.ts --store <golden dir>... ' +
        '[--step-ms 500] [--port 0] [--token <t> | --no-token] [--runs] [--max-runs 1] ' +
        '[--cors <origin>...] [--viewer <url>]',
    )
    process.exit(2)
  }
  const replay = await startReplay(parsed)
  console.log(`listening on ${replay.addr}`)
  console.log(`viewer: ${replay.viewer}`)
  const stop = (): void => {
    void replay.close().then(() => process.exit(0))
  }
  process.on('SIGINT', stop)
  process.on('SIGTERM', stop)
}
