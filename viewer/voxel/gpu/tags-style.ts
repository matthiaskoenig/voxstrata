// The outlines of a voxel store's tags (docs/methods/voxel/store.md, "Tags") on a slice and on the
// cutaway's faces: the WGSL both shaders share, after atlas.wgsl, over the tags image's page table
// (its voxels' bits as float32), and its uniform. A line 1.5 device px wide lies on each border
// between two voxels of the plane whose bits of a tag shown differ, centred on it, in the colour
// of the tag (style.ts `tagColour`, as a mesh's tag outline): crisp on a slice, as its voxels'
// edges, antialiased on the cutaway's faces, which turn. On the grid's side, past which nothing is
// drawn, the line lies wholly inside it, its width on the tagged voxel. Where several tags change
// across a border, the first of them (its lowest bit) draws it.
import { MAX_TAGS } from '../store/meta'

/** The width of a tag's outline, device px. */
export const TAG_OUTLINE_PX = 1.5

/** The tags' uniform (`TAGS_WGSL`): the tags shown, the width, antialiased or not, the colours. */
export const TAGS_BYTES = 16 + MAX_TAGS * 16

/** The outlines drawn: the tags shown (a bit per tag) and each tag's colour (sRGB bytes). */
export interface TagsLook {
  shown: number
  colours: readonly (readonly [number, number, number])[]
}

/** The uniform of the outlines of `look`, antialiased (the cutaway's faces) or crisp (a slice). */
export function tagsUniform(look: TagsLook, antialiased: boolean): ArrayBuffer {
  const data = new ArrayBuffer(TAGS_BYTES)
  const f = new Float32Array(data)
  const u = new Uint32Array(data)
  const n = Math.min(look.colours.length, MAX_TAGS)
  u[0] = look.shown & (2 ** n - 1)
  f[1] = TAG_OUTLINE_PX
  u[2] = antialiased ? 1 : 0
  for (let k = 0; k < n; k++) {
    const [r = 0, g = 0, b = 0] = look.colours[k] ?? []
    f.set([r / 255, g / 255, b / 255, 1], 4 + 4 * k)
  }
  return data
}

/**
 * The tags' uniform at `@group(0) @binding(3)` and `tagOutline(p, dpx, dpy, u, v)`: the colour
 * (non-premultiplied RGBA) of the outlines at `p` (um) on a plane of in-plane axes `u` and `v`,
 * `dpx` and `dpy` the change of `p` a px across and down the screen; alpha 0 away from them.
 */
export const TAGS_WGSL = /* wgsl */ `
struct Tags {
  shown: u32,
  widthPx: f32,
  antialiased: u32,
  pad0: u32,
  colours: array<vec4f, ${String(MAX_TAGS)}>,
}

@group(0) @binding(3) var<uniform> tags: Tags;

// The level the tags at \`p\` (um) are drawn from: the finest from \`vtab.finest\` up whose brick
// holding \`p\` is resident or absent (no tag in it); -1 outside the grid or where none is yet.
fn tagLevel(p: vec3f) -> i32 {
  for (var L = vtab.finest; L < vtab.levels; L++) {
    let d = vtab.dims[L];
    let q = (p - vtab.minUm) / (vtab.voxelUm * f32(1u << L));
    if (any(q < vec3f(0.0)) || any(q >= vec3f(d.xyz))) {
      return -1;
    }
    let b = vec3u(q) / BRICK;
    let nb = (d.xyz + vec3u(BRICK - 1u)) / BRICK;
    if (pages[d.w + b.x + nb.x * (b.y + nb.y * b.z)] != NOT_RESIDENT) {
      return i32(L);
    }
  }
  return -1;
}

// The bits of voxel \`iv\` of level \`L\` (x) and whether they are known (y 1): from the finest
// level from \`L\` up which holds its brick; none outside the grid or in an absent brick; unknown
// where no level holds its brick yet.
fn tagBits(L: u32, iv: vec3i) -> vec2u {
  if (any(iv < vec3i(0)) || any(iv >= vec3i(vtab.dims[L].xyz))) {
    return vec2u(0u, 1u);
  }
  let held = heldVoxel(L, iv);
  if (held.y == 0.0) {
    return vec2u(0u, 0u);
  }
  if (isNan(held.x)) {
    return vec2u(0u, 1u);
  }
  return vec2u(u32(held.x + 0.5), 1u);
}

// The ink (x, 0 to 1) of the outline on the border nearest \`q\` (in voxels of level \`L\`) along
// axis \`a\`, \`perPx\` voxels a px across the screen, \`bits\` those of the fragment's voxel; y the
// bit of the tag which draws it.
fn tagInk(q: vec3f, a: u32, perPx: f32, L: u32, bits: u32) -> vec2f {
  let k = round(q[a]);
  // px from the border, positive past it (in voxel k), negative before it (in voxel k - 1)
  let s = (q[a] - k) / perPx;
  let half = 0.5 * tags.widthPx;
  if (!(abs(s) < tags.widthPx + 0.5)) {
    return vec2f(0.0);
  }
  var across = vec3i(floor(q));
  across[a] = select(i32(k), i32(k) - 1, s > 0.0);
  let other = tagBits(L, across);
  let changed = (bits ^ other.x) & tags.shown;
  if (other.y == 0u || changed == 0u) {
    return vec2f(0.0);
  }
  // px from the line's middle: on the border, or on the grid's side half its width inside
  let outside = across[a] < 0 || across[a] >= i32(vtab.dims[L][a]);
  let d = s - select(0.0, select(-half, half, s > 0.0), outside);
  var ink = 0.0;
  if (tags.antialiased == 1u) {
    ink = clamp(half + 0.5 - abs(d), 0.0, 1.0);
  } else if (abs(round(d * 256.0) / 256.0) < half) {
    // rounded as the voxels' edges: a border on a pixel's edge is drawn on the pixels beside it
    ink = 1.0;
  }
  return vec2f(ink, f32(firstTrailingBit(changed)));
}

fn tagOutline(p: vec3f, dpx: vec3f, dpy: vec3f, u: u32, v: u32) -> vec4f {
  if (tags.shown == 0u) {
    return vec4f(0.0);
  }
  let level = tagLevel(p);
  if (level < 0) {
    return vec4f(0.0);
  }
  let L = u32(level);
  let h = vtab.voxelUm * f32(1u << L);
  let q = (p - vtab.minUm) / h;
  let here = tagBits(L, vec3i(floor(q)));
  if (here.y == 0u) {
    return vec4f(0.0);
  }
  let alongU = tagInk(q, u, length(vec2f(dpx[u], dpy[u])) / h, L, here.x);
  let alongV = tagInk(q, v, length(vec2f(dpx[v], dpy[v])) / h, L, here.x);
  let ink = select(alongU, alongV, alongV.x > alongU.x);
  if (!(ink.x > 0.0)) {
    return vec4f(0.0);
  }
  return vec4f(tags.colours[u32(ink.y)].rgb, ink.x);
}
`
