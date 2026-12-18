// The writer of a result/4 store (docs/contracts.md) into memory: what `voxstrata run` writes, as
// the run of the lobule demo (docs/demo/lobule/worker.mjs) has it, laid out as the native writer
// lays it out but with the chunks uncompressed (a store in memory is read without a copy). The
// mesh, the steady perfusion, the vessel trees, the fixed properties, the totals' arrays and the
// run information go with the mesh (`writeResult4Mesh`, `written` 0); each output time its fields,
// its cell values, their extents (the chunk `[T, 2]` of each, written whole again) and the totals
// so far, then `written` (`writeResult4Frame`); the end the run information again and `complete`
// (`writeResult4End`). The fixtures of the tests are written by it too (scripts/fixture-result.ts).
//
// The build has it as `dist/voxstrata-live-store.js` beside the viewer, which the demo's worker
// imports with `Outbox`, the store it writes into and posts from.
import type { FrameMessage, MeshMessage } from '../source/live'
import {
  bytesOf,
  chunkKey,
  putArray,
  putGroup,
  type ArrayNode,
  type MemoryStore,
} from '../source/memory-store'
import type { ResultMeta, RunInfo } from '../source/types'

export { Outbox } from '../source/memory-store'

/**
 * The files a writer reads again to write the next output time, kept in an outbox: the metadata
 * and the extents.
 */
export const RESULT4_KEPT = (key: string): boolean =>
  key.endsWith('/zarr.json') || key.startsWith('/extents/')

type Typed = Float64Array | Uint32Array | Uint8Array | BigUint64Array

/**
 * The array `path` of `shape` in one chunk, holding `values` (none for an array of no elements,
 * whose chunk would have none).
 */
function whole(
  store: MemoryStore,
  path: string,
  dtype: ArrayNode['dtype'],
  shape: number[],
  values: Typed,
  attributes: Record<string, unknown> = {},
): void {
  putArray(store, path, { shape, dtype, chunks: shape.map((n) => Math.max(n, 1)), attributes })
  if (!shape.includes(0))
    store.put(
      chunkKey(
        path,
        shape.map(() => 0),
      ),
      bytesOf(values),
    )
}

/** `[T, n]` in chunks of one time, `[1, n]`: one row of values per output time. */
function rows(store: MemoryStore, path: string, T: number, n: number): void {
  putArray(store, path, { shape: [T, n], dtype: 'float64', chunks: [1, Math.max(n, 1)] })
}

/** The extents of `path` over `T` times: `[T, 2]` in one chunk, NaN where not written. */
function extents(store: MemoryStore, path: string, T: number): void {
  whole(store, `extents/${path}`, 'float64', [T, 2], new Float64Array(2 * T).fill(NaN))
}

/** The smallest and the largest finite value of `values`, NaN without one. */
function extentOf(values: Float64Array): [number, number] {
  let lo = Infinity
  let hi = -Infinity
  for (const v of values) {
    if (!Number.isFinite(v)) continue
    if (v < lo) lo = v
    if (v > hi) hi = v
  }
  return lo <= hi ? [lo, hi] : [NaN, NaN]
}

/** Writes the root attributes: `meta` at `written`, `complete` as given. */
function root(store: MemoryStore, meta: ResultMeta, written: number, complete: boolean): void {
  putGroup(store, '', { ...meta, written, complete })
}

/**
 * Writes what a run has before its first output time: the root attributes of `mesh.meta` at
 * `written` 0, the mesh and the arrays of the output times (no chunk yet), the groups the root
 * names (the totals' arrays of NaN where `mesh.totals` names them), and the run information so far.
 */
