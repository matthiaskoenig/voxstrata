// One uncompressed Zarr v3 chunk per image and output. A browser grid fits in
// one viewer brick. Keep the actual n³ samples, pad to 64³ only as each is read.
import type { ImageInfo, Provenance } from '../../voxel/store/meta'
import {
  DRUG,
  encode,
  categories,
  lineageIds,
  type HccDiagnostics,
  type HccInputs,
  type HccRuntime,
  type Vec3,
} from './hcc'

type Range = [number, number] | null

function imageInfo(name: string, timed: boolean): ImageInfo {
  const axis = name.slice(-1)
  function info(
    kind: ImageInfo['kind'],
    long_name: string,
    units: string,
    description: string,
    method: string,
  ): ImageInfo {
    return {
      kind,
      long_name,
      units,
      description,
      derivation: { method, inputs: [], parameters: [], level: null },
    }
  }
  if (name === DRUG)
    return info(
      'field',
      'Extracellular lenvatinib',
      'mM',
      'Lenvatinib concentration in the extracellular fluid of each voxel.',
      'Diffusion and Darcy advection between the two x faces with sealed lateral walls.',
    )
  if (name === 'pressure')
    return info(
      timed ? 'field' : 'property',
      'Interstitial pressure',
      'Pa',
      timed
        ? 'Fluid pressure at voxel centers at this output.'
        : 'Steady fluid pressure at voxel centers.',
      timed
        ? 'Darcy flow with local fluid exchange from changes in mobile volume.'
        : 'Linear pressure profile between opposite faces of a homogeneous Darcy channel.',
    )
  if (name.startsWith('velocity_'))
    return info(
      timed ? 'field' : 'property',
      'Interstitial Darcy velocity along ' + axis,
      'um/s',
      'Superficial fluid velocity along +' + axis + '.',
      'Signed Darcy flow per unit total area.',
    )
  if (name.startsWith('flux.'))
    return info(
      'observation',
      'Lenvatinib flux along ' + axis,
      'mM um/s',
      'Signed flux density of lenvatinib along +' + axis + '.',
      'Mean of the advective and diffusive flux densities summed at each of the two faces.',
    )
  const names: Record<string, string> = {
    ext: 'Extracellular fluid',
    sensitive: 'Sensitive tumor',
    resistant: 'Resistant tumor',
    dead: 'Retained dead tumor',
    liver: 'Background liver',
    vacant: 'Replacement fluid',
  }
  const id = name.slice(6)
  const snapshots: Record<string, string> = {
    state: 'Exclusive tissue state',
    clone: 'Founder clone ID, inherited at division and mutation',
    parent: 'Parent cell ID (0 for a founder or empty site)',
    cell_id: 'Cell ID (0 for an empty site)',
    birth_s: 'Birth time in seconds (0 for an initial or empty site)',
    phi_cells: 'Living cell fraction',
    phi_debris: 'Retained debris fraction',
    phi_mobile: 'Mobile fluid fraction',
    I_lvn: 'Lenvatinib inhibition',
  }
  const snapshot = snapshots[id]
  if (snapshot)
    return info(
      'cell_state',
      snapshot,
      id === 'birth_s' ? 's' : '',
      id === 'state' ? categories.map((c, i) => String(i) + ' = ' + c.label).join(', ') : snapshot,
      lineageIds.includes(id)
        ? 'Float32 preview. Exact unsigned integer IDs are stored in diagnostics/' + id + '.'
        : 'Exclusive patch model at the selected output time.',
    )
  if (id.startsWith('is_')) {
    const label = names[id.slice(3)] ?? id
    return info(
      'cell_state',
      label + ' indicator',
      '',
      '1 for ' + label.toLowerCase() + ', 0 otherwise.',
      'SBML state indicator at the selected output time.',
    )
  }
  const population = names[name.replace('cells.f_voxel_', '')] ?? name
  return info(
    'cell_state',
    population + ' fraction of the whole voxel',
    '',
    population + ' volume divided by total voxel volume (Vvoxel).',
    'SBML assignment rule ' + name.slice(6) + ' evaluated at the output time.',
  )
}

