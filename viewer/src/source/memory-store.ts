// The store of a run in the browser: a Zarr store in memory, which the viewer reads through the
// same code as a store on disk or of `voxstrata serve` (zarr.ts, voxel/store/open.ts). The run's
// worker writes its files into an `Outbox` (src/live/result4-writer.ts, src/live/voxel-writer.ts)
// and posts them to the page as a `chunks` message, their buffers moved, then a `written` message;
// the page puts them into its `MemoryStore`, which a source opens as any other store.
//
// The bytes a store holds are those put, not copies: a reader gets the same bytes again (zarrita's
// `bytes` codec decodes them as a view), and nothing that reads them may change them.
import type * as zarr from 'zarrita'
import type { Update } from './updates'

/** The key of `path` in a store: zarrita asks for `/<path>`, a writer may give it without. */
function keyOf(path: string): string {
  return path.startsWith('/') ? path : `/${path}`
}

/** A Zarr store in memory: the files of a store by their keys (`/zarr.json`). */
export class MemoryStore implements zarr.AsyncReadable {
  readonly #files = new Map<string, Uint8Array>()

  get(key: zarr.AbsolutePath): Promise<Uint8Array | undefined> {
    return Promise.resolve(this.#files.get(key))
  }

  getRange(key: zarr.AbsolutePath, range: zarr.RangeQuery): Promise<Uint8Array | undefined> {
    const bytes = this.#files.get(key)
    if (!bytes) return Promise.resolve(undefined)
    return Promise.resolve(
      'suffixLength' in range
        ? bytes.subarray(Math.max(0, bytes.length - range.suffixLength))
        : bytes.subarray(range.offset, range.offset + range.length),
    )
  }

  /** The file at `key` now, undefined where there is none: for a writer, which reads it again. */
  read(key: string): Uint8Array | undefined {
    return this.#files.get(keyOf(key))
  }

  /** Puts `bytes` as the file at `key` (`/fields/S/c/0/0` or without the leading slash). */
  put(key: string, bytes: Uint8Array): void {
    this.#files.set(keyOf(key), bytes)
  }

  delete(key: string): void {
    this.#files.delete(keyOf(key))
  }

  /** The files, in the order they were first put. */
  [Symbol.iterator](): IterableIterator<[string, Uint8Array]> {
    return this.#files.entries()
  }
}

/** The files a worker wrote since its last message, each moved to the page. */
export interface ChunksMessage {
  type: 'chunks'
  /** Each file's key and bytes. */
  files: [string, ArrayBuffer][]
}

/** How far the run is: the output times its store holds complete, and its state. */
export interface WrittenMessage {
  type: 'written'
  written: number
  state: Update['state']
}

/** Puts the files of `message` into `store`. */
export function putChunks(store: MemoryStore, message: ChunksMessage): void {
  for (const [key, buffer] of message.files) store.put(key, new Uint8Array(buffer))
}

/** The data types the writers of a run use. */
export type DataType = 'float32' | 'float64' | 'uint8' | 'uint16' | 'uint32' | 'uint64'

/** An array of Zarr v3 as a writer of a run lays it out: its chunks uncompressed. */
export interface ArrayNode {
  shape: number[]
  dtype: DataType
  /** The shape of a chunk. */
  chunks: number[]
  attributes?: Record<string, unknown>
  /** The names of the axes (`t, z, y, x`), where the contract gives them. */
  dimensionNames?: string[]
}

/** Puts `value` as JSON at `key`. */
export function putJson(store: MemoryStore, key: string, value: unknown): void {
  store.put(key, new TextEncoder().encode(JSON.stringify(value)))
}

/** The JSON at `key`, undefined where there is none. */
export function readJson(store: MemoryStore, key: string): unknown {
  const bytes = store.read(key)
  return bytes ? (JSON.parse(new TextDecoder().decode(bytes)) as unknown) : undefined
}

/** Puts the group at `path` (`''` the root) with `attributes`. */
export function putGroup(store: MemoryStore, path: string, attributes: object = {}): void {
  putJson(store, nodeKey(path), { zarr_format: 3, node_type: 'group', attributes })
}

/**
 * Puts the metadata of the array at `path`: chunks of the regular grid, keys `c/<i>/<j>` (`/`
 * separated), the bytes little-endian and nothing else (in memory, a chunk read is no copy); the
 * fill value NaN for a float, 0 for an integer.
 */
export function putArray(store: MemoryStore, path: string, node: ArrayNode): void {
  putJson(store, nodeKey(path), {
    zarr_format: 3,
    node_type: 'array',
    shape: node.shape,
    data_type: node.dtype,
    chunk_grid: { name: 'regular', configuration: { chunk_shape: node.chunks } },
    chunk_key_encoding: { name: 'default', configuration: { separator: '/' } },
    fill_value: node.dtype.startsWith('float') ? 'NaN' : 0,
    codecs: [{ name: 'bytes', configuration: { endian: 'little' } }],
    attributes: node.attributes ?? {},
    ...(node.dimensionNames ? { dimension_names: node.dimensionNames } : {}),
  })
}

/** The key of the chunk at `coords` of the array at `path`. */
export function chunkKey(path: string, coords: number[]): string {
  return `${keyOf(path)}/c/${coords.join('/')}`
}

/** The bytes of `values`, a view (not a copy). */
export function bytesOf(values: ArrayBufferView): Uint8Array {
  return new Uint8Array(values.buffer, values.byteOffset, values.byteLength)
}

/** The key of the metadata of the node at `path`. */
function nodeKey(path: string): string {
  return path === '' || path === '/' ? '/zarr.json' : `${keyOf(path)}/zarr.json`
}

/**
 * The store a run writes in its worker, whose files go to the page: `take()` gives those put since
 * the last call as a `chunks` message, every buffer moved. The files `keep` names (the metadata
 * and the arrays a writer reads again to write the next output time) stay here and go as copies;
 * the others (the chunks of the output times) leave the outbox, their own buffers moved where a
 * file is the whole of its buffer and no file which stays here holds it, so that a chunk crosses
 * to the page without a copy. Only puts go to the page: a file deleted here (`delete`) is not
 * deleted in the page's store, which the writers never need (a store of a run only grows).
 */
export class Outbox extends MemoryStore {
  readonly #keep: (key: string) => boolean
  readonly #pending = new Set<string>()

