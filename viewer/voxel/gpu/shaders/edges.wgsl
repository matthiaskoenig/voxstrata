// The edges of the voxels on a plane of the grid (a slice, a face of the cutaway), prepended after
// atlas.wgsl: a line 1 device px wide on each border between two voxels of the level drawn, in the
// edge colour over the value's. On a slice crisp: on the pixel which holds the border, or, where
// that pixel's centre lies in a voxel which draws nothing (no value, outside the grid), on the
// pixel beside it with a value, so that every border of a voxel with a value has its line. On the
// cutaway's faces antialiased: the line's coverage of each pixel about the border, on either side
// (against a lumen, its pixels drawn in the lumen's grey take their share too), so that it does not
// jump from pixel to pixel as the view turns. None where a voxel of that level is narrower than the
// least width (style.ts `EDGE_MIN_PX`, within a thousandth) across the screen: a grid finer than
// that hides the values.

// The ink (0 to 1) of the border nearest a fragment along axis `a` at `q` (in voxels of level `L`
// from the grid's low corner), `perPx` voxels a px across the screen; `antialiased`: its coverage
// of the pixel (none on a border between two voxels which draw nothing: `selfEmpty`, this
// fragment's voxel draws nothing, as a lumen's), else all or none. The distance from the border is
// rounded to 1/256 px on a slice, so that a border on a pixel's edge (a zoom of whole px a voxel)
// is drawn on one side of it, not on both or on neither.
fn edgeInk(q: vec3f, a: u32, perPx: f32, L: u32, antialiased: bool, selfEmpty: bool) -> f32 {
  let k = round(q[a]);
  // px from the border, positive past it (in voxel k), negative before it (in voxel k - 1)
  let s = (q[a] - k) / perPx;
  if (!(abs(s) < 1.5)) {
    return 0.0;
  }
  // the voxel across the border from this fragment's
  var across = vec3i(floor(q));
  across[a] = select(i32(k), i32(k) - 1, s > 0.0);
  let empty = voxelEmpty(L, across);
  if (antialiased) {
    // a line 1 px wide on the border: the share of this pixel it covers, which over the pixels
    // across it adds up to one at any phase (those of a lumen beside it drawn with their share)
    if (selfEmpty && empty) {
      return 0.0;
    }
    return clamp(1.0 - abs(s), 0.0, 1.0);
  }
  let r = round(s * 256.0) / 256.0;
  if (r > -0.5 && r <= 0.5) {
    return 1.0;
  }
  // the pixel holding the border has its centre across it, in a voxel which draws nothing
  if (empty && ((r > 0.5 && r <= 1.0) || (r > -1.0 && r <= -0.5))) {
    return 1.0;
  }
  return 0.0;
}

// `colour` with the edges of the voxels of `level` (none: -1, nothing drawn) at `p` (um) on a plane
// whose in-plane axes are `u` and `v`; `dpx` and `dpy` the change of `p` a px across and down the
// screen; `edge` their colour (RGBA, over `colour`), `minPx` their least width of a voxel;
// `antialiased` on the cutaway's faces, crisp on a slice; `selfEmpty`: the fragment is of a voxel
// which draws nothing (a lumen's grey on the faces: only the borders of its valued neighbours).
fn withVoxelEdges(
  colour: vec3f,
  p: vec3f,
  dpx: vec3f,
  dpy: vec3f,
  u: u32,
  v: u32,
  level: f32,
  edge: vec4f,
  minPx: f32,
  antialiased: bool,
  selfEmpty: bool,
) -> vec3f {
  if (level < 0.0) {
    return colour;
  }
  let L = u32(level);
  let h = vtab.voxelUm * f32(1u << L);
  let q = (p - vtab.minUm) / h;
  // voxels a px along each axis (its change across the screen, the larger of the two directions'
  // combined): a voxel's width on the screen is its inverse
  let perU = length(vec2f(dpx[u], dpy[u])) / h;
  let perV = length(vec2f(dpx[v], dpy[v])) / h;
  if (!(max(perU, perV) * minPx <= 1.001)) {
    return colour;
  }
  let ink = max(
    edgeInk(q, u, perU, L, antialiased, selfEmpty),
    edgeInk(q, v, perV, L, antialiased, selfEmpty),
  );
  return mix(colour, edge.rgb, edge.a * ink);
}
