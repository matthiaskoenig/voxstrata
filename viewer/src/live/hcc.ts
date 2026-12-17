// The controls change a copy of the archived native study. All reaction parameters,
// species, tissue fractions and time integration settings come from that study and its SBML.
import type { EngineRecord, InputFile, SimulationRecord } from '../../voxel/store/meta'
import type { KernelPoolStats, VoxelSimulation } from '@voxstrata/wasm'
import type { ChunksMessage, WrittenMessage } from '../source/memory-store'
import exclusiveStudy from '@voxstrata/wasm/live/hcc/exclusive/4nM.study.json'
import exclusiveScene from '@voxstrata/wasm/live/hcc/exclusive/scene.json'
import nativeStudy from '@voxstrata/wasm/live/hcc/4nM.study.json'
import nativeScene from '@voxstrata/wasm/live/hcc/scene.json'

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
  wasmMiB: [64, 128, 256, 512, 1024],
  resultMiB: [32, 64, 128, 256, 512, 1024],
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
  model: 'continuous' | 'exclusive'
  initialization: 'burden' | 'dense'
  seed: number
  eventMinutes: number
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
  model: 'exclusive',
  initialization: 'burden',
  seed: exclusiveStudy.voxel.exclusive.seed,
  eventMinutes: exclusiveStudy.voxel.exclusive.step_s / 60,
  grid: 20,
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
export type Scene = typeof nativeScene | typeof exclusiveScene
export type Study = typeof nativeStudy | typeof exclusiveStudy
export const eventMinutes = [15, 30, 60, 120, 180, 360]
export const gridSizes = [10, 20, 30, 40, 60]
export const minimumWasmMiB = (grid: number) =>
  grid > 40 ? 1024 : grid > 30 ? 256 : grid >= 30 ? 128 : 64
export const categories = [
  { label: 'Liver', color: '#657486', hidden: true },
  { label: 'Sensitive', color: '#db6737', hidden: false },
  { label: 'Resistant', color: '#674692', hidden: false },
  { label: 'Dead', color: '#494949', hidden: false },
  { label: 'Cleared', color: '#a7dafa', hidden: true },
]

export const lineageIds = ['cell_id', 'parent']
export interface HccDiagnostics {
  lineage: Record<string, Uint32Array>
  time: number
  balance: ReturnType<VoxelSimulation['balance']>
  events: ReturnType<VoxelSimulation['events']>
  counts: number[]
}

export function previewRun(settings: HccSettings) {
  return settings.model === 'exclusive'
    ? configure(settings, exclusiveStudy, exclusiveScene)
    : configure(settings, nativeStudy, nativeScene)
}

export function configure(settings: HccSettings, template: Study, original: Scene) {
  const { grid, dose, days, flow, pressure, axes, rotation } = settings
  if (!Number.isInteger(days) || days < 1 || days > 168)
    throw new Error('Choose a whole number of days from 1 to 168.')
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

  const exclusive = settings.model === 'exclusive'
  const hasEvents = 'exclusive' in study.voxel
  if (exclusive !== hasEvents) throw new Error('The selected model and study do not match.')
  const voxel = study.voxel
  if ('exclusive' in voxel) {
    const minimum = minimumWasmMiB(grid)
    if (resources.wasmMiB < minimum)
      throw new Error(
        `Choose at least ${String(minimum)} MiB of WASM memory for ${String(grid)}³ exclusive voxels.`,
      )
    if (!Number.isInteger(settings.seed) || settings.seed < 0 || settings.seed > 0xffffffff)
      throw new Error('Choose a whole number from 0 to 4294967295 as the seed.')
    if (!eventMinutes.includes(settings.eventMinutes))
      throw new Error('Choose an event interval from the list.')
    const step_s = settings.eventMinutes * 60
    voxel.exclusive = {
      ...voxel.exclusive,
      seed: settings.seed,
      step_s,
      tumor_fraction: settings.initialization === 'dense' ? 1 : voxel.exclusive.tumor_fraction,
      semiaxes_um: axes,
      rotation_deg: rotation,
    }
    study.cells.split_step = step_s
    study.time.dt = step_s / 2
    // Keep the first six-hour snapshot and extend the daily cadence on longer runs.
    study.time.outputs = [0, DAY / 4, ...Array.from({ length: days }, (_, i) => (i + 1) * DAY)]
  }
  const configuredVoxel =
    'initial_states' in voxel
      ? {
          ...voxel,
          initial_states: voxel.initial_states.map(({ id, center_um, inside, outside }) => ({
            id,
            center_um,
            inside,
            outside,
            semiaxes_um: axes,
            rotation_deg: rotation,
          })),
        }
      : voxel
  const cellImages = [...voxel.cell_outputs]
  if (exclusive)
    cellImages.push('state', 'clone', 'parent', 'cell_id', 'birth_s', 'phi_cells', 'phi_debris')
  const steady = exclusive ? [] : properties
  const fields = [
    DRUG,
    ...(exclusive ? properties : []),
    ...cellImages.map((id) => 'cells.' + id),
    ...directions.map((axis) => 'flux.' + DRUG + '.' + axis),
  ]
  // The result/5 images use float32. Keep exact lineage separately, even above 2^24.
  const timedArrays = fields.length + (exclusive ? lineageIds.length : 0)
  const bytes = 4 * grid ** 3 * (steady.length + timedArrays * study.time.outputs.length)
  if (bytes > resources.resultMiB * 1024 ** 2)
    throw new Error(
      `The result needs ${(bytes / 1024 ** 2).toFixed(1)} MiB, exceeding the ${String(resources.resultMiB)} MiB budget. Increase it or choose a smaller grid or shorter run.`,
    )
  return {
    scene,
    study: { ...study, voxel: configuredVoxel },
    steady,
    cellImages,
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
/**
 * What the worker posts: its phase, the run's inputs, the files of the store it writes (`chunks`)
 * and how far it is written (`written`), and per output time what the panel shows (`frame`).
 */
export type HccMessage =
  | { type: 'phase'; phase: 'loading' | 'setup' | 'running' }
  | { type: 'inputs'; inputs: HccInputs; runtime?: HccRuntime }
  | ChunksMessage
  | WrittenMessage
  | {
      type: 'frame'
      index: number
      volume: number
      /** The report of the exclusive model; its lineage arrays are in the store. */
      diagnostics?: Omit<HccDiagnostics, 'lineage'>
      runtime?: HccRuntime
    }
  | { type: 'done'; runtime?: HccRuntime }
  | { type: 'error'; message: string }
