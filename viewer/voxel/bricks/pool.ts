// The pool of decoding workers (decode.worker.ts): each brick (and each read of the vessels' lumen
// values) to the worker with the fewest loads in flight; an aborted load is cancelled in its worker
// too. The workers are the page's, or of a
// test's own (`spawn`: the decoder in its thread).
import { isFolder } from '../../src/source/location'
import type { StoreLocation } from '../../src/source/types'
import type { VoxelStore } from '../store/open'
import type { BrickKey } from './key'
import type { VoxelImage, VoxelMeta } from '../store/meta'
import { RECYCLED_KEPT, type WorkerReply, type WorkerRequest } from './decoder'
import { originOf, tokenFor } from '../../src/source/token'
import DecodeWorker from './decode.worker?worker'

/** A decoding worker, as the pool talks to it: a `Worker` of decode.worker.ts, or a test's. */
export interface PoolWorker {
  postMessage(message: WorkerRequest, transfer?: Transferable[]): void
  onmessage: ((event: MessageEvent<WorkerReply>) => void) | null
  onerror: ((event: ErrorEvent) => void) | null
  terminate(): void
}

/** The message which opens a store in a worker, with the token of its origin (no storage there). */
function openRequest(
  store: number,
  source: string | FileSystemDirectoryHandle,
  meta: VoxelMeta,
): WorkerRequest {
  const origin = typeof source === 'string' ? originOf(source) : undefined
  const token = origin ? tokenFor(origin) : undefined
  return token
    ? { type: 'open', store, source, meta, token }
    : { type: 'open', store, source, meta }
}

/** A worker of decode.worker.ts. */
const decodeWorker = (): PoolWorker => new DecodeWorker()

interface Pending {
  resolve: (data: Float32Array | Float64Array | 'absent') => void
  reject: (error: Error) => void
  worker: number
}

export class DecodePool {
  readonly #workers: PoolWorker[] = []
  readonly #busy: number[]
  readonly #pending = new Map<number, Pending>()
  /** The stores the workers know, for a worker that replaces a crashed one. */
  readonly #sources = new Map<
    number,
    { source: string | FileSystemDirectoryHandle; meta: VoxelMeta }
  >()
  readonly #local = new Map<number, VoxelStore>()
  readonly #buffers: Float32Array[] = []
  #next = 1
  /** The buffers given back so far: the next goes to the next worker. */
  #recycled = 0

  /** Makes a worker. */
  readonly #spawn: () => PoolWorker

  constructor(
    size = Math.max(1, Math.min(8, (navigator.hardwareConcurrency || 2) - 1)),
    spawn: () => PoolWorker = decodeWorker,
  ) {
    this.#spawn = spawn
    this.#busy = Array<number>(size).fill(0)
  }

