import { unzipSync } from 'fflate'
import { expect, test, vi } from 'vitest'
import scene from '@voxstrata/wasm/live/hcc/scene.json'
import study from '@voxstrata/wasm/live/hcc/4nM.study.json'
import {
  configure,
  previewRun,
  categories,
  defaultCpuThreads,
  record,
  defaults as exclusiveDefaults,
  properties,
  DAY,
  type HccMessage,
  type HccRuntime,
} from '../src/live/hcc'
import { archive, HCC_KEPT, hccStore } from '../src/live/hcc-store'
import { useHccRun } from '../src/live/hcc-run'
import { Outbox } from '../src/source/memory-store'
import { openVoxelSource } from '../src/source/voxel'
import { vectorLayers } from '../src/ui/voxel-flow'

const defaults = { ...exclusiveDefaults, model: 'continuous' as const, grid: 10 }

test('matched dose and pressure studies keep the archived cadence and whole-voxel outputs', () => {
  const { study: diffusion, scene: grid } = configure(
    { ...defaults, grid: 20, dose: 0.4, days: 2, flow: 'diffusion' },
    study,
    scene,
  )
  expect(grid.mesh.voxel_um).toBe(150)
  expect(diffusion.perfusion.boundaries.map((b) => b.pressure)).toEqual([0, 0])
  expect(diffusion.fields[0]?.boundaries.map((b) => b.dirichlet)).toEqual([0.4 / 1e6, 0])
  expect(diffusion.time.outputs).toEqual(study.time.outputs.filter((t) => t <= 2 * DAY))
  expect(diffusion.time.outputs.slice(0, 3)).toEqual([0, 225, 450])
  expect(diffusion.time.end).toBe(2 * DAY)
  expect(diffusion.cells).toEqual(study.cells)
  expect(diffusion.voxel.cell_outputs).toEqual(study.voxel.cell_outputs)
  if (!('initial_states' in diffusion.voxel)) throw new Error('missing continuous profiles')
  for (const initial of diffusion.voxel.initial_states) {
    expect(initial).not.toHaveProperty('radius_um')
    expect(initial.semiaxes_um).toEqual(defaults.axes)
    expect(initial.rotation_deg).toEqual(defaults.rotation)
  }
  const convection = configure({ ...defaults, pressure: 40, grid: 30, days: 168 }, study, scene)
  expect(convection.study.perfusion.boundaries.map((b) => b.pressure)).toEqual([40, 0])
  expect(convection.study.time).toEqual(study.time)
  expect(convection.bytes).toBeLessThan(512 * 1024 ** 2)
  expect(() => configure({ ...defaults, grid: 100 }, study, scene)).toThrow('512 MiB')
  expect(study.perfusion.boundaries[0]?.pressure).toBe(60)
  expect(scene.mesh.voxel_um).toBe(100)
})

test('resource limits reject oversized result arrays before a worker is allocated', () => {
  const limited = {
    ...defaults,
    grid: 30,
    days: 168,
    resources: { ...defaults.resources, resultMiB: 32 },
  }
  expect(() => configure(limited, study, scene)).toThrow('311.9 MiB')
  const spawn = vi.fn()
  const run = useHccRun(new URL('https://example.test/'), spawn)
  run.run(limited)
  expect(run.state.phase).toBe('failed')
  expect(run.state.running).toBe(false)
  expect(spawn).not.toHaveBeenCalled()
  expect(defaults.resources.resultMiB).toBe(512)
  run.dispose()
})

test('CPU defaults use eight when available and do not impose an artificial CPU ceiling', () => {
  expect(defaultCpuThreads(64, true)).toBe(8)
  expect(defaultCpuThreads(4, true)).toBe(4)
  expect(defaultCpuThreads(20, false)).toBe(1)
  expect(
    configure({ ...defaults, resources: { ...defaults.resources, cores: 64 } }, study, scene)
      .resources.cores,
  ).toBe(64)
  expect(() =>
    configure({ ...defaults, resources: { ...defaults.resources, cores: 1.5 } }, study, scene),
  ).toThrow('whole number')
})

