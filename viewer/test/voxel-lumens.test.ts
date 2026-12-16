// Whether a voxel store's voxels without a value can be lumens (voxel/store/meta.ts `hasLumens`):
// the cutaway wants the voxels' mask for such a store only.
import { describe, expect, test } from 'vitest'
import { hasLumens, type VoxelMeta } from '../voxel/store/meta'

/** A store's metadata with a `lumen_fraction` of `range` (none: no such property) and tags. */
function meta(
  range: [number, number] | null | undefined,
  kinds: ('region' | 'boundary_outside')[] = [],
): VoxelMeta {
  const level = {
    shape: [1, 1, 1],
    ranges: [range ?? null],
  } as unknown as VoxelMeta['fields'][number]['levels'][number]
  return {
    href: 'x',
    grid: { minUm: [0, 0, 0], voxelUm: 1, dims: [1, 1, 1] },
    times: [0],
    fields: [],
    properties:
      range === undefined ? [] : [{ name: 'lumen_fraction', kind: 'property', levels: [level] }],
    mriLevel: null,
    vessels: false,
    ...(kinds.length > 0
      ? {
          tags: {
            names: kinds.map((_, k) => `t${String(k)}`),
            kinds,
            image: { name: 'tags', kind: 'property', levels: [level] },
          },
        }
      : {}),
  }
}

describe('the lumens of a voxel store', () => {
  test('a_store_has_lumens_where_its_lumen_fraction_is_above_0_or_it_has_beads', () => {
    // the trees' or a lobule's lumen fraction, up to 1
    expect(hasLumens(meta([0, 1]))).toBe(true)
    // a bath's or a channel's, 0 throughout: none
    expect(hasLumens(meta([0, 0]))).toBe(false)
    expect(hasLumens(meta(null))).toBe(false)
    expect(hasLumens(meta(undefined))).toBe(false)
    // beads, a region of voxels each, carve no lumen fraction but are lumens
    expect(hasLumens(meta([0, 0], ['region']))).toBe(true)
    // a wall's tag alone is none
    expect(hasLumens(meta([0, 0], ['boundary_outside']))).toBe(false)
  })
})
