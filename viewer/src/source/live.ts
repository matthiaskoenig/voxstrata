// The source of a run in the browser: the store the simulation worker of the lobule demo
// (docs/demo/lobule/worker.mjs) writes, held in memory (memory-store.ts) and read as any result/4
// store is (zarr.ts). The worker writes the mesh of a run, then each output time, then the end
// (src/live/result4-writer.ts) into an `Outbox` and posts what it wrote as a `chunks` message, its
// buffers moved, then a `written` message: the output times the store holds complete, and the
// state of the run. The source opens at the first `written` (the mesh, no output time yet), and
// reads its store again at each next: its `updates` are the worker's `written` messages, `failed`
// for an error it posts, `stopped` when the source is closed before the end. Beside them the
// worker posts what the page's panel shows of the run (`meshed`, `progress`, `done`).
import { LIVE_HREF } from './location'
import {
  MemoryStore,
  putChunks,
  readJson,
  type ChunksMessage,
  type WrittenMessage,
} from './memory-store'
import type { Flow, MeshSource, Property, ResultMeta, RunInfo, Total, Vessels } from './types'
import { updateChannel, type Update, type Updates } from './updates'
import { openZarrResult } from './zarr'

export { LIVE_HREF }

/** The mode of a run: its cores, its kernel workers and why there are none. */
export interface LiveMode {
  /** `workers + 1`: the simulation's worker computes too. */
  cores: number
  workers: number
  /** Why the run has no kernel workers, `null` on the pool or for one core chosen. */
  reason: string | null
  /** The error of a pool which failed. */
  detail?: string
}

/** The calls of the kernel pool during a run, `null` without one. */
export type PoolStats = Record<string, number> | null

/** What a run has before its first output time: its mode, root attributes and mesh. */
export interface MeshMessage {
  type: 'mesh'
  mode: LiveMode
  /** The root attributes of the simulation (`Simulation.meta`). */
  meta: ResultMeta
  times: Float64Array
  dimension: 2 | 3
  /** `[V, dimension]` row-major, um. */
  vertices: Float64Array
  /** `[N, dimension + 1]` row-major vertex indices. */
  cells: Uint32Array
  element: BigUint64Array
  /** The tags of the cells: their indices. */
  tags: Record<string, Uint32Array>
  /** The tags of the facets: the vertex indices of each facet, flattened. */
  facets: Record<string, Uint32Array>
  cellIds: BigUint64Array
  /** The steady perfusion of the run, if it has one. */
  flow?: Flow
  /** The vessel trees of the scene, if it has them. */
  vessels?: Vessels
  /** The fixed properties per cell or vertex, if the run has them. */
  properties?: Property[]
  /** The totals of the run, by their names fixed at its setup (their values NaN until reached). */
  totals?: Total[]
  /** The run information so far. */
  run?: RunInfo | null
  /**
   * The quality report of the generated mesh: `min_angle_deg` of triangles, `min_dihedral_deg` of
   * tetrahedra, and more.
   */
  quality: Record<string, unknown>
  /** Since the worker received the run. */
  seconds: number
}

/** `summary.json` of the run so far (docs/usage.md), as far as the page reads it. */
export interface LiveSummary {
  /** The wall time of the run in each phase, s. */
  phases: Record<string, number>
  /** Per field, one entry per output time so far. */
  fields: Record<string, { total_mass: number[]; l2_norm: number[] }>
  cells?: {
    count: number
    /** What each linked field received from the cells since the start, per output time. */
    exchanged?: Record<string, number[]>
  }
  /** The flows through the tags of the perfusion, um^2/s. */
  perfusion?: { tag_flows?: Record<string, number> }
}

/** One output time: every field and cell value. */
export interface FrameMessage {
  type: 'frame'
  mode: LiveMode
  stats: PoolStats
  index: number
  /** s */
  time: number
  fields: Record<string, Float64Array>
  cells: Record<string, Float64Array>
  summary: LiveSummary
  /** The totals of the run over all output times so far (NaN beyond this one), if it has them. */
  totals?: Total[]
  /** The bytes of the simulation's wasm memory now: its peak so far. */
  memory: number
  seconds: number
}

/** The mesh of a run written, as the panel shows it. */
export interface MeshedMessage {
  type: 'meshed'
  mode: LiveMode
  meta: ResultMeta
  /** The cells of the mesh: triangles or tetrahedra. */
  elements: number
  quality: Record<string, unknown>
  seconds: number
}

/** An output time written, as the panel shows it. */
export interface ProgressMessage {
  type: 'progress'
  mode: LiveMode
  stats: PoolStats
  index: number
  /** s */
  time: number
  summary: LiveSummary
  memory: number
  seconds: number
}

/** The end of a run, as the panel shows it (its run information is in the store). */
export interface DoneMessage {
  type: 'done'
  mode: LiveMode
  stats: PoolStats
  /** The bytes of the simulation's wasm memory at the end: its peak. */
  memory: number
  seconds: number
}

/** A run which failed. */
export interface ErrorMessage {
  type: 'error'
  message: string
}

/** What the worker posts. */
export type LiveMessage =
  ChunksMessage | WrittenMessage | MeshedMessage | ProgressMessage | DoneMessage | ErrorMessage

type Listener = (event: MessageEvent<LiveMessage>) => void

/** The simulation worker, as far as the source listens to it. */
export interface LiveWorker {
  addEventListener(type: 'message', listener: Listener): void
  removeEventListener(type: 'message', listener: Listener): void
}

