// A run in the browser writes the stores every other source reads (src/live/result4-writer.ts,
// src/live/voxel-writer.ts) into memory (src/source/memory-store.ts): replayed from the golden
// stores of @voxstrata/contract, as the workers would post them, a memory store reads as the
// golden one; and a live source follows its worker's `written` messages.
import { readdir, readFile } from 'node:fs/promises'
import { join, relative } from 'node:path'
import * as zarr from 'zarrita'
import { afterAll, beforeAll, describe, expect, test } from 'vitest'
import { serve, type Served } from '../scripts/serve'
import { writeResult4End, writeResult4Frame, writeResult4Mesh } from '../src/live/result4-writer'
import { levelDims, writeVoxelArrays, writeVoxelOutput, type Dims } from '../src/live/voxel-writer'
import {
  createLiveSource,
  type FrameMessage,
  type LiveMessage,
  type LiveWorker,
  type MeshMessage,
} from '../src/source/live'
import { MemoryStore, Outbox } from '../src/source/memory-store'
import type { Update } from '../src/source/updates'
import { openVoxelSource } from '../src/source/voxel'
import { openZarrResult } from '../src/source/zarr'
import type { MeshSource, ResultMeta, RunInfo, Total, VoxelSource } from '../src/source/types'
import { RESULT4_KEPT } from '../src/live/result4-writer'
import { openVoxelStore } from '../voxel/store/open'
import { goldenDir, type GoldenCase } from './golden'

const FEM: GoldenCase[] = ['fem-2d-lobule', 'fem-3d-lobule', 'fem-vessels']
// voxel-vessels writes some images from a coarser level at some times, which a run in the browser
// never does
const VOXEL: GoldenCase[] = ['voxel-lobule']

const served = new Map<GoldenCase, Served>()
beforeAll(async () => {
  for (const name of [...FEM, ...VOXEL]) served.set(name, await serve(goldenDir(name)))
})
afterAll(async () => {
  await Promise.all([...served.values()].map((s) => s.close()))
})

/** The URL of the golden store `name`. */
function urlOf(name: GoldenCase): string {
  const at = served.get(name)
  if (!at) throw new Error(`${name} is not served`)
  return `${at.url}result.zarr`
}

const MODE = { cores: 1, workers: 0, reason: null }

/** The first message of the run of `golden`, as the worker has it before the first output. */
async function meshOf(golden: MeshSource): Promise<MeshMessage> {
  const totals = golden.totals ? (await golden.totals()).series : undefined
  const record = await golden.record()
  return {
    type: 'mesh',
    mode: MODE,
    meta: { ...golden.meta, written: 0, complete: false },
    times: golden.times,
    dimension: golden.dimension,
    vertices: golden.mesh.vertices,
    cells: golden.mesh.cells,
    // a store's elements are u64
    element: golden.mesh.element as BigUint64Array,
    tags: Object.fromEntries(golden.mesh.tags.map((t) => [t.name, t.cells])),
    facets: Object.fromEntries(golden.mesh.facets.map((t) => [t.name, t.vertices])),
    cellIds: golden.cellElement,
    ...(golden.flow ? { flow: golden.flow } : {}),
    ...(golden.vessels ? { vessels: golden.vessels } : {}),
    ...(golden.properties ? { properties: [...golden.properties] } : {}),
    // the totals' names at the setup: their values come with each output time
    ...(totals ? { totals: totals.map((t) => ({ ...t, values: t.values.map(() => NaN) })) } : {}),
    ...(record?.kind === 'fem' ? { run: record.info } : {}),
    quality: {},
    seconds: 0,
  }
}

/** Output time `t` of the run of `golden`, with its totals so far (NaN beyond). */
async function frameOf(golden: MeshSource, t: number, totals?: Total[]): Promise<FrameMessage> {
  const fields: Record<string, Float64Array> = {}
  for (const { id } of golden.meta.fields) fields[id] = (await golden.field(id, t)).slice()
  const cells: Record<string, Float64Array> = {}
  for (const name of golden.meta.cell_values) cells[name] = (await golden.cells(name, t)).slice()
  return {
    type: 'frame',
    mode: MODE,
    stats: null,
    index: t,
    time: golden.times[t] ?? NaN,
    fields,
    cells,
    summary: { phases: {}, fields: {} },
    ...(totals
      ? {
          totals: totals.map((x) => ({ ...x, values: x.values.map((v, i) => (i <= t ? v : NaN)) })),
        }
      : {}),
    memory: 0,
    seconds: t,
  }
}

/** The run information of `source`, if it has its record. */
async function runOf(source: MeshSource): Promise<RunInfo | null> {
  const record = await source.record()
  return record?.kind === 'fem' ? record.info : null
}