async function sample() {
  const inputs = {
    ...configure({ ...defaults, days: 1 }, study, scene),
    sbml: '<sbml/>',
    composition: '{}',
  }
  inputs.study.time.outputs = [0, DAY]
  const frame = (index: number) =>
    Object.fromEntries(
      [...inputs.fields, ...(index === 0 ? properties : [])].map((name) => [
        name,
        Float32Array.from({ length: 1000 }, (_, i) => index * 1000 + i),
      ]),
    )
  const engine = {
    version: '1',
    commit: null,
    dirty: null,
    profile: 'release',
    rustc: 'test',
    cuda: false,
  }
  return {
    inputs: await record(inputs, inputs.sbml, inputs.composition, engine, inputs.study),
    frame,
  }
}

test('live result/5 grows, samples x fastest, and reopens from the exported ZIP', async () => {
  const { inputs, frame } = await sample()
  const output = hccStore(inputs)
  output.append(0, frame(0))
  output.publish()
  const source = await openVoxelSource(output.store)
  expect(source.written()).toBe(1)
  expect(source.meta.provenance?.voxels?.voxels).toBe(1000)
  expect(source.meta.provenance?.engine).toEqual(inputs.engine)
  expect(source.meta.provenance?.simulation?.study.sha256).toMatch(/^[a-f0-9]{64}$/)
  expect(source.meta.fields[0]?.info?.long_name).toBe('Extracellular lenvatinib')
  expect(
    source.meta.fields.find((img) => img.name === 'cells.f_voxel_sensitive')?.info?.description,
  ).toContain('Vvoxel')
  expect(source.complete()).toBe(false)
  const point = [450, 750, 1050] as const
  expect(await source.valueAt('cells:f_voxel_sensitive', 0, point)).toEqual({
    value: 321,
    level: 0,
  })
  output.append(1, frame(1))
  const runtime: HccRuntime = {
    loadMs: 20,
    setupMs: 30,
    simulationMs: 70,
    captureMs: 80,
    totalMs: 210,
    cores: 2,
    fallback: null,
    memoryBytes: 5000000,
    groupedCells: 14,
    poolStats: { calls: 10, pooled: 10, local: 0, points: 140, seconds: 0.06 },
  }
  output.publish(0.27, runtime, 'complete')
  await source.refresh()
  expect(source.complete()).toBe(true)
  expect(source.meta.provenance?.run?.threads).toBe(2)
  expect(source.meta.provenance?.runtimes?.phases.numerical_simulation).toBe(0.07)
  expect(source.extent('field:lenvatinib', 'all')).toEqual([0, 1999])
  const values: number[] = []
  await source.course('field:lenvatinib', [point], (i, v) => {
    values[i] = v[0] ?? NaN
  })
  expect(values).toEqual([321, 1321])
  expect(vectorLayers(source.meta, 2).map((v) => v.key)).toEqual(['velocity', 'flux.lenvatinib'])
  source.close()
  const files = unzipSync(new Uint8Array(await (await archive(output.store)).arrayBuffer()))
  const execution = JSON.parse(
    new TextDecoder().decode(files['result.zarr/inputs/runtime.json']),
  ) as { actual: HccRuntime }
  expect(execution.actual).toEqual(runtime)
  expect(files['result.zarr/inputs/resources.json']).toBeDefined()
  expect(new TextDecoder().decode(files['result.zarr/inputs/hcc_lenvatinib.xml'])).toBe('<sbml/>')
  const reopened = await openVoxelSource({
    get: (key: string) => Promise.resolve(files['result.zarr' + key]),
  })
  expect(reopened.written()).toBe(2)
  expect(reopened.meta.provenance?.runtimes?.phases.total).toBe(0.27)
  expect(reopened.complete()).toBe(true)
  expect(await reopened.valueAt('field:flux.lenvatinib.y', 1, point)).toEqual({
    value: 1321,
    level: 0,
  })
  reopened.close()
})