export function writeResult4Mesh(store: MemoryStore, mesh: MeshMessage): void {
  const { meta, dimension: dim } = mesh
  const T = mesh.times.length
  const V = mesh.vertices.length / dim
  const N = mesh.cells.length / (dim + 1)
  const C = mesh.cellIds.length
  for (const group of ['mesh', 'mesh/tags', 'mesh/facets', 'fields', 'cells', 'extents']) {
    putGroup(store, group)
  }
  putGroup(store, 'extents/fields')
  putGroup(store, 'extents/cells')
  whole(store, 'time', 'float64', [T], mesh.times)
  whole(store, 'mesh/vertices', 'float64', [V, dim], mesh.vertices)
  whole(store, 'mesh/cells', 'uint32', [N, dim + 1], mesh.cells)
  whole(store, 'mesh/element', 'uint64', [N], mesh.element)
  for (const { name, dim: of } of meta.tags) {
    if (of === dim) {
      const cells = mesh.tags[name] ?? new Uint32Array(0)
      whole(store, `mesh/tags/${name}`, 'uint32', [cells.length], cells)
    } else {
      const facets = mesh.facets[name] ?? new Uint32Array(0)
      whole(store, `mesh/facets/${name}`, 'uint32', [facets.length / dim, dim], facets)
    }
  }
  whole(store, 'cells/element', 'uint64', [C], mesh.cellIds)
  for (const { id } of meta.fields) {
    rows(store, `fields/${id}`, T, V)
    extents(store, `fields/${id}`, T)
  }
  for (const name of meta.cell_values) {
    rows(store, `cells/${name}`, T, C)
    extents(store, `cells/${name}`, T)
  }
  if (mesh.flow) {
    const { pressure, velocity } = mesh.flow
    putGroup(store, 'flow')
    whole(store, 'flow/pressure', 'float64', [pressure.length], pressure, { units: 'Pa' })
    const shape = [velocity.length / dim, dim]
    whole(store, 'flow/velocity', 'float64', shape, velocity, { units: 'um/s' })
  }
  if (mesh.vessels) {
    const { start, end, radius, tree, trees } = mesh.vessels
    putGroup(store, 'vessels', { trees })
    whole(store, 'vessels/start', 'float64', [start.length / 3, 3], start, { units: 'um' })
    whole(store, 'vessels/end', 'float64', [end.length / 3, 3], end, { units: 'um' })
    whole(store, 'vessels/radius', 'float64', [radius.length], radius, { units: 'um' })
    // the index of a segment's tree, of at most four trees: u8, as the native writer has it
    whole(store, 'vessels/tree', 'uint8', [tree.length], Uint8Array.from(tree))
  }
  if (mesh.properties) {
    putGroup(store, 'properties', { names: mesh.properties.map((p) => p.name) })
    for (const { name, units, description, location, values } of mesh.properties) {
      const attributes = { units, description, location }
      whole(store, `properties/${name}`, 'float64', [values.length], values, attributes)
    }
  }
  if (mesh.totals) {
    putGroup(store, 'totals', { names: mesh.totals.map((t) => t.name) })
    // a value per output time, as a run has them
    for (const { name, units, description, values } of mesh.totals) {
      whole(store, `totals/${name}`, 'float64', [values.length], values, { units, description })
    }
  }
  if (mesh.run) putGroup(store, 'run', mesh.run)
  root(store, meta, 0, false)
}

/**
 * Writes output time `frame.index` of the run of `meta` (its root attributes, as given to
 * `writeResult4Mesh`): each field's and cell value's row and extent, the totals so far, then
 * `written` (`index + 1`), as `voxstrata run` raises it after the chunks it counts.
 */
export function writeResult4Frame(store: MemoryStore, frame: FrameMessage, meta: ResultMeta): void {
  const T = meta.times.length
  const t = frame.index
  if (!Number.isInteger(t) || t < 0 || t >= T) {
    throw new Error(`output time ${String(t)} of a run of ${String(T)}`)
  }
  const row = (group: 'fields' | 'cells', name: string, values: Float64Array | undefined) => {
    if (!values) throw new Error(`output time ${String(t)} has no ${group}/${name}`)
    store.put(chunkKey(`${group}/${name}`, [t, 0]), bytesOf(values))
    // the extents of every time so far, the chunk written whole
    const key = chunkKey(`extents/${group}/${name}`, [0, 0])
    const before = store.read(key)
    const table = before
      ? new Float64Array(before.slice().buffer)
      : new Float64Array(2 * T).fill(NaN)
    table.set(extentOf(values), 2 * t)
    store.put(key, bytesOf(table))
  }
  for (const { id } of meta.fields) row('fields', id, frame.fields[id])
  for (const name of meta.cell_values) row('cells', name, frame.cells[name])
  for (const { name, values } of frame.totals ?? []) {
    store.put(chunkKey(`totals/${name}`, [0]), bytesOf(values))
  }
  root(store, meta, t + 1, false)
}

/**
 * Writes the end of the run of `meta`: its run information (`run`, where it has one) and the root
 * attributes at `written`, `complete` where every output time is.
 */
export function writeResult4End(
  store: MemoryStore,
  end: { written: number; run?: RunInfo | null },
  meta: ResultMeta,
): void {
  if (end.run) putGroup(store, 'run', end.run)
  root(store, meta, end.written, end.written === meta.times.length)
}