/** The source of a run in the browser. */
export interface LiveSource extends MeshSource {
  /** The worker's `written` messages: `failed` for its error, `stopped` for a `close()` before. */
  readonly updates: Updates
  /**
   * Stops listening: a stopped run's output times stay. Before the run's end its last update is
   * `end` (default `stopped`; `failed` where the page gives the run up for an error).
   */
  close(end?: 'stopped' | 'failed'): void
}

export interface LiveSourceOptions {
  /** The store the worker's files go into (default a new one). */
  store?: MemoryStore
  /** The bytes all output times of the run may take (default `LIVE_MAX_BYTES`). */
  maxBytes?: number
  /** Gives up the run before its mesh: the source rejects with an `AbortError`. */
  signal?: AbortSignal
  /**
   * Called when the worker posts what the source cannot take (a `written` going back, a store the
   * source cannot read again); the source stops listening, its output times so far stay.
   */
  onError?: (message: string) => void
}

/**
 * The bytes the output times of a run may take by default: every output time stays in memory, so
 * that the time bar reaches all of them.
 */
export const LIVE_MAX_BYTES = 1e9

/** A run whose output times would take more memory than the source may keep. */
export class LiveBudgetError extends Error {
  override name = 'LiveBudgetError'
}

/**
 * The bytes of all output times of the run of `meta` on a mesh of `vertices` vertices whose
 * `cells` elements hold cells: its fields and cell values at every time.
 */
export function liveBytes(meta: ResultMeta, vertices: number, cells: number): number {
  const perTime = meta.fields.length * vertices + meta.cell_values.length * cells
  return meta.times.length * perTime * Float64Array.BYTES_PER_ELEMENT
}

/** `bytes` for people: `1.2 GB`. */
function gigabytes(bytes: number): string {
  return `${(bytes / 1e9).toPrecision(2)} GB`
}

/** The bytes the store of a run will take, from its root attributes and its mesh's arrays. */
function storeBytes(store: MemoryStore): number {
  const meta = (readJson(store, '/zarr.json') as { attributes?: ResultMeta } | undefined)
    ?.attributes
  const rows = (path: string) =>
    (readJson(store, `/${path}/zarr.json`) as { shape?: number[] } | undefined)?.shape?.[0] ?? 0
  if (!meta?.times || !Array.isArray(meta.fields) || !Array.isArray(meta.cell_values)) return 0
  return liveBytes(meta, rows('mesh/vertices'), rows('cells/element'))
}

/**
 * The source of the run `worker` is about to post: it resolves on the run's mesh (its first
 * `written`), with no output time yet, and grows with each next. It rejects when the worker
 * reports an error before the mesh, when the output times of the run would take more than
 * `maxBytes` (a `LiveBudgetError`), or on `signal`. After the run's end, its error or `close()`, it
 * no longer listens.
 */
export function createLiveSource(
  worker: LiveWorker,
  options: LiveSourceOptions = {},
): Promise<LiveSource> {
  const maxBytes = options.maxBytes ?? LIVE_MAX_BYTES
  const store = options.store ?? new MemoryStore()
  const updates = updateChannel()
  return new Promise((resolve, reject) => {
    /** The last update the worker posted, none before the mesh. */
    let last: Update | undefined
    let listening = true
    const detach = () => {
      listening = false
      worker.removeEventListener('message', listen)
      options.signal?.removeEventListener('abort', abort)
    }
    const fail = (error: unknown) => {
      detach()
      updates.close()
      reject(
        error instanceof Error || error instanceof DOMException ? error : new Error(String(error)),
      )
    }
    // the reason of an abort without one is an AbortError
    const abort = () => {
      fail(new DOMException('the run was stopped', 'AbortError'))
    }
    /** The source cannot go on: it stops listening, telling `message`. */
    const refuse = (message: string) => {
      if (!listening) return
      detach()
      options.onError?.(message)
    }

    function listen({ data }: MessageEvent<LiveMessage>): void {
      if (data.type === 'chunks') {
        putChunks(store, data)
      } else if (data.type === 'error') {
        if (!last) {
          fail(new Error(data.message))
          return
        }
        detach()
        updates.emit({ written: last.written, state: 'failed' })
      } else if (data.type === 'written') {
        if (last && data.written < last.written) {
          refuse(
            `the worker posted ${String(data.written)} output times written after ` +
              String(last.written),
          )
          return
        }
        if (!last) {
          const bytes = storeBytes(store)
          if (bytes > maxBytes) {
            fail(
              new LiveBudgetError(
                `the run would keep ${gigabytes(bytes)} of output times in the browser, more ` +
                  `than its ${gigabytes(maxBytes)}: shorten the duration or make the lobule ` +
                  'smaller',
              ),
            )
            return
          }
          options.signal?.removeEventListener('abort', abort)
          open().then(resolve, fail)
        }
        last = { written: data.written, state: data.state }
        if (data.state !== 'running') detach()
        updates.emit(last)
      }
    }

    async function open(): Promise<LiveSource> {
      const opened = await openZarrResult(store, { kind: 'live' })
      const close = (end: 'stopped' | 'failed' = 'stopped'): void => {
        if (listening) {
          detach()
          updates.emit({ written: last?.written ?? 0, state: end })
        }
        updates.close()
      }
      const source = Object.assign(opened, { updates, close }) as LiveSource
      // each update is read from the store: the source's listeners are told what changed
      updates.subscribe(() => {
        source.refresh().catch((error: unknown) => {
          refuse(error instanceof Error ? error.message : String(error))
        })
      })
      return source
    }

    if (options.signal?.aborted) {
      abort()
      return
    }
    options.signal?.addEventListener('abort', abort)
    worker.addEventListener('message', listen)
  })
}