export function hccStore(
  {
    scene,
    study,
    fields,
    steady: properties,
    engine,
    settings,
    simulation,
    files,
    resources,
  }: HccInputs,
  started = new Date(),
) {
  const h = scene.mesh.voxel_um
  const n = 3000 / h
  const times = study.time.outputs
  const dims: Vec3 = [n, n, n]
  const grid = { min_um: [0, 0, 0] as Vec3, voxel_um: h, dims }
  const tissue = n ** 3 * h ** 3
  const voxel = 'voxel' in settings ? settings.voxel : undefined
  const provenance: Provenance = {
    run: {
      started_utc: started.toISOString(),
      ended_utc: null,
      command: [],
      threads: 1,
      ranks: 1,
      device_requested: 'cpu',
      device_used: 'cpu',
      precision_requested:
        voxel && typeof voxel === 'object' && 'precision' in voxel && voxel.precision === 'double'
          ? 'double'
          : 'single',
      precision_used: 'double',
    },
    runtimes: null,
    // The browser exposes logical concurrency but no exact host memory or platform.
    infrastructure: {
      host: 'Web browser',
      os: 'Unknown',
      kernel: 'Unknown',
      cpu: 'Unknown',
      cores: navigator.hardwareConcurrency,
      memory_bytes: 0,
      devices: [],
    },
    engine,
    simulation,
    settings: { ...settings },
    voxels: { ...grid, voxels: n ** 3, levels: [dims] },
    composition: {
      tissue_voxels: n ** 3,
      tissue_um3: tissue,
      blood_um3: tissue * (study.fields[0]?.porosity ?? 0),
      bile_um3: null,
      lumen_um3: {},
      pieces: {},
      terminals: {},
      roots: {},
      held_voxels: 0,
      secreting_voxels: null,
    },
  }
  function group(path: string, attributes: unknown = {}) {
    files.set(path + '/zarr.json', encode({ zarr_format: 3, node_type: 'group', attributes }))
  }
  function writeRoot() {
    group('', {
      voxstrata: {
        contract: 'result/5',
        grid,
        provenance,
        times,
        fields,
        properties,
        mri_level: null,
      },
    })
  }
  writeRoot()
  function image(name: string, timed: boolean) {
    const path = (timed ? '/fields/' : '/properties/') + name
    const axes = ['z', 'y', 'x'].map((name) => ({ name, type: 'space', unit: 'micrometer' }))
    const scale = [h, h, h]
    const translation = scale.map((x) => x / 2)
    if (timed) {
      axes.unshift({ name: 't', type: 'time', unit: 'second' })
      scale.unshift(times[1] ?? 1)
      translation.unshift(0)
    }
    const datasets = [
      {
        path: '0',
        coordinateTransformations: [
          { type: 'scale', scale },
          { type: 'translation', translation },
        ],
      },
    ]
    const info = imageInfo(name, timed)
    const display =
      name === 'cells.state'
        ? { categories }
        : ['cells.parent', 'cells.clone', 'cells.cell_id', 'cells.birth_s'].includes(name)
          ? { nearest: true }
          : undefined
    group(path, {
      voxstrata: info,
      display,
      ome: { version: '0.5', multiscales: [{ name, axes, datasets }] },
    })
    const ranges = Array<Range>(timed ? times.length : 1).fill(null)
    const array = {
      zarr_format: 3,
      node_type: 'array',
      data_type: 'float32',
      shape: timed ? [times.length, ...dims] : dims,
      dimension_names: axes.map((a) => a.name),
      chunk_grid: { name: 'regular', configuration: { chunk_shape: timed ? [1, ...dims] : dims } },
      chunk_key_encoding: { name: 'default', configuration: { separator: '/' } },
      fill_value: 'NaN',
      codecs: [{ name: 'bytes', configuration: { endian: 'little' } }],
    }
    const id = name.slice('cells.'.length)
    if (name.startsWith('cells.') && lineageIds.includes(id)) {
      files.set(
        '/diagnostics/' + id + '/zarr.json',
        encode({ ...array, data_type: 'uint32', fill_value: 0 }),
      )
    }
    return {
      name,
      timed,
      publish() {
        files.set(
          path + '/0/zarr.json',
          encode({
            ...array,
            attributes: { units: info.units, range: timed ? ranges : ranges[0] },
          }),
        )
      },
      append(index: number, data: Float32Array | undefined) {
        if (data?.length !== n ** 3) throw new Error('Missing or incomplete image ' + name)
        let lo = Infinity
        let hi = -Infinity
        for (const v of data) {
          lo = Math.min(lo, v)
          hi = Math.max(hi, v)
        }
        if (!Number.isFinite(lo) || !Number.isFinite(hi))
          throw new Error('Nonfinite values in ' + name)
        ranges[index] = [lo, hi]
        files.set(
          path + '/0/c/' + (timed ? String(index) + '/' : '') + '0/0/0',
          new Uint8Array(data.buffer, data.byteOffset, data.byteLength),
        )
      },
    }
  }
  group('/fields')
  group('/properties')
  if ('exclusive' in study.voxel)
    group('/diagnostics', {
      version: study.voxel.exclusive.version,
      categories,
      time_unit: 's',
      volume_unit: 'um3',
      solute_unit: 'mM um3',
      voxel_order: 'x-fastest',
    })
  const images = [
    ...fields.map((name) => image(name, true)),
    ...properties.map((name) => image(name, false)),
  ]
  return {
    files,
    // Use the AsyncReadable interface, not a second copy of the output arrays.
    reader: { get: (key: string) => Promise.resolve(files.get(key)) },
    append(index: number, frame: Record<string, Float32Array>, diagnostics?: HccDiagnostics) {
      if (diagnostics) {
        const { lineage, ...report } = diagnostics
        files.set('/diagnostics/' + String(index) + '.json', encode(report))
        for (const id of lineageIds) {
          const ids = lineage[id]
          if (ids?.length !== n ** 3) throw new Error('Missing or incomplete lineage array ' + id)
          files.set(
            '/diagnostics/' + id + '/c/' + String(index) + '/0/0/0',
            new Uint8Array(ids.buffer, ids.byteOffset, ids.byteLength),
          )
        }
      }
      for (const img of images) if (index === 0 || img.timed) img.append(index, frame[img.name])
    },
    publish(elapsed?: number, runtime?: HccRuntime | null, status?: string) {
      if (runtime) {
        provenance.run.threads = runtime.cores
        files.set(
          '/inputs/runtime.json',
          encode({ resources, actual: runtime, status, wall_seconds: elapsed ?? null }),
        )
        writeRoot()
      }
      if (elapsed !== undefined) {
        provenance.run.ended_utc = new Date().toISOString()
        provenance.runtimes = {
          phases: {
            ...(runtime
              ? {
                  module_loading: runtime.loadMs / 1000,
                  model_setup: runtime.setupMs / 1000,
                  numerical_simulation: runtime.simulationMs / 1000,
                  snapshot_capture: runtime.captureMs / 1000,
                }
              : {}),
            total: elapsed,
          },
          batches: [],
          host_peak_bytes: null,
          device_peak_bytes: [],
        }
        writeRoot()
      }
      for (const img of images) img.publish()
    },
  }
}

export async function archive(files: Map<string, Uint8Array>) {
  const { Zip, ZipDeflate } = await import('fflate')
  const parts: Blob[] = []
  const zip = new Zip((error, bytes) => {
    if (error) throw error
    parts.push(new Blob([Uint8Array.from(bytes)]))
  })
  let last = performance.now()
  for (const [path, bytes] of files) {
    const entry = new ZipDeflate('result.zarr' + path, { level: 1 })
    zip.add(entry)
    entry.push(bytes, true)
    if (performance.now() - last > 25) {
      await new Promise((resolve) => setTimeout(resolve, 0))
      last = performance.now()
    }
  }
  zip.end()
  return new Blob(parts, { type: 'application/zip' })
}
