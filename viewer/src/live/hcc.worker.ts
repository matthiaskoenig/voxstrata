// The simulation of an HCC run in the browser, off the page's thread: it writes the run's result/5
// store (hcc-store.ts) into an `Outbox` and, after the setup and each output time, posts the files
// it wrote (`chunks`, their buffers moved to the page) and how far the store is written
// (`written`), then what the panel shows of the output time (`frame`).
import type { KernelPool, VoxelSimulation } from '@voxstrata/wasm'
import { Outbox } from '../source/memory-store'
import { HCC_KEPT, hccStore } from './hcc-store'
import {
  configure,
  categories,
  lineageIds,
  record,
  directions,
  DRUG,
  type HccMessage,
  type HccRequest,
  type HccRuntime,
  type Scene,
  type Study,
} from './hcc'

function send(message: HccMessage, transfer: Transferable[] = []) {
  self.postMessage(message, { transfer })
}

async function run({ base, settings }: HccRequest) {
  const started = performance.now()
  send({ type: 'phase', phase: 'loading' })
  async function get(name: string) {
    const response = await fetch(new URL(name, base))
    if (!response.ok) throw new Error(name + ' failed to load (' + String(response.status) + ').')
    return response
  }
  const compile = async (name: string) => WebAssembly.compile(await (await get(name)).arrayBuffer())
  const text = async (name: string) => (await get(name)).text()
  const exclusive = settings.model === 'exclusive'
  const asset = (name: string) => text((exclusive ? 'exclusive/' : '') + name)
  const url = new URL('voxstrata.mjs', base).href
  const [library, voxstrata, compiler, mathlib, sbml, composition, study, scene] =
    await Promise.all([
      import(/* @vite-ignore */ url) as Promise<typeof import('@voxstrata/wasm')>,
      compile('voxstrata.wasm'),
      compile('compiler.wasm'),
      compile('mathlib.wasm'),
      asset(exclusive ? 'hcc_exclusive.xml' : 'hcc_lenvatinib.xml'),
      asset('composition.json'),
      asset('4nM.study.json'),
      asset('scene.json'),
    ])
  const loaded = performance.now()
  send({ type: 'phase', phase: 'setup' })
  const inputs = configure(settings, JSON.parse(study) as Study, JSON.parse(scene) as Scene)
  const { cores, wasmMiB } = settings.resources
  const threads = Math.min(cores, navigator.hardwareConcurrency || 1)
  let pool: KernelPool | null = null
  let fallback: string | null = null
  if (threads < cores) fallback = `The browser reports only ${String(threads)} logical CPUs.`
  if (threads > 1) {
    if (!self.crossOriginIsolated || typeof SharedArrayBuffer === 'undefined') {
      fallback = 'Parallel cells require cross-origin isolation and shared memory.'
    } else {
      try {
        pool = await library.createKernelPool({
          // The simulation worker also takes chunks. Even a small grid has
          // only a few dozen distinct SBML points after grouping.
          workers: threads - 1,
          minPoints: 1,
          chunk: 1,
          spawn: () => new Worker(new URL('kernel-worker.mjs', base), { type: 'module' }),
        })
      } catch (error) {
        fallback = 'Could not start cell workers: ' + String(error)
      }
    }
  }

  let simulation: VoxelSimulation | undefined
  try {
    const sim = await library.createVoxelSimulation({
      voxstrata,
      compiler,
      mathlib,
      sbml,
      study: inputs.study,
      scene: inputs.scene,
      memory: { maximumPages: wasmMiB * 16 }, // WebAssembly pages are 64 KiB.
      pool,
    })
    simulation = sim
    const saved = await record(inputs, sbml, composition, sim.buildInfo(), sim.resolvedStudy())
    const outbox = new Outbox(HCC_KEPT)
    const out = hccStore(saved, new Date(), outbox)
    const ready = performance.now()
    let simulationMs = 0
    let captureMs = 0
    const runtime = (): HccRuntime => ({
      loadMs: loaded - started,
      setupMs: ready - loaded,
      simulationMs,
      captureMs,
      totalMs: performance.now() - started,
      cores: pool ? threads : 1,
      fallback,
      memoryBytes: sim.memoryBytes,
      groupedCells: sim.groupedCells,
      poolStats: pool?.stats() ?? null,
    })
    // the inputs' files go with the store's
    send({ type: 'inputs', inputs: { ...saved, files: new Map() }, runtime: runtime() })
    const post = (written: number, state: 'running' | 'done') => {
      const { message, transfer } = outbox.take()
      send(message, transfer)
      send({ type: 'written', written, state })
    }
    post(0, 'running')
    send({ type: 'phase', phase: 'running' })
    let index = 0
    for (;;) {
      const before = performance.now()
      const output = sim.step()
      const after = performance.now()
      simulationMs += after - before
      if (output === null) break
      if (output !== index) throw new Error('Unexpected voxel output index.')
      if (sim.time !== inputs.study.time.outputs[index])
        throw new Error('Unexpected voxel output time.')
      const images: Record<string, Float32Array> = { [DRUG]: Float32Array.from(sim.field(DRUG)) }
      // Integrate the two viable populations before rounding any image to float32.
      const lineage: Record<string, Uint32Array> = {}
      let viable = 0
      for (const id of inputs.cellImages) {
        const values = sim.cellValues(id)
        if (exclusive && lineageIds.includes(id)) lineage[id] = Uint32Array.from(values)
        if (id === 'f_voxel_sensitive' || id === 'f_voxel_resistant') {
          for (const value of values) viable += value
        }
        images['cells.' + id] = Float32Array.from(values)
      }
      const volume = (viable * inputs.scene.mesh.voxel_um ** 3) / 1e9
      if (exclusive || index === 0) images.pressure = Float32Array.from(sim.property('pressure'))
      directions.forEach((axis, i) => {
        if (exclusive || index === 0)
          images['velocity_' + axis] = Float32Array.from(sim.property(`v${axis}`))
        images['flux.' + DRUG + '.' + axis] = Float32Array.from(sim.flux(DRUG, i as 0 | 1 | 2))
      })
      const counts = categories.map(() => 0)
      if (exclusive) {
        for (const code of images['cells.state'] ?? []) {
          const n = counts[code]
          if (n === undefined) throw new Error('Invalid HCC state code.')
          counts[code] = n + 1
        }
      }
      const diagnostics = exclusive
        ? { time: sim.time, lineage, counts, events: sim.events(), balance: sim.balance() }
        : undefined
      // the coarse levels of a grid above one chunk, as the native writer makes them
      const levels: Record<string, ReturnType<VoxelSimulation['levels']>> = {}
      for (const name of Object.keys(images)) {
        if (!out.hasLevels(name)) continue
        levels[name] = sim.levels(name === DRUG ? DRUG : name.slice('cells.'.length))
      }
      out.append(index, images, diagnostics, levels)
      out.publish(undefined, runtime(), 'running')
      captureMs += performance.now() - after
      post(index + 1, 'running')
      const report = diagnostics
        ? {
            diagnostics: {
              time: diagnostics.time,
              counts,
              events: diagnostics.events,
              balance: diagnostics.balance,
            },
          }
        : {}
      send({ type: 'frame', index, volume, runtime: runtime(), ...report })
      index++
    }
    if (index !== inputs.study.time.outputs.length) throw new Error('Missing voxel output times.')
    post(index, 'done')
    send({ type: 'done', runtime: runtime() })
  } finally {
    try {
      simulation?.free()
    } finally {
      pool?.terminate()
    }
  }
}
self.onmessage = ({ data }: MessageEvent<HccRequest>) => {
  void run(data).catch((error: unknown) => {
    send({ type: 'error', message: String(error) })
  })
}
