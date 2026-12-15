// The outlines of a voxel store's tags (docs/methods/voxel/store.md, "Tags") on a slice and on the
// cutaway's faces: the WGSL both shaders share, after atlas.wgsl, over the tags image's page table
// (its voxels' bits as float32) and the table of the store's domain (the voxels its field covers,
// "Domain"), and its uniform. The outline is a mesh's (style.ts `tagStyles`): a line
// `TAG_LINE_WIDTH` CSS px wide in the tag's colour over a dark halo `TAG_HALO` wide, both times the
// device px per CSS px, centred on a border between two voxels of the plane, antialiased (each
// pixel inked by its distance from the nearest border outlined, so that a line keeps its width at
// every phase of the pixels), round where borders meet. A region tag (a bead) is outlined on the
// border of its set: where a voxel carries it and its neighbour does not. A boundary tag (a
// lobule's walls and outer cut) is outlined where the finite elements draw it, on the boundary of
// the field: where the domain ends, one of the two voxels in it and the other not (or past the
// grid's side), the tag carried on either side (the outer voxel's tags first: a vein's wall is its
// vein's); once, and the same whatever image the panel draws. On the grid's side, past which
// nothing is drawn, the outline lies wholly inside it. Where several tags draw a border, the first
// of them (its lowest bit) does. Two voxels are compared at one level: where one is held only at a
// coarser level (its brick still to come, or left out by the GPU budget), the other is taken at
// that level too, so that a coarse voxel's tags (the OR of its block) are not set against one fine
// voxel's; the domain at that level too. The borders a pixel's outline can come from lie among the
// 5 x 5 voxels about it where a voxel is at least half the outline's reach across on the screen
// (halo / 2 + 0.5 px, 1.25 px at 1 device px per CSS px); where they are smaller (the slice draws
// voxels of 0.5 to 1 px when zoomed out, want.ts `levelFor`) the outline is drawn from the next
// level up whose voxels are as large.
import { TAG_HALO, TAG_LINE_WIDTH } from '../../src/gpu/style'
import { MAX_TAGS } from '../store/meta'

/** The tags' uniform (`TAGS_WGSL`): the tags shown, the widths, the halo's colour, the colours. */
export const TAGS_BYTES = 16 + 16 + MAX_TAGS * 16

/** The outlines drawn: the tags shown (a bit per tag) and each tag's colour (sRGB bytes). */
export interface TagsLook {
  shown: number
  colours: readonly (readonly [number, number, number])[]
  /** The tags (a bit each) which are boundaries of the field; default none: all regions. */
  boundary?: number
  /** Device px per CSS px; default 1. */
  dpr?: number
}

/** The uniform of the outlines of `look`: the mesh's widths (CSS px) in device px. */
export function tagsUniform(look: TagsLook): ArrayBuffer {
  const data = new ArrayBuffer(TAGS_BYTES)
  const f = new Float32Array(data)
  const u = new Uint32Array(data)
  const n = Math.min(look.colours.length, MAX_TAGS)
  const dpr = look.dpr ?? 1
  const all = 2 ** n - 1
  u[0] = look.shown & all
  f[1] = TAG_LINE_WIDTH * dpr
  f[2] = TAG_HALO.width * dpr
  u[3] = (look.boundary ?? 0) & all
  f.set(TAG_HALO.colour, 4)
  for (let k = 0; k < n; k++) {
    const [r = 0, g = 0, b = 0] = look.colours[k] ?? []
    f.set([r / 255, g / 255, b / 255, 1], 8 + 4 * k)
  }
  return data
}

/**
 * The tags' uniform at `@group(0) @binding(3)`, the domain's table at `@group(2)` (atlas.ts
 * `tableLayout`) and `tagOutline(p, dpx, dpy, u, v)`: the colour (non-premultiplied RGBA) of the
 * outlines at `p` (um) on a plane of in-plane axes `u` and `v`, `dpx` and `dpy` the change of `p`
 * a px across and down the screen; alpha 0 away from them.
 */
