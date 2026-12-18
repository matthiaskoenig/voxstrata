// The writer of the images of a result/5 store (docs/contracts.md, docs/methods/voxel/store.md)
// into memory: each level of an image an array of float32 (fill NaN) in chunks of 64^3 voxels,
// one output time each for a field, the whole axis where it is shorter (a grid of 60 voxels a side
// is one chunk of its own size, not padded to 64), the bytes uncompressed, unsharded; the chunk
// keys `c/<t>/<z>/<y>/<x>`, which are the native writer's (its shards') only where a level fits one
// chunk. As the native writer, it stores no chunk of NaN alone, and keeps each level's `range`
// (`[min, max]` of its finite values, per output time for a field, `null` without one) in its
// metadata. The levels come from the run: `VoxelSimulation.levels(id)` of @voxstrata/wasm, `[]`
// where level 0 fits a chunk.
import {
  bytesOf,
  chunkKey,
  putArray,
  putJson,
  readJson,
  type MemoryStore,
} from '../source/memory-store'

/** The voxels of a grid or a level per axis: x, y, z. */
export type Dims = [number, number, number]

/** The edge of a chunk, voxels. */
export const CHUNK = 64

type Range = [number, number] | null

/**
 * The levels of a grid of `dims`: level 0 the grid, each next one each axis halved rounding up,
 * until one fits a chunk (`contracts::level_dims`).
 */
export function levelDims(dims: Dims): Dims[] {
  const levels: Dims[] = [dims]
  let at = dims
  while (at.some((n) => n > CHUNK)) {
    at = at.map((n) => Math.ceil(n / 2)) as Dims
    levels.push(at)
  }
  return levels
}

/** The shape of a chunk of a level of `dims`: 64 per axis, the axis where it is shorter. */
function chunkOf([nx, ny, nz]: Dims): [number, number, number] {
  return [Math.min(CHUNK, nz), Math.min(CHUNK, ny), Math.min(CHUNK, nx)]
}

/**
 * Writes the metadata of the levels of `image` (its path, `fields/<name>` or
 * `properties/<name>`), one per entry of `levels` (their dims, level 0 first): over `times`
 * output times for a field, `null` for a property; each level's `range` not yet known, with the
 * level's other `attributes` (`units`).
 */
export function writeVoxelArrays(
  store: MemoryStore,
  image: string,
  levels: Dims[],
  times: number | null,
  attributes: Record<string, unknown> = {},
): void {
  levels.forEach((dims, k) => {
    const [nx, ny, nz] = dims
    const timed = times !== null
    putArray(store, `${image}/${String(k)}`, {
      shape: timed ? [times, nz, ny, nx] : [nz, ny, nx],
      dtype: 'float32',
      chunks: timed ? [1, ...chunkOf(dims)] : chunkOf(dims),
      attributes: { ...attributes, range: timed ? Array<Range>(times).fill(null) : null },
      dimensionNames: timed ? ['t', 'z', 'y', 'x'] : ['z', 'y', 'x'],
    })
  })
}

/** What `writeVoxelOutput` reads of a level's metadata. */
interface LevelNode {
  shape: number[]
  chunk_grid: { configuration: { chunk_shape: number[] } }
  attributes: { range?: Range | Range[] } & Record<string, unknown>
}

/** The smallest and the largest finite value of `values`, `null` without one. */
function rangeOf(values: Float32Array): Range {
  let lo = Infinity
  let hi = -Infinity
  for (const v of values) {
    if (!Number.isFinite(v)) continue
    if (v < lo) lo = v
    if (v > hi) hi = v
  }
  return lo <= hi ? [lo, hi] : null
}

/** Whether `values` holds a value other than NaN, the fill value. */
function held(values: Float32Array): boolean {
  for (const v of values) if (v === v) return true
  return false
}

/**
 * Writes `image` (its path, `fields/<name>` or `properties/<name>`, its levels' metadata written
 * by `writeVoxelArrays`) at output time `t` (of a field; a property has none): level 0 of `dims`
 * (x, y, z), its values x fastest, and the coarser `levels` from level 1 on, as the run gives them
 * (none where level 0 fits a chunk, or where the run has no coarse levels of the image), each cut
 * into its chunks, a chunk of NaN alone not stored, and each level's range at `t`.
 */
export function writeVoxelOutput(
  store: MemoryStore,
  image: string,
  t: number,
  level0: Float32Array,
  dims: Dims,
  levels: { dims: Dims; values: Float32Array }[],
): void {
  for (const [k, level] of [{ dims, values: level0 }, ...levels].entries()) {
    const path = `${image}/${String(k)}`
    const node = readJson(store, `${path}/zarr.json`) as LevelNode | undefined
    if (!node) throw new Error(`${image} has no level ${String(k)}`)
    const timed = node.shape.length === 4
    const [nx, ny, nz] = level.dims
    const space = node.shape.slice(timed ? 1 : 0).join(',')
    if (space !== [nz, ny, nx].join(',') || level.values.length !== nx * ny * nz) {
      throw new Error(
        `level ${String(k)} of ${image} is [${space}] (z, y, x), not ${String(level.values.length)} ` +
          `values of ${level.dims.join(' x ')} (x, y, z)`,
      )
    }
    if (timed && (!Number.isInteger(t) || t < 0 || t >= (node.shape[0] ?? 0))) {
      throw new Error(`${image} has no output time ${String(t)}`)
    }
    const [cz = 1, cy = 1, cx = 1] = node.chunk_grid.configuration.chunk_shape.slice(timed ? 1 : 0)
    const whole = cz === nz && cy === ny && cx === nx
    for (let z0 = 0; z0 < nz; z0 += cz)
      for (let y0 = 0; y0 < ny; y0 += cy)
        for (let x0 = 0; x0 < nx; x0 += cx) {
          const coords = [z0 / cz, y0 / cy, x0 / cx]
          const key = chunkKey(path, timed ? [t, ...coords] : coords)
          // a level of one chunk is its own chunk; else the chunk is copied out, NaN past the edge
          const chunk = whole
            ? level.values
            : cut(level.values, level.dims, [x0, y0, z0], cx, cy, cz)
          if (held(chunk)) store.put(key, bytesOf(chunk))
          else store.delete(key)
        }
    const range = rangeOf(level.values)
    const ranges = node.attributes.range
    if (timed) {
      const T = node.shape[0] ?? 0
      const next = Array.isArray(ranges) && ranges.length === T ? [...(ranges as Range[])] : []
      while (next.length < T) next.push(null)
      next[t] = range
      node.attributes.range = next
    } else {
      node.attributes.range = range
    }
    putJson(store, `${path}/zarr.json`, node)
  }
}

/** The chunk of `cx * cy * cz` voxels of `values` (of `dims`) from `at`, NaN past the edge. */
function cut(
  values: Float32Array,
  [nx, ny, nz]: Dims,
  [x0, y0, z0]: Dims,
  cx: number,
  cy: number,
  cz: number,
): Float32Array {
  const out = new Float32Array(cx * cy * cz).fill(NaN)
  const w = Math.min(cx, nx - x0)
  for (let z = 0; z < Math.min(cz, nz - z0); z++)
    for (let y = 0; y < Math.min(cy, ny - y0); y++) {
      const from = x0 + nx * (y0 + y + ny * (z0 + z))
      out.set(values.subarray(from, from + w), cx * (y + cy * z))
    }
  return out
}