  /** Worker `w`: its replies settle its loads; if it crashes, they fail and a new one takes over. */
  #make(w: number): PoolWorker {
    const worker = this.#spawn()
    worker.onmessage = (event: MessageEvent<WorkerReply>) => {
      this.#settle(w, event.data)
    }
    worker.onerror = (event: ErrorEvent) => {
      event.preventDefault()
      worker.terminate()
      for (const [id, p] of this.#pending) {
        if (p.worker !== w) continue
        this.#pending.delete(id)
        p.reject(new Error(`a decoding worker failed: ${event.message}`))
      }
      this.#busy[w] = 0
      const next = this.#make(w)
      for (const [index, { source, meta }] of this.#sources) {
        next.postMessage(openRequest(index, source, meta))
      }
      this.#workers[w] = next
    }
    return worker
  }

  get size(): number {
    return this.#busy.length
  }

  /**
   * Makes store `index` (a URL or a local folder) known to every worker, with the metadata the
   * page read of it (`meta`): no worker reads them again.
   */
  register(index: number, source: string | FileSystemDirectoryHandle, meta: VoxelMeta): void {
    // Live, uncompressed stores need no background decoders. Start them on the first external store.
    while (this.#workers.length < this.size) this.#workers.push(this.#make(this.#workers.length))
    const lean = workerMeta(meta)
    this.#sources.set(index, { source, meta: lean })
    const request = openRequest(index, source, lean)
    for (const worker of this.#workers) worker.postMessage(request)
  }

  /** An in-memory live store grows on the page. Cloning it into a worker loses later frames. */
  addStore(index: number, location: StoreLocation, store: VoxelStore): void {
    if (typeof location === 'string') this.register(index, store.meta.href, store.meta)
    else if (isFolder(location)) this.register(index, location, store.meta)
    else this.#local.set(index, store)
  }

  load(k: BrickKey, signal: AbortSignal): Promise<Float32Array | 'absent'> {
    return this.#request(k, signal) as Promise<Float32Array | 'absent'>
  }

  /**
   * The values of the voxels `at` (their indices in the brick) of brick `k`, or `'absent'`: the
   * brick stays in its worker, only these values come to the page.
   */
  values(k: BrickKey, at: number[], signal: AbortSignal): Promise<Float64Array | 'absent'> {
    return this.#request(k, signal, at) as Promise<Float64Array | 'absent'>
  }

  /**
   * The lumen values of the vessels' pieces of `field` of store `store` at time index `time`, read
   * and decoded in a worker; none where the store holds none.
   */
  lumen(store: number, field: string, time: number): Promise<Float32Array | undefined> {
    const id = this.#next++
    const w = this.#idlest()
    const worker = this.#workers[w]
    if (!worker) return Promise.reject(new Error('the decode pool has no worker'))
    this.#busy[w] = (this.#busy[w] ?? 0) + 1
    return new Promise<Float32Array | Float64Array | 'absent'>((resolve, reject) => {
      this.#pending.set(id, { resolve, reject, worker: w })
      worker.postMessage({ type: 'lumen', id, store, field, time } satisfies WorkerRequest)
    }).then((data) => (data instanceof Float32Array ? data : undefined))
  }

  /** The worker with the fewest loads in flight. */
  #idlest(): number {
    let w = 0
    for (let i = 1; i < this.#busy.length; i++)
      if ((this.#busy[i] ?? 0) < (this.#busy[w] ?? 0)) w = i
    return w
  }

  #request(
    k: BrickKey,
    signal: AbortSignal,
    at?: number[],
  ): Promise<Float32Array | Float64Array | 'absent'> {
    const local = this.#local.get(k.store)
    if (local) {
      return local
        .chunk(k.image, k.level, k.time, [k.x, k.y, k.z], signal, this.#buffers.pop())
        .then((data) => {
          if (!at || data === 'absent') return data
          const values = Float64Array.from(at, (i) => data[i] ?? NaN)
          this.recycle(data)
          return values
        })
    }
    const id = this.#next++
    const w = this.#idlest()
    const worker = this.#workers[w]
    if (!worker) return Promise.reject(new Error('the decode pool has no worker'))
    this.#busy[w] = (this.#busy[w] ?? 0) + 1
    return new Promise((resolve, reject) => {
      this.#pending.set(id, { resolve, reject, worker: w })
      signal.addEventListener(
        'abort',
        () => {
          worker.postMessage({ type: 'abort', id } satisfies WorkerRequest)
        },
        { once: true },
      )
      const request: WorkerRequest = {
        type: 'load',
        id,
        store: k.store,
        image: k.image,
        level: k.level,
        time: k.time,
        brick: [k.x, k.y, k.z],
        ...(at ? { at } : {}),
      }
      worker.postMessage(request)
    })
  }

  /**
   * Gives `brick`'s buffer back to a worker, to read a brick into again, once the page is done
   * with it (uploaded, or no longer wanted): moved to the worker or kept here for a local store.
   */
  recycle(brick: Float32Array): void {
    if (brick.byteLength === 0) return
    if (!this.#workers.length) {
      if (this.#buffers.length < RECYCLED_KEPT) this.#buffers.push(brick)
      return
    }
    const worker = this.#workers[this.#recycled++ % this.#workers.length]
    worker?.postMessage({ type: 'recycle', brick } satisfies WorkerRequest, [brick.buffer])
  }

  destroy(): void {
    for (const worker of this.#workers) worker.terminate()
    for (const p of this.#pending.values()) p.reject(new Error('the decode pool was closed'))
    this.#pending.clear()
    this.#local.clear()
    this.#buffers.length = 0
  }

  #settle(w: number, reply: WorkerReply): void {
    const p = this.#pending.get(reply.id)
    if (!p) return
    this.#pending.delete(reply.id)
    this.#busy[w] = Math.max(0, (this.#busy[w] ?? 0) - 1)
    if ('data' in reply) p.resolve(reply.data)
    else if ('values' in reply) p.resolve(reply.values)
    else if ('absent' in reply) p.resolve('absent')
    else p.reject(new Error(reply.error))
  }
}

/**
 * The metadata a worker reads bricks by: the grid, the times and the images' levels (the tags
 * image's, the domain's and the mask's with them, and the tags' names and kinds), without the
 * record of the run and the images' descriptions, which it never reads (each worker would hold a
 * copy).
 */
export function workerMeta(meta: VoxelMeta): VoxelMeta {
  const image = (i: VoxelImage): VoxelImage => ({
    name: i.name,
    kind: i.kind,
    levels: i.levels,
    ...(i.units !== undefined ? { units: i.units } : {}),
  })
  return {
    href: meta.href,
    grid: meta.grid,
    times: meta.times,
    fields: meta.fields.map(image),
    properties: meta.properties.map(image),
    mriLevel: meta.mriLevel,
    vessels: meta.vessels,
    ...(meta.trees ? { trees: meta.trees } : {}),
    ...(meta.tags
      ? { tags: { names: meta.tags.names, kinds: meta.tags.kinds, image: image(meta.tags.image) } }
      : {}),
    ...(meta.domain ? { domain: image(meta.domain) } : {}),
    ...(meta.mask ? { mask: image(meta.mask) } : {}),
  }
}