export const TAGS_WGSL = /* wgsl */ `
struct Tags {
  shown: u32,
  widthPx: f32,
  haloPx: f32,
  boundary: u32,
  halo: vec4f,
  colours: array<vec4f, ${String(MAX_TAGS)}>,
}

@group(0) @binding(3) var<uniform> tags: Tags;
@group(2) @binding(0) var<storage, read> domainPages: array<u32>;
@group(2) @binding(1) var<uniform> domainTab: VoxelTable;

// The level the tags at \`p\` (um) are drawn from: the finest from \`least\` (and the view's
// finest) up whose brick holding \`p\` is resident or absent (no tag in it); -1 outside the grid or
// where none is yet.
fn tagLevel(p: vec3f, least: u32) -> i32 {
  for (var L = max(vtab.finest, least); L < vtab.levels; L++) {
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

// Voxel \`iv\` of level \`L\` from the finest level from \`L\` up which holds its brick: x its bits
// (none in an absent brick, nor outside the grid), y 1 where known (0: no level holds its brick
// yet), z the level it was read at.
fn tagVoxel(L: u32, iv: vec3i) -> vec3u {
  if (any(iv < vec3i(0)) || any(iv >= vec3i(vtab.dims[L].xyz))) {
    return vec3u(0u, 1u, L);
  }
  for (var l = L; l < vtab.levels; l++) {
    let d = vtab.dims[l];
    let c = clamp(iv >> vec3u(l - L), vec3i(0), vec3i(d.xyz) - vec3i(1));
    let b = vec3u(c) / BRICK;
    let nb = (d.xyz + vec3u(BRICK - 1u)) / BRICK;
    let entry = pages[d.w + b.x + nb.x * (b.y + nb.y * b.z)];
    if (entry == ABSENT) {
      return vec3u(0u, 1u, l);
    }
    if (entry != NOT_RESIDENT) {
      let v = texel(slotOrigin(entry), c - vec3i(b * BRICK));
      return vec3u(select(u32(v + 0.5), 0u, isNan(v)), 1u, l);
    }
  }
  return vec3u(0u, 0u, L);
}

// Whether voxel \`iv\` of level \`L\` lies in the store's domain (the voxels its field covers),
// read at level \`L\` alone: x 1 inside, 0 outside (as past the grid's side, and in an absent
// brick); y 1 where known, 0 where its brick of that level is not held (yet).
fn domainAt(L: u32, iv: vec3i) -> vec2u {
  if (L >= domainTab.levels) {
    return vec2u(0u, 0u);
  }
  let d = domainTab.dims[L];
  if (any(iv < vec3i(0)) || any(iv >= vec3i(d.xyz))) {
    return vec2u(0u, 1u);
  }
  let b = vec3u(iv) / BRICK;
  let nb = (d.xyz + vec3u(BRICK - 1u)) / BRICK;
  let entry = domainPages[d.w + b.x + nb.x * (b.y + nb.y * b.z)];
  if (entry == ABSENT) {
    return vec2u(0u, 1u);
  }
  if (entry == NOT_RESIDENT) {
    return vec2u(0u, 0u);
  }
  return vec2u(select(0u, 1u, texel(slotOrigin(entry), iv - vec3i(b * BRICK)) > 0.5), 1u);
}

// The tags shown outlined on the border between voxels \`a\` and \`b\` of level \`L\` (as
// \`tagVoxel\` read them, \`va\` and \`vb\`), compared at one level (the one read finer taken
// again at the other's level). A region tag: where its bit differs. A boundary tag: where the
// domain ends across the border (the domain read at that level too), one voxel in it and the
// other not; the boundary tags of the voxel outside it (a vein's wall), else those of the voxel
// inside it (the outer cut's layer), so that a wall is its vein's, not the outer cut's beside it.
// None where a voxel or the domain there is not known.
fn tagBorder(L: u32, a: vec3i, b: vec3i, va: vec3u, vb: vec3u) -> u32 {
  var x = va;
  var y = vb;
  for (var k = 0u; k < 3u && x.z != y.z; k++) {
    if (x.z < y.z) {
      x = tagVoxel(y.z, a >> vec3u(y.z - L));
    } else {
      y = tagVoxel(x.z, b >> vec3u(x.z - L));
    }
  }
  if (x.y == 0u || y.y == 0u || x.z != y.z) {
    return 0u;
  }
  let region = (x.x ^ y.x) & tags.shown & ~tags.boundary;
  if (((x.x | y.x) & tags.boundary) == 0u) {
    return region;
  }
  let at = vec3u(x.z - L);
  let da = domainAt(x.z, a >> at);
  let db = domainAt(x.z, b >> at);
  if (da.y == 0u || db.y == 0u || da.x == db.x) {
    return region;
  }
  let outside = select(x.x, y.x, da.x == 1u) & tags.boundary;
  let inside = select(y.x, x.x, da.x == 1u) & tags.boundary;
  return region | (select(inside, outside, outside != 0u) & tags.shown);
}

// The window of voxels about a fragment whose borders are looked at, along each in-plane axis.
const TAG_REACH: i32 = 2;
const TAG_SPAN: i32 = 2 * TAG_REACH + 1;

// The nearest border outlined (x px from it) and the bit which draws it (y).
struct TagNearest {
  dist: f32,
  bit: u32,
}

fn tagCloser(n: TagNearest, dist: f32, changed: u32) -> TagNearest {
  if (changed == 0u || !(dist < n.dist)) {
    return n;
  }
  return TagNearest(dist, firstTrailingBit(changed));
}

fn tagOutline(p: vec3f, dpx: vec3f, dpy: vec3f, u: u32, v: u32) -> vec4f {
  if (tags.shown == 0u) {
    return vec4f(0.0);
  }
  // voxels of level 0 a px along each in-plane axis; the least level whose voxels are at least
  // half the outline's reach across (its halo's half and a px): its borders lie in the window
  let per0 = vec2f(length(vec2f(dpx[u], dpy[u])), length(vec2f(dpx[v], dpy[v]))) / vtab.voxelUm;
  let half = 0.5 * tags.haloPx;
  let reachPx = half + 0.5;
  let least = u32(max(0.0, ceil(log2(max(per0.x, per0.y) * reachPx / f32(TAG_REACH)))));
  let level = tagLevel(p, least);
  if (level < 0) {
    return vec4f(0.0);
  }
  let L = u32(level);
  let q = (p - vtab.minUm) / (vtab.voxelUm * f32(1u << L));
  let per = per0 / f32(1u << L);
  let here = vec3i(floor(q));
  let dims = vec3i(vtab.dims[L].xyz);
  // the window's voxels, read once
  var cells: array<vec3u, 25>;
  for (var j = 0; j < TAG_SPAN; j++) {
    for (var i = 0; i < TAG_SPAN; i++) {
      var iv = here;
      iv[u] += i - TAG_REACH;
      iv[v] += j - TAG_REACH;
      cells[j * TAG_SPAN + i] = tagVoxel(L, iv);
    }
  }
  var nearest = TagNearest(3.4e38, 0u);
  // the borders between the window's voxels within the grid (each a segment one voxel long): the
  // one before each voxel along u (from voxel i - 1) and along v (from j - 1)
  for (var j = 0; j < TAG_SPAN; j++) {
    for (var i = 0; i < TAG_SPAN; i++) {
      var iv = here;
      iv[u] += i - TAG_REACH;
      iv[v] += j - TAG_REACH;
      for (var axis = 0u; axis < 2u; axis++) {
        let along = select(u, v, axis == 1u);
        let across = select(v, u, axis == 1u);
        if ((axis == 0u && i == 0) || (axis == 1u && j == 0)) {
          continue;
        }
        // on the grid's side: below
        if (iv[along] <= 0 || iv[along] >= dims[along]) {
          continue;
        }
        var before = iv;
        before[along] -= 1;
        var k = j * TAG_SPAN + i - 1;
        if (axis == 1u) {
          k = (j - 1) * TAG_SPAN + i;
        }
        let changed = tagBorder(L, before, iv, cells[k], cells[j * TAG_SPAN + i]);
        if (changed == 0u) {
          continue;
        }
        let d = (q[along] - f32(iv[along])) / select(per.x, per.y, axis == 1u);
        let t = q[across] - f32(iv[across]);
        let off = max(0.0, max(-t, t - 1.0)) / select(per.y, per.x, axis == 1u);
        nearest = tagCloser(nearest, length(vec2f(d, off)), changed);
      }
    }
  }
  // the grid's sides within the outline's reach and half its halo, past which nothing is drawn:
  // the border of each voxel beside one, between it and the outside, the outline's middle half
  // its halo inside, the voxels along the side within the window's reach of the fragment's too
  // (the round ends of a line along the side)
  for (var axis = 0u; axis < 2u; axis++) {
    let along = select(u, v, axis == 1u);
    let across = select(v, u, axis == 1u);
    let pa = select(per.x, per.y, axis == 1u);
    let pc = select(per.y, per.x, axis == 1u);
    for (var side = 0; side < 2; side++) {
      let edge = select(0, dims[along] - 1, side == 1);
      let inside = select(q[along], f32(dims[along]) - q[along], side == 1) / pa;
      if (!(inside < reachPx + half)) {
        continue;
      }
      for (var r = -TAG_REACH; r <= TAG_REACH; r++) {
        var iv = here;
        iv[along] = edge;
        iv[across] += r;
        var out = iv;
        out[along] = select(-1, dims[along], side == 1);
        let changed = tagBorder(L, out, iv, vec3u(0u, 1u, L), tagVoxel(L, iv));
        let t = q[across] - f32(iv[across]);
        let off = max(0.0, max(-t, t - 1.0)) / pc;
        nearest = tagCloser(nearest, length(vec2f(inside - half, off)), changed);
      }
    }
  }
  // the line over its halo, each the share of the pixel it covers
  let core = clamp(0.5 * tags.widthPx + 0.5 - nearest.dist, 0.0, 1.0);
  let around = tags.halo.a * clamp(half + 0.5 - nearest.dist, 0.0, 1.0);
  let a = core + around * (1.0 - core);
  if (!(a > 0.0)) {
    return vec4f(0.0);
  }
  let colour = tags.colours[nearest.bit].rgb;
  return vec4f((colour * core + tags.halo.rgb * around * (1.0 - core)) / a, a);
}
`
