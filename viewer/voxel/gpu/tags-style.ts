// The outlines of a voxel store's tags (docs/methods/voxel/store.md, "Tags") on a slice and on the
// cutaway's faces: the WGSL both shaders share, after atlas.wgsl, over the tags image's page table
// (its voxels' bits as float32), and its uniform. The outline is a mesh's (style.ts `tagStyles`): a
// line `TAG_LINE_WIDTH` CSS px wide in the tag's colour over a dark halo `TAG_HALO` wide, both
// times the device px per CSS px, centred on each border between two voxels of the plane whose bits
// of a tag shown differ, antialiased (each pixel inked by its distance from the nearest such
// border, so that a line keeps its width at every phase of the pixels), its ends round where
// borders meet. On the grid's side, past which nothing is drawn, the outline lies wholly inside it.
// Where several tags change across a border, the first of them (its lowest bit) draws it. Two
// voxels are compared at one level: where one is held only at a coarser level (its brick still to
// come, or left out by the GPU budget), the other is taken at that level too, so that a coarse
// voxel's tags (the OR of its block) are not set against one fine voxel's. The outlines are drawn
// from a level whose voxels are at least half the outline's reach across on the screen (a coarser
// one than the view's where they are smaller), so that a pixel's outlines lie among the 5 x 5
// voxels about it.
import { TAG_HALO, TAG_LINE_WIDTH } from '../../src/gpu/style'
import { MAX_TAGS } from '../store/meta'

/** The tags' uniform (`TAGS_WGSL`): the tags shown, the widths, the halo's colour, the colours. */
export const TAGS_BYTES = 16 + 16 + MAX_TAGS * 16

/** The outlines drawn: the tags shown (a bit per tag) and each tag's colour (sRGB bytes). */
export interface TagsLook {
  shown: number
  colours: readonly (readonly [number, number, number])[]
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
  u[0] = look.shown & (2 ** n - 1)
  f[1] = TAG_LINE_WIDTH * dpr
  f[2] = TAG_HALO.width * dpr
  f.set(TAG_HALO.colour, 4)
  for (let k = 0; k < n; k++) {
    const [r = 0, g = 0, b = 0] = look.colours[k] ?? []
    f.set([r / 255, g / 255, b / 255, 1], 8 + 4 * k)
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
  haloPx: f32,
  pad0: u32,
  halo: vec4f,
  colours: array<vec4f, ${String(MAX_TAGS)}>,
}

@group(0) @binding(3) var<uniform> tags: Tags;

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

// The tags shown whose bits differ between voxels \`a\` and \`b\` of level \`L\` (as \`tagVoxel\`
// read them, \`va\` and \`vb\`), compared at one level: the one read finer taken again at the
// other's; none where either is not known.
fn tagChange(L: u32, a: vec3i, b: vec3i, va: vec3u, vb: vec3u) -> u32 {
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
  return (x.x ^ y.x) & tags.shown;
}

// The window of voxels about a fragment whose borders are looked at, along each in-plane axis.
const TAG_REACH: i32 = 2;
const TAG_SPAN: i32 = 2 * TAG_REACH + 1;

fn tagOutline(p: vec3f, dpx: vec3f, dpy: vec3f, u: u32, v: u32) -> vec4f {
  if (tags.shown == 0u) {
    return vec4f(0.0);
  }
  // voxels of level 0 a px along each in-plane axis; the outline's reach (px from a border at
  // which it inks, its halo's half and a px; twice that past the grid's side): the least level
  // whose voxels are at least half of it across
  let per0 = vec2f(length(vec2f(dpx[u], dpy[u])), length(vec2f(dpx[v], dpy[v]))) / vtab.voxelUm;
  let reachPx = tags.haloPx + 0.5;
  let least = u32(max(0.0, ceil(log2(max(per0.x, per0.y) * reachPx / f32(TAG_REACH)))));
  let level = tagLevel(p, least);
  if (level < 0) {
    return vec4f(0.0);
  }
  let L = u32(level);
  let h = vtab.voxelUm * f32(1u << L);
  let q = (p - vtab.minUm) / h;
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
  // px from the fragment to the nearest border of a change (each a segment one voxel long), and
  // the bit which draws it
  var nearest = 3.4e38;
  var bit = 0u;
  let half = 0.5 * tags.haloPx;
  for (var j = 0; j < TAG_SPAN; j++) {
    for (var i = 0; i < TAG_SPAN; i++) {
      var iv = here;
      iv[u] += i - TAG_REACH;
      iv[v] += j - TAG_REACH;
      let cell = cells[j * TAG_SPAN + i];
      // the border before this voxel along u (from voxel i - 1), and along v (from j - 1)
      for (var axis = 0u; axis < 2u; axis++) {
        let along = select(u, v, axis == 1u);
        let across = select(v, u, axis == 1u);
        if ((axis == 0u && i == 0) || (axis == 1u && j == 0)) {
          continue;
        }
        var before = iv;
        before[along] -= 1;
        var k = j * TAG_SPAN + i - 1;
        if (axis == 1u) {
          k = (j - 1) * TAG_SPAN + i;
        }
        let prev = cells[k];
        let changed = tagChange(L, before, iv, prev, cell);
        if (changed == 0u) {
          continue;
        }
        let pa = select(per.x, per.y, axis == 1u);
        let pc = select(per.y, per.x, axis == 1u);
        // px from the border along it; on the grid's side, from the outline's middle half its
        // halo inside
        var d = (q[along] - f32(iv[along])) / pa;
        if (iv[along] == 0) {
          d -= half;
        } else if (iv[along] == dims[along]) {
          d += half;
        }
        // px along the border past the segment's ends
        let t = q[across] - f32(iv[across]);
        let off = max(0.0, max(-t, t - 1.0)) / pc;
        let dist = length(vec2f(d, off));
        if (dist < nearest) {
          nearest = dist;
          bit = firstTrailingBit(changed);
        }
      }
    }
  }
  // the line over its halo, each the share of the pixel it covers
  let core = clamp(0.5 * tags.widthPx + 0.5 - nearest, 0.0, 1.0);
  let around = tags.halo.a * clamp(half + 0.5 - nearest, 0.0, 1.0);
  let a = core + around * (1.0 - core);
  if (!(a > 0.0)) {
    return vec4f(0.0);
  }
  let colour = tags.colours[bit].rgb;
  return vec4f((colour * core + tags.halo.rgb * around * (1.0 - core)) / a, a);
}
`
