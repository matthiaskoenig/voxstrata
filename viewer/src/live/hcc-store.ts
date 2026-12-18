// The result/5 store of an HCC run in the browser, written by its worker (hcc.worker.ts) into an
// `Outbox` and posted to the page, which holds it in a `MemoryStore` (src/source/memory-store.ts)
// and reads it as any voxel store. The images through voxel-writer.ts: in chunks of 64^3 voxels,
// a grid of at most 64 a side one chunk of its own size (the actual n^3 samples, padded to 64^3
// only as each is read), the coarse levels of a larger grid from the run.
import type { ImageInfo, Provenance } from '../../voxel/store/meta'
import {
  bytesOf,
  chunkKey,
  MemoryStore,
  putArray,
  putGroup,
  readJson,
} from '../source/memory-store'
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
import { levelDims, writeVoxelArrays, writeVoxelOutput, type Dims } from './voxel-writer'

/** A coarse level of an image, as the run gives it (`VoxelSimulation.levels`). */
interface Level {
  dims: Dims
  values: Float32Array
}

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

/** The files the writer reads again: the metadata (the levels' ranges, the root). */
export const HCC_KEPT = (key: string): boolean => key.endsWith('/zarr.json')

/** The root attributes of the store, as the writer keeps them. */
interface RootAttributes {
  voxstrata: { provenance: Provenance; written?: number } & Record<string, unknown>
}

function rootOf(store: MemoryStore): RootAttributes {
  const root = readJson(store, '/zarr.json') as { attributes?: RootAttributes } | undefined
  if (!root?.attributes?.voxstrata) throw new Error('the store has no root attributes yet')
  return root.attributes
}

/**
 * Writes the record of the run's end into its store: the threads it ran on and its runtime
 * (`inputs/runtime.json`, with `status`) where `runtime` is given, and its end and runtimes where
 * `elapsed` (s) is: the store is then written whole.
 */
export function publishHcc(
  store: MemoryStore,
  resources: HccInputs['resources'],
  elapsed?: number,
  runtime?: HccRuntime | null,
  status?: string,
): void {
  if (!runtime && elapsed === undefined) return
  const attributes = rootOf(store)
  const provenance = attributes.voxstrata.provenance
  if (runtime) {
    provenance.run.threads = runtime.cores
    store.put(
      '/inputs/runtime.json',
      encode({ resources, actual: runtime, status, wall_seconds: elapsed ?? null }),
    )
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
  }
  putGroup(store, '', attributes)
}

/**
 * The store of the run of `inputs` in `store`: its root, its inputs and the metadata of every
 * image written at once; `append` writes an output time (and its coarse levels, by image, where
 * the run has them), `publish` the record of the run's end (`publishHcc`).
 */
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
  store: MemoryStore = new MemoryStore(),
) {
  const h = scene.mesh.voxel_um
  const n = 3000 / h
  const times = study.time.outputs
  const dims: Vec3 = [n, n, n]
  const grid = { min_um: [0, 0, 0] as Vec3, voxel_um: h, dims }
  const tissue = n ** 3 * h ** 3
  const voxel = 'voxel' in settings ? settings.voxel : undefined
  const exclusive = 'exclusive' in study.voxel
  // the coarse levels of a grid above one chunk, of the images the run makes them of: the fields
  // and the cell outputs, not of the exclusive model (it has none)
  const pyramid = levelDims(dims)
  const levelsOf = (name: string): Dims[] =>
    !exclusive && (name === DRUG || name.startsWith('cells.')) ? pyramid : [dims]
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
    // the levels the images have: level 0 alone for the exclusive model
    voxels: { ...grid, voxels: n ** 3, levels: exclusive ? [dims] : pyramid },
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
  for (const [path, bytes] of files) store.put(path, bytes)
  putGroup(store, '', {
    voxstrata: {
      contract: 'result/5',
      grid,
      provenance,
      times,
      fields,
      properties,
      mri_level: null,
      written: 0,
    },
  })
  function image(name: string, timed: boolean) {
    const path = (timed ? 'fields/' : 'properties/') + name
    const levels = levelsOf(name)
    const axes = ['z', 'y', 'x'].map((name) => ({ name, type: 'space', unit: 'micrometer' }))
    const datasets = levels.map((_, k) => {
      const scale = [h * 2 ** k, h * 2 ** k, h * 2 ** k]
      const translation = scale.map((x) => x / 2)
      if (timed) {
        scale.unshift(times[1] ?? 1)
        translation.unshift(0)
      }
      return {
        path: String(k),
        coordinateTransformations: [
          { type: 'scale', scale },
          { type: 'translation', translation },
        ],
      }
    })
    if (timed) axes.unshift({ name: 't', type: 'time', unit: 'second' })
    const info = imageInfo(name, timed)
    const display =
      name === 'cells.state'
        ? { categories }
        : ['cells.parent', 'cells.clone', 'cells.cell_id', 'cells.birth_s'].includes(name)
          ? { nearest: true }
          : undefined
    putGroup(store, path, {
      voxstrata: info,
      display,
      ome: { version: '0.5', multiscales: [{ name, axes, datasets }] },
    })
    writeVoxelArrays(store, path, levels, timed ? times.length : null, { units: info.units })
    const id = name.slice('cells.'.length)
    if (name.startsWith('cells.') && lineageIds.includes(id)) {
      putArray(store, '/diagnostics/' + id, {
        shape: [times.length, n, n, n],
        dtype: 'uint32',
        chunks: [1, n, n, n],
        dimensionNames: ['t', 'z', 'y', 'x'],
      })
    }
    return {
      name,
      timed,
      append(index: number, data: Float32Array | undefined, coarse: Level[] = []) {
        if (data?.length !== n ** 3) throw new Error('Missing or incomplete image ' + name)
        for (const v of data)
          if (!Number.isFinite(v)) throw new Error('Nonfinite values in ' + name)
        writeVoxelOutput(store, path, index, data, dims, coarse)
      },
    }
  }
  putGroup(store, '/fields')
  putGroup(store, '/properties')
  if ('exclusive' in study.voxel)
    putGroup(store, '/diagnostics', {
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
    store,
    /** Whether the run writes coarse levels of `name`: the store has them of a grid above a chunk. */
    hasLevels: (name: string) => levelsOf(name).length > 1,
    append(
      index: number,
      frame: Record<string, Float32Array>,
      diagnostics?: HccDiagnostics,
      levels: Record<string, Level[]> = {},
    ) {
      if (diagnostics) {
        const { lineage, ...report } = diagnostics
        store.put('/diagnostics/' + String(index) + '.json', encode(report))
        for (const id of lineageIds) {
          const ids = lineage[id]
          if (ids?.length !== n ** 3) throw new Error('Missing or incomplete lineage array ' + id)
          store.put(chunkKey('/diagnostics/' + id, [index, 0, 0, 0]), bytesOf(ids))
        }
      }
      for (const img of images)
        if (index === 0 || img.timed) img.append(index, frame[img.name], levels[img.name])
      // the output times written whole, raised after their chunks
      const attributes = rootOf(store)
      attributes.voxstrata.written = index + 1
      putGroup(store, '', attributes)
    },
    publish(elapsed?: number, runtime?: HccRuntime | null, status?: string) {
      publishHcc(store, resources, elapsed, runtime, status)
    },
  }
}

/** The store's files as a ZIP of `result.zarr`. */
export async function archive(files: Iterable<[string, Uint8Array]>) {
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