/** The run of `golden` written into a memory store as its worker writes it, to its end. */
async function replayFem(golden: MeshSource): Promise<{ store: MemoryStore; meta: ResultMeta }> {
  const store = new MemoryStore()
  const mesh = await meshOf(golden)
  writeResult4Mesh(store, mesh)
  const totals = golden.totals ? (await golden.totals()).series : undefined
  for (let t = 0; t < golden.written(); t++) {
    writeResult4Frame(store, await frameOf(golden, t, totals), mesh.meta)
  }
  writeResult4End(store, { written: golden.written(), run: await runOf(golden) }, mesh.meta)
  return { store, meta: mesh.meta }
}

describe('a run in the browser on a mesh', () => {
  test.each(FEM)('a_fem_run_in_memory_reads_as_the_golden_store (%s)', async (name) => {
    const golden = await openZarrResult(urlOf(name))
    const { store } = await replayFem(golden)
    const live = await openZarrResult(store, { kind: 'live' })
    expect(live.kind).toBe('live')
    expect(live.meta).toEqual(golden.meta)
    expect(live.times).toEqual(golden.times)
    expect(live.layers()).toEqual(golden.layers())
    expect(live.written()).toBe(golden.written())
    expect(live.mesh).toEqual(golden.mesh)
    expect(live.cellElement).toEqual(golden.cellElement)
    expect(live.flow).toEqual(golden.flow)
    expect(live.vessels).toEqual(golden.vessels)
    expect(live.properties).toEqual(golden.properties)
    for (let t = 0; t < golden.written(); t++) {
      for (const { id } of golden.meta.fields) {
        expect(await live.field(id, t), `${id} at ${String(t)}`).toEqual(await golden.field(id, t))
      }
      for (const cell of golden.meta.cell_values) {
        expect(await live.cells(cell, t), `${cell} at ${String(t)}`).toEqual(
          await golden.cells(cell, t),
        )
      }
    }
    for (const { kind, id, key } of golden.layers()) {
      if (kind !== 'field' && kind !== 'cells') continue
      const layer = { kind, id }
      expect(await live.extents(layer), key).toEqual(await golden.extents(layer))
    }
    expect(await live.totals?.()).toEqual(await golden.totals?.())
    expect(await live.record()).toEqual(await golden.record())
  })

  test('a_live_run_has_no_record_before_its_end', async () => {
    const golden = await openZarrResult(urlOf('fem-2d-lobule'))
    const store = new MemoryStore()
    const mesh = await meshOf(golden)
    writeResult4Mesh(store, mesh)
    writeResult4Frame(store, await frameOf(golden, 0), mesh.meta)
    const live = await openZarrResult(store, { kind: 'live' })
    expect(live.written()).toBe(1)
    expect(live.meta.complete).toBe(false)
    expect(await live.record()).toBeNull()
    // the times not reached have no extents yet, the totals NaN there
    expect(await live.extents({ kind: 'field', id: 'S' })).toHaveLength(2)
  })
})

/** The files of `dir` by their key in a store, read into memory. */
async function filesOf(dir: string): Promise<Map<string, Uint8Array>> {
  const files = new Map<string, Uint8Array>()
  const walk = async (at: string): Promise<void> => {
    for (const entry of await readdir(at, { withFileTypes: true })) {
      const path = join(at, entry.name)
      if (entry.isDirectory()) await walk(path)
      else files.set('/' + relative(dir, path), new Uint8Array(await readFile(path)))
    }
  }
  await walk(dir)
  return files
}

/** Level `k` of `image` of the store `root` at time `t` (`null` a property), x fastest. */
async function levelValues(
  root: zarr.Location<zarr.AsyncReadable>,
  image: string,
  k: number,
  t: number | null,
): Promise<{ dims: Dims; values: Float32Array }> {
  const array = await zarr.open.v3(root.resolve(`${image}/${String(k)}`), { kind: 'array' })
  if (!array.is('float32')) throw new Error(`${image} is ${array.dtype}`)
  const space = t === null ? array.shape : array.shape.slice(1)
  const [nz = 1, ny = 1, nx = 1] = space
  const chunk = await zarr.get(array, t === null ? null : [t, null, null, null])
  return { dims: [nx, ny, nz], values: Float32Array.from(chunk.data) }
}

/** Every brick of every level of every image of `a` at every time equals that of `b`. */
async function sameBricks(a: VoxelSource, b: VoxelSource): Promise<number> {
  let compared = 0
  for (const image of [...b.meta.fields, ...b.meta.properties]) {
    const times = image.kind === 'field' ? b.meta.times.map((_, t) => t) : [null]
    for (const level of image.levels) {
      const [nz = 1, ny = 1, nx = 1] = level.shape.slice(-3)
      for (const t of times) {
        for (let z = 0; z < Math.ceil(nz / 64); z++)
          for (let y = 0; y < Math.ceil(ny / 64); y++)
            for (let x = 0; x < Math.ceil(nx / 64); x++) {
              const brick: [number, number, number] = [x, y, z]
              const at = `${image.name} level ${String(level.level)} t ${String(t)} ${brick.join(',')}`
              const got = await a.store.chunk(image.name, level.level, t, brick)
              expect(got, at).toEqual(await b.store.chunk(image.name, level.level, t, brick))
              compared++
            }
      }
    }
  }
  return compared
}

