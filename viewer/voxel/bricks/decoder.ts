// What a worker of the decode pool does (decode.worker.ts), apart from the worker: opens the
// viewer's stores with the metadata the page read (none read again: only the metadata of an array
// it reads a chunk of), reads the bricks it is asked for (the chunk's bytes, zstd, float32; the
// tags image's of uint8 or uint16, its bits made float32 here, open.ts `chunk`) and hands each back
// without a copy, so the main thread never decodes; or, asked for a few voxels of a brick (a time
// course's points), only their values, keeping the buffer it read the brick into for the next
// brick; or the vessels' lumen values of a field at a time (`vessels/<field>`), read and
// decoded here too (a set of 576 000 pieces took the page 180 to 230 ms a time). The page gives the
// bricks' buffers back once it has uploaded them (`recycle`), and the worker reads the next bricks
// into them: the page makes no garbage of 1 MiB a brick, which made its collector run every few
// frames while playing. A buffer it does not hand on (an absent chunk, an aborted or failed read)
// it keeps.
import { imageOf, type VoxelMeta } from '../store/meta'
import { originOf, setToken } from '../../src/source/token'
import { openVoxelStore, type OpenOptions, type VoxelStore } from '../store/open'

export type WorkerRequest =
  | {
      type: 'open'
      store: number
      source: string | FileSystemDirectoryHandle
      meta: VoxelMeta
      /** The token of the store's origin (the worker has no `sessionStorage`): sent as a header. */
      token?: string
    }
  | {
      type: 'load'
      id: number
      store: number
      image: string
      level: number
      time: number
      brick: [number, number, number]
      /** The voxels wanted, by their index in the brick: their values only are handed back. */
      at?: number[]
    }
  /** The lumen values of the vessels' pieces of `field` at time `time`: none where not stored. */
  | { type: 'lumen'; id: number; store: number; field: string; time: number }
  | { type: 'abort'; id: number }
  | { type: 'recycle'; brick: Float32Array }

export type WorkerReply =
  | { id: number; data: Float32Array }
  | { id: number; values: Float64Array }
  | { id: number; absent: true }
  | { id: number; error: string; aborted?: boolean }

/** The buffers given back a worker keeps: the bricks it has in flight at most, and a few more. */
export const RECYCLED_KEPT = 8

/** Posts a reply to the page, its transferables moved. */
export type Post = (reply: WorkerReply, transfer?: Transferable[]) => void

/** Opens a store (`openVoxelStore`; a test's own). */
export type Open = (
  source: string | FileSystemDirectoryHandle,
  options: OpenOptions,
) => Promise<VoxelStore>

/**
 * A decoder of the page's requests, replying through `post`; `open` opens its stores. Its
 * buffers given back and not yet used (`kept`) for a test to see.
 */
export function decoder(
  post: Post,
  open: Open = openVoxelStore,
): { handle: (request: WorkerRequest) => Promise<void>; kept: () => number } {
  const stores = new Map<number, Promise<VoxelStore>>()
  const loads = new Map<number, AbortController>()
  const free: Float32Array[] = []
  const keep = (brick: Float32Array): void => {
    if (free.length < RECYCLED_KEPT) free.push(brick)
  }

  const handle = async (request: WorkerRequest): Promise<void> => {
    if (request.type === 'open') {
      if (request.token && typeof request.source === 'string') {
        const origin = originOf(request.source)
        if (origin) setToken(origin, request.token)
      }
      stores.set(request.store, open(request.source, { meta: request.meta }))
      return
    }
    if (request.type === 'abort') {
      loads.get(request.id)?.abort()
      return
    }
    if (request.type === 'recycle') {
      keep(request.brick)
      return
    }
    if (request.type === 'lumen') {
      try {
        const opening = stores.get(request.store)
        if (!opening) throw new Error(`no store ${String(request.store)} in the worker`)
        const values = await (await opening).vesselValues(request.field, request.time)
        if (values) post({ id: request.id, data: values }, [values.buffer])
        else post({ id: request.id, absent: true })
      } catch (error) {
        post({ id: request.id, error: error instanceof Error ? error.message : String(error) })
      }
      return
    }
    const controller = new AbortController()
    loads.set(request.id, controller)
    const into = free.pop()
    let handed = false
    try {
      const opening = stores.get(request.store)
      if (!opening) throw new Error(`no store ${String(request.store)} in the worker`)
      const store = await opening
      const image = imageOf(store.meta, request.image)
      const time = image?.kind === 'property' ? null : request.time
      const data = await store.chunk(
        request.image,
        request.level,
        time,
        request.brick,
        controller.signal,
        into,
      )
      if (data === 'absent') post({ id: request.id, absent: true })
      else if (request.at) {
        const values = Float64Array.from(request.at, (i) => data[i] ?? NaN)
        post({ id: request.id, values }, [values.buffer])
        // the buffer read into stays here, for the next brick; one made anew too
        if (data !== into) keep(data)
      } else {
        handed = data === into
        post({ id: request.id, data }, [data.buffer])
      }
    } catch (error) {
      // its message alone, not `Error: ...`: the page says it in a sentence of its own
      const message = error instanceof Error ? error.message : String(error)
      post({ id: request.id, error: message, aborted: controller.signal.aborted })
    } finally {
      loads.delete(request.id)
      // a buffer not handed on (an absent chunk, an aborted or failed read) is used again
      if (into && !handed) keep(into)
    }
  }
  return { handle, kept: () => free.length }
}
