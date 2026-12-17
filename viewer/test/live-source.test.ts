// The source of a run in the browser (src/source/live.ts): the store its worker writes
// (src/live/result4-writer.ts) and posts, read as any result/4 store; its updates the worker's.
import { describe, expect, test } from 'vitest'
import {
  RESULT4_KEPT,
  writeResult4End,
  writeResult4Frame,
  writeResult4Mesh,
} from '../src/live/result4-writer'
import {
  createLiveSource,
  LIVE_HREF,
  LiveBudgetError,
  liveBytes,
  type FrameMessage,
  type LiveMessage,
  type LiveWorker,
  type MeshMessage,
} from '../src/source/live'
import { MemoryStore, Outbox } from '../src/source/memory-store'
import type { Update } from '../src/source/updates'
import type { RunInfo } from '../src/source/types'

/**
 * A worker of the protocol of docs/demo/lobule/worker.mjs whose messages the test posts: it writes
 * the run into an outbox and posts its files, then how far it is written.
 */
class FakeWorker implements LiveWorker {
  private readonly target = new EventTarget()
  private readonly outbox = new Outbox(RESULT4_KEPT)
  private meta: MeshMessage['meta'] | undefined
  private written = 0

  addEventListener(type: 'message', listener: (event: MessageEvent<LiveMessage>) => void): void {
    this.target.addEventListener(type, listener as EventListener)
  }

  removeEventListener(type: 'message', listener: (event: MessageEvent<LiveMessage>) => void): void {
    this.target.removeEventListener(type, listener as EventListener)
  }

  post(data: LiveMessage): void {
    this.target.dispatchEvent(new MessageEvent('message', { data }))
  }

  /** Posts what was written, then `written` and `state`. */
  private send(state: Update['state']): void {
    this.post(this.outbox.take().message)
    this.post({ type: 'written', written: this.written, state })
  }

  mesh(message: MeshMessage = mesh()): void {
    writeResult4Mesh(this.outbox, message)
    this.meta = message.meta
    this.written = 0
    this.send('running')
  }

  frame(message: FrameMessage): void {
    if (!this.meta) throw new Error('no mesh')
    writeResult4Frame(this.outbox, message, this.meta)
    this.written = message.index + 1
    this.send('running')
  }

  end(run: RunInfo | null = null): void {
    if (!this.meta) throw new Error('no mesh')
    writeResult4End(this.outbox, { written: this.written, run }, this.meta)
    this.send('done')
  }
}

const MODE = { cores: 3, workers: 2, reason: null }

/** Two triangles, 4 vertices, 2 coarse elements of which one holds cells; 3 output times. */
function mesh(): MeshMessage {
  return {
    type: 'mesh',
    mode: MODE,
    meta: {
      version: 'result/4',
      study: 'SPT on the lobule.study.json',
      scene: 'scene.json',
      dimension: 2,
      refinements: 0,
      times: [0, 60, 120],
      written: 1,
      complete: false,
      fields: [
        { id: 'S', units: 'mM' },
        { id: 'P', units: 'mM' },
      ],
      cell_values: ['protein'],
      tags: [
        { name: 'portal_wall', dim: 1 },
        { name: 'tissue', dim: 2 },
      ],
    },
    times: Float64Array.of(0, 60, 120),
    dimension: 2,
    vertices: Float64Array.of(0, 0, 10, 0, 10, 10, 0, 10),
    cells: Uint32Array.of(0, 1, 2, 0, 2, 3),
    element: BigUint64Array.of(4n, 7n),
    tags: { tissue: Uint32Array.of(0, 1) },
    facets: { portal_wall: Uint32Array.of(0, 1) },
    cellIds: BigUint64Array.of(7n),
    quality: { min_angle_deg: 45 },
    seconds: 0.25,
  }
}

