// Vector overlays in result/5. A velocity is steady. A substance flux is a
// time-dependent field and belongs to the selected output, like the scalar below it.
import type { PanelView } from '../../voxel/render/engine'
import { imageOf, type VoxelMeta } from '../../voxel/store/meta'
import { displayUnits, formatQuantity } from './format'

export interface VectorLayer {
  key: string
  label: string
  units: string
  components?: [string, string, string]
  // Upper bound on the magnitude at each time, undefined without a common level.
  bounds: (number | undefined)[]
  peak: number
}

export function vectorLayers(meta: VoxelMeta, written: number): VectorLayer[] {
  const layers: VectorLayer[] = []
  function add(key: string, label: string, names: [string, string, string], timed: boolean) {
    const images = names.map((name) => imageOf(meta, name))
    const first = images[0]
    const units = first?.units ?? first?.info?.units
    if (
      !first ||
      !units ||
      images.some(
        (img) =>
          img?.kind !== (timed ? 'field' : 'property') || (img.units ?? img.info?.units) !== units,
      )
    )
      return
    const bounds = Array.from({ length: timed ? written : 1 }, (_, time) => {
      for (let l = 0; l < first.levels.length; l++) {
        const ranges = images.map((img) => img?.levels[l]?.ranges[time])
        if (ranges.every((r) => r != null))
          return Math.hypot(...ranges.map(([a, b]) => Math.max(Math.abs(a), Math.abs(b))))
      }
      return undefined
    })
    // Keep the scale fixed across time. A late, nearly uniform field must not
    // fill the view with arrows made of the residual of the diffusion solve.
    const peak = bounds.reduce<number>((m, bound) => Math.max(m, bound ?? 0), 0)
    layers.push({ key, label, units, bounds, peak, ...(timed ? { components: names } : {}) })
  }
  add('velocity', 'Fluid velocity', ['velocity_x', 'velocity_y', 'velocity_z'], false)
  for (const { name } of meta.fields) {
    const id = /^flux\.(.+)\.x$/.exec(name)?.[1]
    if (id) add(`flux.${id}`, `${id} flux`, [name, `flux.${id}.y`, `flux.${id}.z`], true)
  }
  return layers
}

export function vectorsAt(
  layer: VectorLayer | undefined,
  time: number,
  volume: boolean,
): { flow?: NonNullable<PanelView['flow']>; note?: string } {
  if (!layer) return {}
  const bound = layer.bounds[layer.components ? time : 0]
  if (bound === undefined) return { note: `${layer.label} is unavailable at this time.` }
  if (bound === 0)
    return { note: `${layer.label} is zero throughout the grid (0 ${displayUnits(layer.units)}).` }
  const floor = layer.peak * 1e-3
  if (bound < floor)
    return {
      note: `${layer.label} is below the display threshold of ${formatQuantity(floor, layer.units)}.`,
    }
  return {
    flow: {
      lines: volume,
      arrows: !volume,
      range: [floor, layer.peak],
      ...(layer.components ? { components: layer.components } : {}),
    },
  }
}