  constructor(keep: (key: string) => boolean) {
    super()
    this.#keep = keep
  }

  override put(key: string, bytes: Uint8Array): void {
    super.put(key, bytes)
    this.#pending.add(keyOf(key))
  }

  override delete(key: string): void {
    super.delete(key)
    this.#pending.delete(keyOf(key))
  }

  take(): { message: ChunksMessage; transfer: ArrayBuffer[] } {
    const files: [string, ArrayBuffer][] = []
    const moved = new Set<ArrayBuffer>()
    // the buffers of the files which stay here: moved, they would be detached under them
    const held = new Set<ArrayBufferLike>()
    for (const [key, bytes] of this) {
      if (!this.#pending.has(key) || this.#keep(key)) held.add(bytes.buffer)
    }
    for (const key of this.#pending) {
      const bytes = this.read(key)
      if (!bytes) continue
      const keep = this.#keep(key)
      const whole = bytes.buffer instanceof ArrayBuffer ? bytes.buffer : undefined
      const own =
        !keep &&
        whole !== undefined &&
        bytes.byteOffset === 0 &&
        bytes.byteLength === whole.byteLength &&
        !moved.has(whole) &&
        !held.has(whole)
      const buffer = own ? whole : bytes.slice().buffer
      moved.add(buffer)
      files.push([key, buffer])
      if (!keep) super.delete(key)
    }
    this.#pending.clear()
    return { message: { type: 'chunks', files }, transfer: [...moved] }
  }
}