test('stop terminates the worker, a rerun clears the old output, and stale messages are ignored', async () => {
  const { inputs, frame } = await sample()
  function fake() {
    return {
      terminate: vi.fn(),
      postMessage: vi.fn(),
      onerror: null,
      onmessage: null as ((event: MessageEvent<HccMessage>) => void) | null,
      send(data: HccMessage) {
        this.onmessage?.(new MessageEvent('message', { data }))
      },
    }
  }
  /** The run `worker` posts: its inputs, then each output time written into its store. */
  function posting(worker: ReturnType<typeof fake>) {
    const outbox = new Outbox(HCC_KEPT)
    const out = hccStore(inputs, new Date(), outbox)
    const post = (written: number, state: 'running' | 'done') => {
      worker.send(outbox.take().message)
      worker.send({ type: 'written', written, state })
    }
    worker.send({ type: 'inputs', inputs })
    post(0, 'running')
    return (index: number, volume: number) => {
      out.append(index, frame(index))
      post(index + 1, 'running')
      worker.send({ type: 'frame', index, volume })
    }
  }
  const first = fake()
  const second = fake()
  let worker = first
  const run = useHccRun(new URL('https://example.test/'), () => worker)
  run.run(defaults)
  posting(first)(0, 0.3)
  await vi.waitFor(() => {
    expect(run.source.value?.written()).toBe(1)
  })
  run.stop()
  expect(first.terminate).toHaveBeenCalledOnce()
  expect(run.state.running).toBe(false)
  expect(run.state.complete).toBe(false)
  worker = second
  run.run(defaults)
  first.send({ type: 'done' })
  expect(run.source.value).toBeUndefined()
  expect(run.files()).toBeUndefined()
  expect(run.state).toMatchObject({
    written: 0,
    current: 0,
    initial: 0,
    running: true,
    complete: false,
  })
  const output = posting(second)
  output(0, 0.5)
  output(1, 0.4)
  second.send({ type: 'done' })
  await vi.waitFor(() => {
    expect(run.source.value?.complete()).toBe(true)
  })
  expect(run.state).toMatchObject({
    written: 2,
    current: 0.4,
    initial: 0.5,
    running: false,
    complete: true,
  })
  run.dispose()
})

test('exclusive model retains physical event time independently of saved outputs', () => {
  const inputs = previewRun(exclusiveDefaults)
  expect(inputs.scene.mesh.voxel_um).toBe(150)
  expect(inputs.study.voxel).toMatchObject({
    exclusive: { version: 'exclusive/1', seed: 42, step_s: 3600, tumor_fraction: 0.2 },
  })
  expect(inputs.study.voxel).not.toHaveProperty('initial_states')
  expect(inputs.study.time.outputs.slice(0, 3)).toEqual([0, DAY / 4, DAY])
  expect(inputs.study.time.outputs).toHaveLength(30)
  expect(inputs.bytes).toBe(4 * 20 ** 3 * (inputs.fields.length + 2) * 30)
  expect(inputs.steady).toEqual([])
  expect(inputs.fields).toEqual(
    expect.arrayContaining([
      ...properties,
      'cells.state',
      'cells.clone',
      'cells.parent',
      'cells.cell_id',
      'cells.phi_mobile',
      'cells.is_dead',
      'cells.is_vacant',
    ]),
  )
  const dense = previewRun({
    ...exclusiveDefaults,
    days: 50,
    eventMinutes: 30,
    seed: 7,
    initialization: 'dense',
  })
  expect(dense.study.voxel).toMatchObject({
    exclusive: { seed: 7, step_s: 1800, tumor_fraction: 1 },
  })
  expect(dense.study.cells.split_step).toBe(1800)
  expect(dense.study.time.dt).toBe(900)
  expect(dense.study.time.outputs.slice(0, 30)).toEqual(inputs.study.time.outputs)
  expect(dense.study.time.outputs.at(-1)).toBe(50 * DAY)
  expect(() => previewRun({ ...exclusiveDefaults, seed: -1 })).toThrow('seed')
  expect(() => previewRun({ ...exclusiveDefaults, eventMinutes: 7 })).toThrow('interval')
})

test('50 micrometer exclusive grids preserve voxel scaling and enforce memory budgets', () => {
  const fine = {
    ...exclusiveDefaults,
    grid: 60,
    resources: { ...exclusiveDefaults.resources, wasmMiB: 1024, resultMiB: 1024 },
  }
  const inputs = previewRun(fine)
  expect(inputs.scene.mesh.voxel_um).toBe(50)
  expect(inputs.bytes).toBe(777600000)
  expect(inputs.study.voxel).toMatchObject({
    exclusive: { semiaxes_um: exclusiveDefaults.axes, tumor_fraction: 0.2 },
  })
  expect(() => previewRun({ ...fine, resources: { ...fine.resources, wasmMiB: 512 } })).toThrow(
    'at least 1024 MiB',
  )
  expect(() => previewRun({ ...fine, resources: { ...fine.resources, resultMiB: 512 } })).toThrow(
    '741.6 MiB',
  )
})

