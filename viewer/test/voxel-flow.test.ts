import { describe, expect, test } from 'vitest'
import { vectorLayers, vectorsAt } from '../src/ui/voxel-flow'
import type { VoxelImage, VoxelMeta } from '../voxel/store/meta'

function store(): VoxelMeta {
  const component = (axis: string, steady: boolean): VoxelImage => ({
    name: steady ? `velocity_${axis}` : `flux.solute.${axis}`,
    units: steady ? 'um/s' : 'mM um/s',
    kind: steady ? 'property' : 'field',
    levels: [
      {
        level: 0,
        shape: steady ? [3, 3, 3] : [4, 3, 3, 3],
        scaleUm: 100,
        ranges: steady ? [[0, 0]] : [[-2, 1], [-1, 0], [1e-14, 2e-14], null],
      },
    ],
  })
  return {
    href: 'study.zarr',
    grid: { minUm: [0, 0, 0], dims: [3, 3, 3], voxelUm: 100 },
    times: [0, 10, 20, 30],
    mriLevel: null,
    vessels: false,
    fields: ['x', 'y', 'z'].map((axis) => component(axis, false)),
    properties: ['x', 'y', 'z'].map((axis) => component(axis, true)),
  }
}

describe('result/5 vectors', () => {
  test('stationary_fluid_and_small_residuals_have_no_arrows', () => {
    const [fluid, flux] = vectorLayers(store(), 4)
    expect(vectorsAt(fluid, 1, false)).toEqual({
      note: 'Fluid velocity is zero throughout the grid (0 µm/s).',
    })
    expect(vectorsAt(flux, 2, false).flow).toBeUndefined()
    expect(vectorsAt(flux, 2, false).note).toContain('below the display threshold')
    expect(vectorsAt(flux, 3, true).note).toContain('unavailable')
  })

  test('arrows_and_lines_keep_a_common_range_and_the_current_field_components', () => {
    const [, flux] = vectorLayers(store(), 4)
    const slice = vectorsAt(flux, 0, false).flow
    const volume = vectorsAt(flux, 1, true).flow
    expect(slice?.components).toEqual(['flux.solute.x', 'flux.solute.y', 'flux.solute.z'])
    expect(slice?.range[1]).toBeCloseTo(Math.sqrt(12))
    expect(volume?.range).toEqual(slice?.range)
    expect(slice?.arrows).toBe(true)
    expect(volume?.lines).toBe(true)
  })

  test('dynamic fluid velocity uses the selected output for arrows and lines', () => {
    const meta = store()
    meta.properties = []
    meta.fields.forEach((img, i) => {
      img.name = 'velocity_' + 'xyz'.charAt(i)
      img.units = 'um/s'
    })
    const [fluid] = vectorLayers(meta, 4)
    expect(fluid?.key).toBe('velocity')
    expect(vectorsAt(fluid, 1, true).flow?.components).toEqual([
      'velocity_x',
      'velocity_y',
      'velocity_z',
    ])
    expect(vectorsAt(fluid, 2, false).note).toContain('below the display threshold')
    expect(vectorsAt(fluid, 3, true).note).toContain('unavailable')
  })

  test('incomplete_or_mixed_unit_triplets_are_not_offered', () => {
    const meta = store()
    meta.fields.pop()
    for (const p of meta.properties) if (p.name === 'velocity_y') p.units = 'Pa'
    expect(vectorLayers(meta, 4)).toEqual([])
  })
})
