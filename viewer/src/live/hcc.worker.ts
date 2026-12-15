import type { KernelPool, VoxelSimulation } from '../../../wasm/js/voxstrata'
import {
  configure,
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
  const url = new URL('voxstrata.mjs', base).href
  const [library, voxstrata, compiler, mathlib, sbml, composition, study, scene] =
    await Promise.all([
      import(/* @vite-ignore */ url) as Promise<typeof import('../../../wasm/js/voxstrata')>,
      compile('voxstrata.wasm'),
      compile('compiler.wasm'),
      compile('mathlib.wasm'),
      text('hcc_lenvatinib.xml'),
      text('composition.json'),
      text('4nM.study.json'),
      text('scene.json'),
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
    send({ type: 'inputs', inputs: saved, runtime: runtime() })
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
      let viable = 0
      for (const id of inputs.study.voxel.cell_outputs) {
        const values = sim.cellValues(id)
        if (id === 'f_voxel_sensitive' || id === 'f_voxel_resistant') {
          for (const value of values) viable += value
        }
        images['cells.' + id] = Float32Array.from(values)
      }
      const volume = (viable * inputs.scene.mesh.voxel_um ** 3) / 1e9
      if (index === 0) images.pressure = Float32Array.from(sim.property('pressure'))
      directions.forEach((axis, i) => {
        if (index === 0) images['velocity_' + axis] = Float32Array.from(sim.property(`v${axis}`))
        images['flux.' + DRUG + '.' + axis] = Float32Array.from(sim.flux(DRUG, i as 0 | 1 | 2))
      })
      captureMs += performance.now() - after
      send(
        { type: 'frame', index, volume, images, runtime: runtime() },
        Object.values(images).map((data) => data.buffer),
      )
      index++
    }
    if (index !== inputs.study.time.outputs.length) throw new Error('Missing voxel output times.')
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