function frame(index: number): FrameMessage {
  return {
    type: 'frame',
    mode: MODE,
    stats: null,
    index,
    time: index * 60,
    fields: {
      S: Float64Array.of(index, index + 0.5, index + 0.25, 1 / 3),
      P: Float64Array.of(-index, 0, 0, 0),
    },
    cells: { protein: Float64Array.of(10 + index) },
    summary: {
      phases: { cells: 0.1, transport: 0.2 },
      fields: {
        S: { total_mass: [1, 2], l2_norm: [3, 4] },
        P: { total_mass: [0, 0.5], l2_norm: [0, 0.1] },
      },
      cells: { count: 1, exchanged: { S: [0, -0.5], P: [0, 0.5] } },
      perfusion: { tag_flows: { portal_wall: 12.5, central_wall: -12.5 } },
    },
    memory: 1 << 20,
    seconds: 1 + index,
  }
}

const RUN: RunInfo = {
  study_file: 'study.json',
  study: { version: 'study/1', scene: 'scene.json' },
  scene: { version: 'scene/1', dimension: 2 },
  voxstrata: { version: '0.1.0', commit: '0123456789ab' },
  sbmlsim_core: '0.64.0',
  petsc_options: [],
  solver: { linear_rtol: 1e-10 },
  processes: 1,
  threads: { count: 1, source: 'default' },
  partition: { partitioner: 'simple', imbalance: { owned_vertices: 1, halo: 1 } },
  phases: { setup: 1, transport: 2 },
  started: '2026-12-03T11:59:57Z',
  finished: '2026-12-03T12:00:00Z',
}

/** The updates of `source` from now on. */
function updatesOf(source: { updates: { subscribe(fn: (u: Update) => void): () => void } }) {
  const seen: Update[] = []
  source.updates.subscribe((u) => seen.push(u))
  return seen
}