describe('a run in the browser on voxels', () => {
  test.each(VOXEL)('a_voxel_run_in_memory_reads_as_the_golden_store (%s)', async (name) => {
    const golden = await openVoxelSource(urlOf(name))
    const files = await filesOf(join(goldenDir(name), 'result.zarr'))
    const source = new MemoryStore()
    for (const [key, bytes] of files) source.put(key, bytes)
    const goldenRoot = zarr.root(source as zarr.AsyncReadable)
    // the store's metadata but the images' levels, as the run writes them before its outputs
    const store = new MemoryStore()
    const images = [
      ...golden.meta.fields.map((i) => `fields/${i.name}`),
      ...golden.meta.properties.map((i) => `properties/${i.name}`),
    ]
    const ofImage = (key: string) => images.some((i) => new RegExp(`^/${i}/\\d+/`).test(key))
    for (const [key, bytes] of files) if (!ofImage(key)) store.put(key, bytes)
    const T = golden.meta.times.length
    for (const image of [...golden.meta.fields, ...golden.meta.properties]) {
      const path = `${image.kind === 'field' ? 'fields' : 'properties'}/${image.name}`
      const dims = image.levels.map((l) => {
        const [nz = 1, ny = 1, nx = 1] = l.shape.slice(-3)
        return [nx, ny, nz] as Dims
      })
      expect(levelDims(dims[0] ?? [1, 1, 1])).toEqual(dims)
      writeVoxelArrays(store, path, dims, image.kind === 'field' ? T : null)
      for (const t of image.kind === 'field' ? golden.meta.times.map((_, i) => i) : [null]) {
        // levels written from the finest written at that time on, as the golden store is
        const held = image.levels.filter((l) => l.ranges[t ?? 0] != null).map((l) => l.level)
        if (held.length === 0) continue
        const all = await Promise.all(
          image.levels.map((l) => levelValues(goldenRoot, path, l.level, t)),
        )
        const [first, ...coarse] = all
        if (!first || held[0] !== 0) throw new Error(`${path} is not written from level 0`)
        writeVoxelOutput(store, path, t ?? 0, first.values, first.dims, coarse)
      }
    }
    const live = await openVoxelSource(store)
    try {
      expect(live.meta.times).toEqual(golden.meta.times)
      expect(live.layers()).toEqual(golden.layers())
      expect(live.written()).toBe(golden.written())
      const levels = (s: VoxelSource) =>
        [...s.meta.fields, ...s.meta.properties].map((i) => [i.name, i.levels])
      expect(levels(live)).toEqual(levels(golden))
      expect(await sameBricks(live, golden)).toBeGreaterThan(0)
    } finally {
      live.close()
      golden.close()
    }
  })

  test('a_grid_beyond_one_chunk_is_cut_into_chunks', async () => {
    const store = new MemoryStore()
    const dims: Dims = [130, 130, 130]
    const pyramid = levelDims(dims)
    expect(pyramid).toEqual([
      [130, 130, 130],
      [65, 65, 65],
      [33, 33, 33],
    ])
    writeVoxelArrays(store, 'fields/x', pyramid, 2)
    store.put(
      '/zarr.json',
      new TextEncoder().encode(
        JSON.stringify({
          zarr_format: 3,
          node_type: 'group',
          attributes: {
            voxstrata: {
              contract: 'result/5',
              grid: { min_um: [0, 0, 0], voxel_um: 1, dims },
              times: [0, 1],
              fields: ['x'],
              properties: [],
              mri_level: null,
            },
          },
        }),
      ),
    )
    store.put(
      '/fields/x/zarr.json',
      new TextEncoder().encode(
        JSON.stringify({
          zarr_format: 3,
          node_type: 'group',
          attributes: {
            ome: {
              version: '0.5',
              multiscales: [{ name: 'x', datasets: pyramid.map((_, k) => ({ path: String(k) })) }],
            },
          },
        }),
      ),
    )
    const fill = ([nx, ny, nz]: Dims, value: (x: number, y: number, z: number) => number) => {
      const out = new Float32Array(nx * ny * nz)
      for (let z = 0; z < nz; z++)
        for (let y = 0; y < ny; y++)
          for (let x = 0; x < nx; x++) out[x + nx * (y + ny * z)] = value(x, y, z)
      return out
    }
    // exact in float32: below 2^24
    const v = (x: number, y: number, z: number) => x + 256 * y + 65536 * z
    const coarse = pyramid.slice(1).map((d) => ({ dims: d, values: fill(d, () => 7) }))
    writeVoxelOutput(store, 'fields/x', 0, fill(dims, v), dims, coarse)
    // at the second time one voxel only: the chunks of NaN alone are not stored
    const one = fill(dims, (x, y, z) => (x === 129 && y === 0 && z === 0 ? 5 : NaN))
    const none = pyramid.slice(1).map((d) => ({ dims: d, values: fill(d, () => NaN) }))
    writeVoxelOutput(store, 'fields/x', 1, one, dims, none)
    const keys = [...store].map(([key]) => key)
    const chunks = (k: number, t: number) =>
      keys.filter((key) => key.startsWith(`/fields/x/${String(k)}/c/${String(t)}/`))
    expect(chunks(0, 0)).toHaveLength(27)
    expect(chunks(1, 0)).toHaveLength(8)
    expect(chunks(2, 0)).toHaveLength(1)
    expect(chunks(0, 1)).toEqual(['/fields/x/0/c/1/0/0/2'])
    expect(chunks(1, 1)).toEqual([])
    const opened = await openVoxelStore(store)
    const image = opened.meta.fields[0]
    expect(image?.levels.map((l) => l.ranges)).toEqual([
      [
        [0, v(129, 129, 129)],
        [5, 5],
      ],
      [[7, 7], null],
      [[7, 7], null],
    ])
    const corner = await opened.chunk('x', 0, 0, [2, 2, 2])
    if (corner === 'absent') throw new Error('the corner brick is absent')
    // voxel (129, 129, 129) is (1, 1, 1) of the brick; past the grid's edge NaN
    expect(corner[1 + 64 * (1 + 64 * 1)]).toBe(v(129, 129, 129))
    expect(corner[2 + 64 * (1 + 64 * 1)]).toBeNaN()
    const middle = await opened.chunk('x', 0, 0, [1, 0, 1])
    if (middle === 'absent') throw new Error('the middle brick is absent')
    expect(middle[3 + 64 * (4 + 64 * 5)]).toBe(v(67, 4, 69))
    expect(await opened.chunk('x', 0, 1, [0, 0, 0])).toBe('absent')
    expect(await opened.chunk('x', 1, 1, [0, 0, 0])).toBe('absent')
  })
})

