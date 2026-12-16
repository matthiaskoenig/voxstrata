// The look of the line layers: the mesh edges (and the voxels'), and the outline colours of the
// tags; the light and the walls' tint of the 3D view. Apart from the renderers (no shaders here),
// so that the legend and the tests can use them.
import type { Mesh } from '../source/types'
import type { LineStyle } from './line-pass'

/** The mesh edges: a thin dark line, faded out where the triangles get small on screen. */
export const EDGE_STYLE: LineStyle = { colour: [0, 0, 0, 0.3], width: 1, extend: 0, fade: [3, 6] }

/**
 * The least width of a voxel on the screen, device px, whose edges a voxel store's slice and cut
 * faces draw (in `EDGE_STYLE`'s colour, 1 device px wide): a grid finer than that would hide the
 * values under it.
 */
export const EDGE_MIN_PX = 4

/**
 * The edges of a slice of tetrahedra: those of the mesh edges, faded out also where their cuts
 * get small on screen (below 2 CSS px, in over 8 more: `LineStyle.sizeFade`), as around a vertex
 * of the mesh near the plane, where many tiny cuts meet, and the two sides of a thin cut drawn
 * as one line.
 */
export const SLICE_EDGE_STYLE: LineStyle = { ...EDGE_STYLE, sizeFade: [2, 8] }

/**
 * The light of the 3D view's surfaces: a light at the camera shining along its view (Lambert,
 * cos the angle between a face's normal and the view), plus ambient light. The two add up to 1,
 * so a face which faces the camera shows the colours of the legend.
 */
export const HEADLIGHT = { ambient: 0.4, diffuse: 0.6 } as const

/**
 * The tint of a wall in the 3D view: the faces of a tag drawn take its colour (`tagColour`) at
 * this opacity over the field, so that the field still reads through it.
 */
export const WALL_TINT = 0.5

/**
 * The ink of the volume mode's lines over its see-through cloud: faint, so that the cloud reads
 * through them.
 */
export const VOLUME_INK = 0.3

/**
 * The outline of the mesh in the volume mode: the boundary's feature edges, a neutral grey which
 * shows on light and dark pages and on the cloud alike.
 */
export const VOLUME_EDGE_STYLE: LineStyle = {
  colour: [0.5, 0.5, 0.5, VOLUME_INK],
  width: 1,
  extend: 0,
}

/** A tag's cut outline in the volume mode: its colour, faint, without the halo. */
export function faintTagStyles(name: string, names: readonly string[]): LineStyle[] {
  const [r, g, b] = tagColour(name, names)
  return [{ colour: [r / 255, g / 255, b / 255, VOLUME_INK], width: 2, extend: 0 }]
}

/**
 * The halo of a tag outline, under its colour, CSS px: it stands out on every colour of a map. A
 * mesh's and a voxel store's outlines (voxel/gpu/tags-style.ts) both take it.
 */
export const TAG_HALO: LineStyle = { colour: [0.06, 0.06, 0.06, 1], width: 4, extend: 2 }

/** The width of a tag outline's line in the tag's colour, over `TAG_HALO`, CSS px. */
export const TAG_LINE_WIDTH = 2

/**
 * The outline colours of the tags of voxstrata's scenes, the walls of the lobules and the
 * terminals and walls of the vessel trees (arterial red, portal violet, venous blue, biliary
 * green: the colours of their trees' tubes in the 3D view) with the faces of their block, a
 * neutral grey (the outer box, no tree); other tags take one of `PALETTE`.
 */
export const TAG_COLOURS: Record<string, readonly [number, number, number]> = {
  portal_wall: [255, 110, 110],
  central_wall: [110, 198, 255],
  vessel_wall: [255, 209, 102],
  section_edge: [255, 255, 255],
  field_cut: [199, 146, 234],
  A_terminal: [230, 57, 70],
  P_terminal: [190, 70, 230],
  V_terminal: [60, 110, 250],
  bile_wall: [126, 231, 135],
  block: [128, 128, 128],
}

/**
 * The colours of the other tags, none of them near one of `TAG_COLOURS` or near another: each
 * other tag takes the one of its name (`tagColour`).
 */
const PALETTE: readonly (readonly [number, number, number])[] = [
  [255, 128, 40],
  [64, 214, 196],
  [255, 140, 200],
  [170, 230, 60],
  [200, 160, 110],
  [170, 170, 170],
  [140, 110, 255],
  [0, 170, 120],
]

/** The names of the tags of `mesh`, of its cells and of its facets, each once. */
export function tagNamesOf(mesh: Pick<Mesh, 'tags' | 'facets'>): string[] {
  return [...new Set([...mesh.tags, ...mesh.facets].map((tag) => tag.name))]
}

/**
 * The colour of `PALETTE` a name asks for: a hash of its characters (FNV-1a), the same whatever
 * the other names.
 */
function paletteSlot(name: string): number {
  let h = 0x811c9dc5
  for (let k = 0; k < name.length; k++) {
    h ^= name.charCodeAt(k)
    h = Math.imul(h, 0x01000193) >>> 0
  }
  return h % PALETTE.length
}

/**
 * The outline colour of tag `name` among the tags `names` (a mesh's, `tagNamesOf`, or a voxel
 * store's), sRGB bytes: that of `TAG_COLOURS`, else the colour of `PALETTE` its name asks for
 * (`paletteSlot`), so that a tag keeps its colour whatever the other tags beside it (the mesh of
 * a scene has tags of its cells a voxel store of it has not); where an other tag before it by name
 * asks for the same, the next one free, so that no two tags share one (beyond 8 other tags, again
 * as asked).
 */
export function tagColour(
  name: string,
  names: readonly string[],
): readonly [number, number, number] {
  const known = TAG_COLOURS[name]
  if (known) return known
  const others = [...new Set([...names, name])].filter((n) => !(n in TAG_COLOURS)).sort()
  const taken = new Set<number>()
  let slot = paletteSlot(name)
  for (const other of others) {
    slot = paletteSlot(other)
    if (taken.size < PALETTE.length) {
      while (taken.has(slot)) slot = (slot + 1) % PALETTE.length
      taken.add(slot)
    }
    if (other === name) break
  }
  return PALETTE[slot] ?? [255, 255, 255]
}

/** The lines of the outline of tag `name` of a mesh whose tags are `names` (`tagColour`). */
export function tagStyles(name: string, names: readonly string[]): LineStyle[] {
  const [r, g, b] = tagColour(name, names)
  return [TAG_HALO, { colour: [r / 255, g / 255, b / 255, 1], width: TAG_LINE_WIDTH, extend: 1 }]
}