describe('live source', () => {
  test('live_source_reads_the_store_its_worker_writes', async () => {
    const worker = new FakeWorker()
    const store = new MemoryStore()
    const opening = createLiveSource(worker, { store })
    const posted = mesh()
    worker.mesh(posted)
    const source = await opening
    expect(source.kind).toBe('live')
    expect(source.href).toBe(LIVE_HREF)
    expect(source.meta.study).toBe('SPT on the lobule.study.json')
    expect(source.meta.scene).toBe('scene.json')
    // what every source has: the frame, the variables and what it can show
    expect(source.title).toBe('SPT on the lobule')
    expect(source.dimension).toBe(2)
    expect(source.box).toEqual({ min: [0, 0, 0], max: [10, 10, 0] })
    expect(source.layers().map((l) => l.key)).toEqual(['field:S', 'field:P', 'cells:protein'])
    expect(source.caps).toEqual({
      edges: true,
      tags: true,
      flow: false,
      vessels: false,
      slide: false,
      levels: false,
    })
    expect(source.written()).toBe(0)
    expect(source.meta.written).toBe(0)
    expect(source.meta.complete).toBe(false)
    expect(Array.from(source.times)).toEqual([0, 60, 120])
    expect(source.mesh.vertices).toEqual(posted.vertices)
    expect(source.mesh.dimension).toBe(2)
    expect(source.mesh.cells).toEqual(posted.cells)
    expect(source.mesh.element).toEqual(posted.element)
    expect(source.cellElement).toEqual(posted.cellIds)
    expect(source.mesh.tags).toEqual([{ name: 'tissue', cells: posted.tags.tissue }])
    expect(source.mesh.facets).toEqual([
      { name: 'portal_wall', vertices: posted.facets.portal_wall },
    ])
    await expect(source.field('S', 0)).rejects.toThrow(/time index 0 is not written \(0 of 3\)/)

    let changes = 0
    const off = source.on('change', () => changes++)
    const first = frame(0)
    worker.frame(first)
    await expect.poll(() => source.written()).toBe(1)
    expect(changes).toBe(1)
    expect(source.meta.written).toBe(1)
    worker.frame(frame(1))
    await expect.poll(() => source.written()).toBe(2)
    expect(changes).toBe(2)
    // the posted values, bit for bit, in the page's store
    expect(await source.field('S', 0)).toEqual(first.fields.S)
    const S = first.fields.S ?? new Float64Array()
    expect(store.read('/fields/S/c/0/0')).toEqual(
      new Uint8Array(S.buffer, S.byteOffset, S.byteLength),
    )
    expect(Array.from(await source.field('S', 1))).toEqual([1, 1.5, 1.25, 1 / 3])
    expect(Array.from(await source.cells('protein', 1))).toEqual([11])
    await expect(source.field('S', 2)).rejects.toThrow(/time index 2 is not written/)
    await expect(source.field('X', 0)).rejects.toThrow(/no field X/)
    await expect(source.cells('X', 0)).rejects.toThrow(/no cell value X/)
    // the extents of the times written: their finite values
    expect(Array.from(await source.extents({ kind: 'field', id: 'S' }))).toEqual([
      0,
      0.5,
      1 / 3,
      1.5,
    ])
    expect(Array.from(await source.extents({ kind: 'field', id: 'P' })).slice(2)).toEqual([-1, 0])
    expect(Array.from(await source.extents({ kind: 'cells', id: 'protein' })).slice(0, 2)).toEqual([
      10, 10,
    ])
    await expect(source.extents({ kind: 'field', id: 'X' })).rejects.toThrow(/no field X/)
    const aborted = new AbortController()
    aborted.abort()
    await expect(source.field('S', 0, aborted.signal)).rejects.toThrow()

    // a refresh finds nothing new: the times come with the worker's updates
    await source.refresh()
    expect(changes).toBe(2)

    worker.frame(frame(2))
    worker.end()
    await expect.poll(() => source.meta.complete).toBe(true)
    expect(source.written()).toBe(3)
    // the run is over: the source no longer listens
    worker.post({ type: 'written', written: 4, state: 'running' })
    expect(source.written()).toBe(3)
    off()
  })

  test('live_source_passes_the_flow_and_the_vessels_the_run_writes', async () => {
    // a run which writes none has none
    const without = new FakeWorker()
    const opening = createLiveSource(without)
    without.mesh()
    const plain = await opening
    expect(plain.flow).toBeUndefined()
    expect(plain.vessels).toBeUndefined()
    // a run which writes them
    const worker = new FakeWorker()
    const opened = createLiveSource(worker)
    const flow = { pressure: Float64Array.of(1, 2, 3, 4), velocity: Float64Array.of(1, 0, 0, 1) }
    const vessels = {
      start: Float64Array.of(0, 0, 0),
      end: Float64Array.of(10, 0, 0),
      radius: Float64Array.of(2),
      tree: Uint32Array.of(0),
      trees: ['A'],
    }
    const posted = mesh()
    worker.mesh({ ...posted, meta: { ...posted.meta, flow: true, vessels: true }, flow, vessels })
    const source = await opened
    expect(source.flow).toEqual(flow)
    expect(source.vessels).toEqual(vessels)
  })

  test('live_source_passes_the_properties_the_totals_and_the_run_information', async () => {
    // a run which writes none has no properties, no totals and no run information
    const without = new FakeWorker()
    const opening = createLiveSource(without)
    without.mesh()
    const plain = await opening
    expect(plain.properties).toBeUndefined()
    expect('totals' in plain).toBe(false)
    expect(await plain.record()).toBeNull()
    // the properties with the mesh, the totals so far with each time, the run information at
    // the end
    const worker = new FakeWorker()
    const opened = createLiveSource(worker)
    const properties = [
      {
        name: 'mesh.volume',
        units: 'um^2',
        description: 'the area of the cell',
        location: 'cell' as const,
        values: Float64Array.of(0.5, 0.25),
      },
    ]
    const totals = (amounts: number[]) => [
      {
        name: 'S.amount',
        units: 'mM*um^2',
        description: 'the amount of S in the domain, int phi c',
        values: Float64Array.from(amounts),
      },
    ]
    const posted = mesh()
    const meta = { ...posted.meta, properties: true, totals: true, run: true }
    worker.mesh({ ...posted, meta, properties, totals: totals([NaN, NaN, NaN]), run: RUN })
    const source = await opened
    expect(source.properties).toEqual(properties)
    expect((await source.totals?.())?.series[0]?.values).toEqual(Float64Array.of(NaN, NaN, NaN))
    const first = totals([1, NaN, NaN])
    worker.frame({ ...frame(0), totals: first })
    await expect.poll(() => source.written()).toBe(1)
    // the totals over the run's output times
    expect(await source.totals?.()).toEqual({ time: source.times, series: first })
    worker.frame({ ...frame(1), totals: totals([1, 2, NaN]) })
    await expect.poll(() => source.written()).toBe(2)
    expect((await source.totals?.())?.series[0]?.values).toEqual(Float64Array.of(1, 2, NaN))
    // no run information before the end
    expect(await source.record()).toBeNull()
    worker.frame(frame(2))
    worker.end(RUN)
    await expect.poll(() => source.meta.complete).toBe(true)
    expect(await source.record()).toEqual({ kind: 'fem', info: RUN, scene: source.meta.scene })
  })

  test('live_source_rejects_an_error_before_the_mesh', async () => {
    const worker = new FakeWorker()
    const opening = createLiveSource(worker)
    worker.post({ type: 'error', message: 'the veins touch' })
    await expect(opening).rejects.toThrow('the veins touch')
  })

  test('live_source_keeps_its_times_after_an_error', async () => {
    const worker = new FakeWorker()
    const opening = createLiveSource(worker)
    worker.mesh()
    const source = await opening
    const seen = updatesOf(source)
    worker.frame(frame(0))
    worker.post({ type: 'error', message: 'a trap' })
    worker.frame(frame(1))
    await expect.poll(() => source.written()).toBe(1)
    expect(seen).toEqual([
      { written: 0, state: 'running' },
      { written: 1, state: 'running' },
      { written: 1, state: 'failed' },
    ])
    expect(source.meta.complete).toBe(false)
    expect(Array.from(await source.cells('protein', 0))).toEqual([10])
  })

  test('live_source_reports_written_going_back', async () => {
    const worker = new FakeWorker()
    const errors: string[] = []
    const opening = createLiveSource(worker, { onError: (message) => errors.push(message) })
    worker.mesh()
    const source = await opening
    worker.frame(frame(0))
    worker.post({ type: 'written', written: 0, state: 'running' })
    expect(errors).toEqual(['the worker posted 0 output times written after 1'])
    // it no longer listens: the times so far stay
    worker.frame(frame(1))
    await expect.poll(() => source.written()).toBe(1)
    expect(errors).toHaveLength(1)
  })

  test('live_source_close_ends_it', async () => {
    const worker = new FakeWorker()
    const opening = createLiveSource(worker)
    worker.mesh()
    const source = await opening
    const seen = updatesOf(source)
    worker.frame(frame(0))
    await expect.poll(() => source.written()).toBe(1)
    source.close()
    worker.frame(frame(1))
    expect(source.written()).toBe(1)
    expect(seen.at(-1)).toEqual({ written: 1, state: 'stopped' })
    // a run the page gives up for an error ends failed
    const other = new FakeWorker()
    const next = createLiveSource(other)
    other.mesh()
    const failed = await next
    const told = updatesOf(failed)
    failed.close('failed')
    expect(told).toEqual([
      { written: 0, state: 'running' },
      { written: 0, state: 'failed' },
    ])
  })

  test('live_source_aborted_before_the_mesh', async () => {
    const worker = new FakeWorker()
    const controller = new AbortController()
    const opening = createLiveSource(worker, { signal: controller.signal })
    controller.abort()
    await expect(opening).rejects.toMatchObject({ name: 'AbortError' })
    // a mesh after the abort (of the next run) is not this source's
    const next = createLiveSource(worker)
    worker.mesh()
    expect((await next).written()).toBe(0)
  })

  test('live_source_refuses_a_run_beyond_its_budget', async () => {
    const posted = mesh()
    // 3 times of 2 fields of 4 vertices and 1 cell value of 1 element, 8 bytes each
    const bytes = liveBytes(posted.meta, 4, 1)
    expect(bytes).toBe(3 * (2 * 4 + 1) * 8)
    const worker = new FakeWorker()
    const opening = createLiveSource(worker, { maxBytes: bytes - 1 })
    worker.mesh(posted)
    await expect(opening).rejects.toBeInstanceOf(LiveBudgetError)
    await expect(opening).rejects.toThrow(/would keep .* in the browser/)
    const fits = createLiveSource(worker, { maxBytes: bytes })
    worker.mesh()
    expect((await fits).written()).toBe(0)
  })
})