/** A worker of the protocol of docs/demo/lobule/worker.mjs whose messages the test posts. */
class FakeWorker implements LiveWorker {
  private readonly target = new EventTarget()

  addEventListener(type: 'message', listener: (event: MessageEvent<LiveMessage>) => void): void {
    this.target.addEventListener(type, listener as EventListener)
  }

  removeEventListener(type: 'message', listener: (event: MessageEvent<LiveMessage>) => void): void {
    this.target.removeEventListener(type, listener as EventListener)
  }

  post(data: LiveMessage): void {
    this.target.dispatchEvent(new MessageEvent('message', { data }))
  }
}

describe('a live source', () => {
  test('updates_follow_the_worker', async () => {
    const golden = await openZarrResult(urlOf('fem-2d-lobule'))
    const worker = new FakeWorker()
    const outbox = new Outbox(RESULT4_KEPT)
    const send = (written: number, state: Update['state']) => {
      worker.post(outbox.take().message)
      worker.post({ type: 'written', written, state })
    }
    const opening = createLiveSource(worker)
    const mesh = await meshOf(golden)
    writeResult4Mesh(outbox, mesh)
    send(0, 'running')
    const source = await opening
    expect(source.kind).toBe('live')
    expect(source.written()).toBe(0)
    const seen: Update[] = []
    source.updates.subscribe((u) => seen.push(u))
    let changes = 0
    source.on('change', () => changes++)
    const totals = golden.totals ? (await golden.totals()).series : undefined
    const T = golden.written()
    for (let t = 0; t < T; t++) {
      writeResult4Frame(outbox, await frameOf(golden, t, totals), mesh.meta)
      send(t + 1, 'running')
    }
    writeResult4End(outbox, { written: T, run: await runOf(golden) }, mesh.meta)
    send(T, 'done')
    expect(seen).toEqual([
      { written: 0, state: 'running' },
      ...Array.from({ length: T }, (_, t) => ({ written: t + 1, state: 'running' })),
      { written: T, state: 'done' },
    ])
    // the source reads each update from its store
    await expect.poll(() => source.meta.complete).toBe(true)
    expect(source.written()).toBe(T)
    expect(changes).toBeGreaterThan(0)
    expect(await source.field('S', T - 1)).toEqual(await golden.field('S', T - 1))
    expect(await source.record()).toEqual(await golden.record())
    source.close()
  })
})
