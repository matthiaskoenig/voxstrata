import { unzipSync } from 'fflate'
import { expect, test, vi } from 'vitest'
import scene from '../../testdata/studies/hcc_browser/scene.json'
import study from '../../testdata/studies/hcc_browser/4nM.study.json'
import {
  configure,
  defaultCpuThreads,
  record,
  defaults,
  properties,
  DAY,
  type HccMessage,
  type HccRuntime,
} from '../src/live/hcc'
import { archive, hccStore } from '../src/live/hcc-store'
import { useHccRun } from '../src/live/hcc-run'
import { openVoxelSource } from '../src/source/voxel'
import { vectorLayers } from '../src/ui/voxel-flow'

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
  const source = await openVoxelSource(output.reader)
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
  const files = unzipSync(new Uint8Array(await (await archive(output.files)).arrayBuffer()))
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
  const first = fake()
  const second = fake()
  let worker = first
  const run = useHccRun(new URL('https://example.test/'), () => worker)
  run.run(defaults)
  first.send({ type: 'inputs', inputs })
  first.send({ type: 'frame', index: 0, volume: 0.3, images: frame(0) })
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
  second.send({ type: 'inputs', inputs })
  second.send({ type: 'frame', index: 0, volume: 0.5, images: frame(0) })
  second.send({ type: 'frame', index: 1, volume: 0.4, images: frame(1) })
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
