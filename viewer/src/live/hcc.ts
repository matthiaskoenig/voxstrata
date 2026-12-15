// The controls change a copy of the archived native study. All reaction parameters,
// species, tissue fractions and time integration settings come from that study and its SBML.
import type { EngineRecord, InputFile, SimulationRecord } from '../../voxel/store/meta'
import type nativeStudy from '../../../testdata/studies/hcc_browser/4nM.study.json'
import type nativeScene from '../../../testdata/studies/hcc_browser/scene.json'

export type Vec3 = [number, number, number]
export interface HccSettings {
  grid: number
  dose: number
  days: number
  flow: 'diffusion' | 'convection'
  pressure: number
  axes: Vec3
  rotation: Vec3
}
export const defaults: HccSettings = {
  grid: 10,
  dose: 4,
  days: 28,
  flow: 'convection',
  pressure: 60,
  axes: [600, 400, 500],
  rotation: [0, 0, 30],
}
export const DAY = 86400
export const directions = ['x', 'y', 'z'] as const
export const DRUG = 'lenvatinib'
export const properties = ['pressure', ...directions.map((axis) => 'velocity_' + axis)]
export type Scene = typeof nativeScene
export type Study = typeof nativeStudy

export function configure(settings: HccSettings, template: Study, original: Scene) {
  const { grid, dose, days, flow, pressure, axes, rotation } = settings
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
  if (bytes > 512 * 1024 ** 2)
    throw new Error('The output exceeds 512 MiB. Choose a smaller grid or shorter run.')
  return { scene, study: { ...study, voxel: { ...study.voxel, initial_states } }, fields, bytes }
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
  return { ...inputs, files, engine, settings, simulation }
}
export interface HccRequest {
  base: string
  settings: HccSettings
}
export type HccMessage =
  | { type: 'inputs'; inputs: HccInputs }
  | { type: 'frame'; index: number; volume: number; images: Record<string, Float32Array> }
  | { type: 'done' }
  | { type: 'error'; message: string }
