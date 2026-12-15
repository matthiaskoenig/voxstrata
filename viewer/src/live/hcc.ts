// The controls change a copy of the archived native study. All reaction parameters,
// species, tissue fractions and time integration settings come from that study and its SBML.
import type { EngineRecord, InputFile, SimulationRecord } from '../../voxel/store/meta'
import type { KernelPoolStats } from '../../../wasm/js/voxstrata'
import type nativeStudy from '../../../testdata/studies/hcc_browser/4nM.study.json'
import type nativeScene from '../../../testdata/studies/hcc_browser/scene.json'

export type Vec3 = [number, number, number]
export interface HccResources {
  cores: number
  wasmMiB: number
  resultMiB: number
  gpuMiB: number
}
export const resourceDefaults: HccResources = {
  cores: 8,
  wasmMiB: 128,
  resultMiB: 512,
  gpuMiB: 128,
}
/** Use eight logical CPUs by default, bounded by the browser's available execution resources. */
export function defaultCpuThreads(available: number, isolated: boolean): number {
  return isolated ? Math.min(resourceDefaults.cores, Math.max(1, available)) : 1
}
export const resourceOptions = {
  wasmMiB: [64, 128, 256, 512],
  resultMiB: [32, 64, 128, 256, 512],
  gpuMiB: [32, 64, 128, 256],
}
export interface HccRuntime {
  loadMs: number
  setupMs: number
  simulationMs: number
  captureMs: number
  totalMs: number
  cores: number
  fallback: string | null
  memoryBytes: number
  groupedCells: number
  poolStats: KernelPoolStats | null
}
export interface HccSettings {
  grid: number
  dose: number
  days: number
  flow: 'diffusion' | 'convection'
  pressure: number
  axes: Vec3
  rotation: Vec3
  resources: HccResources
}
export const defaults: HccSettings = {
  grid: 10,
  dose: 4,
  days: 28,
  flow: 'convection',
  pressure: 60,
  axes: [600, 400, 500],
  rotation: [0, 0, 30],
  resources: resourceDefaults,
}
export const DAY = 86400
export const directions = ['x', 'y', 'z'] as const
export const DRUG = 'lenvatinib'
export const properties = ['pressure', ...directions.map((axis) => 'velocity_' + axis)]
export type Scene = typeof nativeScene
export type Study = typeof nativeStudy

export function configure(settings: HccSettings, template: Study, original: Scene) {
  const { grid, dose, days, flow, pressure, axes, rotation } = settings
  const resources = { ...settings.resources }
  if (!Number.isSafeInteger(resources.cores) || resources.cores < 1)
    throw new Error('Choose a positive whole number of CPU threads.')
  for (const id of ['wasmMiB', 'resultMiB', 'gpuMiB'] as const)
    if (!resourceOptions[id].includes(resources[id])) throw new Error('Invalid memory budget.')
  const scene = structuredClone(original)
  scene.mesh.voxel_um = 3000 / grid
  const study = structuredClone(template)
  const inlet = study.fields.find((f) => f.id === DRUG)?.boundaries.find((b) => b.tag === 'x_min')
  const upstream = study.perfusion.boundaries.find((b) => b.tag === 'x_min')
  if (!inlet || !upstream) throw new Error('The HCC study needs x_min inlet conditions.')
  inlet.dirichlet = dose / 1e6 // nM to mM
  upstream.pressure = flow === 'convection' ? pressure : 0
  study.time.end = days * DAY
  study.time.outputs = [...study.time.outputs.filter((t) => t < study.time.end), study.time.end]

  const initial_states = study.voxel.initial_states.map(({ id, center_um, inside, outside }) => ({
    id,
    center_um,
    inside,
    outside,
    semiaxes_um: axes,
    rotation_deg: rotation,
  }))
  const fields = [
    DRUG,
    ...study.voxel.cell_outputs.map((id) => 'cells.' + id),
    ...directions.map((axis) => 'flux.' + DRUG + '.' + axis),
  ]
  const bytes = 4 * grid ** 3 * (properties.length + fields.length * study.time.outputs.length)
  if (bytes > resources.resultMiB * 1024 ** 2)
    throw new Error(
      `The result needs ${(bytes / 1024 ** 2).toFixed(1)} MiB, exceeding the ${String(resources.resultMiB)} MiB budget. Increase it or choose a smaller grid or shorter run.`,
    )
  return {
    scene,
    study: { ...study, voxel: { ...study.voxel, initial_states } },
    fields,
    bytes,
    resources,
  }
}

export type HccInputs = ReturnType<typeof configure> & {
  engine: EngineRecord
  settings: object
  simulation: SimulationRecord
  files: Map<string, Uint8Array>
}
export const encode = (value: unknown) =>
  new TextEncoder().encode(typeof value === 'string' ? value : JSON.stringify(value))

/** Hash the exact bytes that the viewer's run dialog and the archive make available. */
export async function record(
  inputs: ReturnType<typeof configure>,
  sbml: string,
  composition: string,
  engine: EngineRecord,
  settings: object,
): Promise<HccInputs> {
  const files = new Map<string, Uint8Array>()
  async function input(name: string, value: unknown): Promise<InputFile> {
    const data = encode(value)
    const stored = 'inputs/' + name
    files.set('/' + stored, data)
    const digest = await crypto.subtle.digest('SHA-256', data)
    const sha256 = Array.from(new Uint8Array(digest), (byte) =>
      byte.toString(16).padStart(2, '0'),
    ).join('')
    return { name, bytes: data.byteLength, sha256, stored }
  }
  const simulation = {
    scene: await input('scene.json', inputs.scene),
    study: await input('HCC_simulation.study.json', inputs.study),
    cell_model: await input(inputs.study.cells.model, sbml),
    vessels: null,
  }
  files.set('/inputs/study.resolved.json', encode(settings))
  files.set('/inputs/composition.json', encode(composition))
  files.set('/inputs/resources.json', encode(inputs.resources))
  return { ...inputs, files, engine, settings, simulation }
}
export interface HccRequest {
  base: string
  settings: HccSettings
}
export type HccMessage =
  | { type: 'phase'; phase: 'loading' | 'setup' | 'running' }
  | { type: 'inputs'; inputs: HccInputs; runtime?: HccRuntime }
  | {
      type: 'frame'
      index: number
      volume: number
      images: Record<string, Float32Array>
      runtime?: HccRuntime
    }
  | { type: 'done'; runtime?: HccRuntime }
  | { type: 'error'; message: string }
