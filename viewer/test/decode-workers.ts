// The decoding workers of a voxel source in the test's thread (voxel/bricks/pool.ts `PoolWorker`):
// each reads the chunks of its store as decode.worker.ts does, every read recorded.
import { decoder, type WorkerReply, type WorkerRequest } from '../voxel/bricks/decoder'
import type { PoolWorker } from '../voxel/bricks/pool'
import { openVoxelStore } from '../voxel/store/open'

/** A chunk read by a worker: its image, level, time and brick, and its signal. */
export interface Read {
  image: string
  level: number
  t: number | null
  brick: [number, number, number]
  signal: AbortSignal | undefined
}

/** Which chunks wait until aborted: by their brick and time index. */
export type Held = (brick: [number, number, number], t: number | null) => boolean

/**
 * The decoding workers of a source, in the test's thread: each reads the chunks of its store as
 * decode.worker.ts does, recorded in `reads`; a chunk `held` says waits until aborted. `spawned`
 * counts the workers made.
 */
export function workers(reads: Read[], held: Held = () => false, spawned = { count: 0 }) {
  return (): PoolWorker => {
    spawned.count++
    const worker: PoolWorker = {
      onmessage: null,
      onerror: null,
      postMessage(request: WorkerRequest) {
        void handle(request)
      },
      terminate: () => undefined,
    }
    const { handle } = decoder(
      (reply: WorkerReply) => {
        // a worker's reply arrives as a message: after the request's turn
        setTimeout(() => worker.onmessage?.({ data: reply } as MessageEvent<WorkerReply>))
      },
      async (source, options) => {
        const store = await openVoxelStore(source, options)
        const chunk = store.chunk.bind(store)
        store.chunk = (image, level, t, brick, signal, into) => {
          reads.push({ image, level, t, brick, signal })
          if (!held(brick, t)) return chunk(image, level, t, brick, signal, into)
          return new Promise((_, reject) => {
            signal?.addEventListener('abort', () => {
              reject(new Error('aborted'))
            })
          })
        }
        return store
      },
    )
    return worker
  }
}