test('the levels of the provenance are those of the images of an exclusive grid past a chunk', async () => {
  const inputs = previewRun({ ...exclusiveDefaults, grid: 10, days: 1 })
  const {
    inputs: { engine },
  } = await sample()
  const recorded = await record(inputs, '<sbml/>', '{}', engine, inputs.study)
  // 75 voxels a side: more than a chunk, so the continuous model's images would have coarse levels
  const wide = {
    ...recorded,
    scene: { ...recorded.scene, mesh: { ...recorded.scene.mesh, voxel_um: 40 } },
  }
  const { store } = hccStore(wide)
  const json = (key: string) =>
    JSON.parse(new TextDecoder().decode(store.read(key))) as {
      attributes: Record<string, unknown>
    }
  const root = json('/zarr.json').attributes.voxstrata as {
    provenance: { voxels: { levels: number[][] } }
    fields: string[]
  }
  expect(root.provenance.voxels.levels).toEqual([[75, 75, 75]])
  expect(root.fields.length).toBeGreaterThan(0)
  for (const name of root.fields) {
    const { ome } = json(`/fields/${name}/zarr.json`).attributes as {
      ome: { multiscales: { datasets: unknown[] }[] }
    }
    expect(ome.multiscales[0]?.datasets, name).toHaveLength(1)
  }
})

test('exclusive archive retains categories, events and timed perfusion in the flow menu', async () => {
  const inputs = previewRun({ ...exclusiveDefaults, grid: 10, days: 1 })
  const {
    inputs: { engine },
  } = await sample()
  const output = hccStore(await record(inputs, '<sbml/>', '{}', engine, inputs.study))
  const balance = {
    fluidIn: 0,
    fluidOut: 0,
    fluidStored: 1,
    fluidResidual: 0,
    soluteIn: 0,
    soluteOut: 0,
    soluteStored: 0,
    soluteResidual: 0,
    biomassAdded: 0,
    healthyExported: 0,
    debrisCleared: 0,
  }
  const event = {
    time: 7200,
    appliedS: 7200,
    source: 3,
    target: 3,
    from: 1,
    to: 2,
    clone: 4,
    cellId: 4,
    previousId: 4,
    parentId: 0,
  }
  inputs.study.time.outputs.forEach((time, i) => {
    const images = Object.fromEntries(
      inputs.fields.map((name) => [
        name,
        new Float32Array(1000).fill(name === 'cells.state' ? 0 : i),
      ]),
    )
    output.append(i, images, {
      time,
      lineage: { cell_id: new Uint32Array(1000).fill(2 ** 24 + 1), parent: new Uint32Array(1000) },
      counts: [1000, 0, 0, 0, 0],
      events: i === 1 ? [event] : [],
      balance,
    })
  })
  output.publish(1)
  const files = unzipSync(new Uint8Array(await (await archive(output.store)).arrayBuffer()))
  const ids = files['result.zarr/diagnostics/cell_id/c/1/0/0/0']
  expect(ids && new Uint32Array(Uint8Array.from(ids).buffer)[0]).toBe(2 ** 24 + 1)
  expect(
    JSON.parse(new TextDecoder().decode(files['result.zarr/diagnostics/1.json'])),
  ).toMatchObject({ balance, events: [event] })
  const source = await openVoxelSource({
    get: (key: string) => Promise.resolve(files['result.zarr' + key]),
  })
  expect(source.meta.fields.find((img) => img.name === 'cells.state')?.display?.categories).toEqual(
    categories,
  )
  expect(source.meta.properties).toEqual([])
  expect(source.caps.flow).toBe(true)
  expect(vectorLayers(source.meta, 3)[0]?.bounds).toEqual([
    0,
    Math.hypot(1, 1, 1),
    Math.hypot(2, 2, 2),
  ])
  expect(await source.valueAt('field:pressure', 2, [450, 750, 1050])).toEqual({
    value: 2,
    level: 0,
  })
  source.close()
})
