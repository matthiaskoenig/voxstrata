import {
  configure,
  record,
  directions,
  DRUG,
  type HccMessage,
  type HccRequest,
  type Scene,
  type Study,
} from './hcc'

function send(message: HccMessage, transfer: Transferable[] = []) {
  self.postMessage(message, { transfer })
}

async function run({ base, settings }: HccRequest) {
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
  const inputs = configure(settings, JSON.parse(study) as Study, JSON.parse(scene) as Scene)
  const sim = await library.createVoxelSimulation({
    voxstrata,
    compiler,
    mathlib,
    sbml,
    study: inputs.study,
    scene: inputs.scene,
  })
  try {
    send({
      type: 'inputs',
      inputs: await record(inputs, sbml, composition, sim.buildInfo(), sim.resolvedStudy()),
    })
    let index = 0
    while (sim.step() !== null) {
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
      send(
        { type: 'frame', index, volume, images },
        Object.values(images).map((data) => data.buffer),
      )
      index++
    }
    if (index !== inputs.study.time.outputs.length) throw new Error('Missing voxel output times.')
    send({ type: 'done' })
  } finally {
    sim.free()
  }
}
self.onmessage = ({ data }: MessageEvent<HccRequest>) => {
  void run(data).catch((error: unknown) => {
    send({ type: 'error', message: String(error) })
  })
}
