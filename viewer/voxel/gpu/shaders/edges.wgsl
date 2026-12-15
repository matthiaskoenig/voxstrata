// The edges of the voxels on a plane of the grid (a slice, a face of the cutaway), prepended after
// atlas.wgsl: a line 1 device px wide on each border between two voxels of the level drawn, on the
// pixel just past it (towards the higher index; at the grid's high end on the pixel before it,
// inside the grid), in the edge colour over the value's. None where a voxel of that level is
// narrower than the least width (style.ts `EDGE_MIN_PX`) across the screen: a grid finer than that
// hides the values.

// Whether the pixel of a fragment `x` um past the grid's low end along an axis in the plane lies
// on a border between that axis's voxels of size `h` um, `n` of them, `perPx` voxels a px across
// the screen. The distance from the border is rounded to 1/256 px, so that a border on a pixel's
// edge (a zoom of whole px a voxel) is drawn on one side of it, not on both or on neither.
fn onVoxelEdge(x: f32, perPx: f32, h: f32, n: f32) -> bool {
  let q = x / h;
  let k = round(q);
  let s = round((q - k) / perPx * 256.0) / 256.0;
  if (k >= n) {
    return s >= -0.5 && s < 0.5;
  }
  return s > -0.5 && s <= 0.5;
}

// `colour` with the edges of the voxels of `level` (none: -1, nothing drawn) at `p` (um) on a plane
// whose in-plane axes are `u` and `v`; `dpx` and `dpy` the change of `p` a px across and down the
// screen; `edge` their colour (RGBA, over `colour`), `minPx` their least width of a voxel.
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
) -> vec3f {
  if (level < 0.0) {
    return colour;
  }
  let L = u32(level);
  let h = vtab.voxelUm * f32(1u << L);
  let n = vec3f(vtab.dims[L].xyz);
  let q = p - vtab.minUm;
  // voxels a px along each axis (its change across the screen, the larger of the two directions'
  // combined): a voxel's width on the screen is its inverse
  let perU = length(vec2f(dpx[u], dpy[u])) / h;
  let perV = length(vec2f(dpx[v], dpy[v])) / h;
  if (!(max(perU, perV) * minPx <= 1.0)) {
    return colour;
  }
  if (onVoxelEdge(q[u], perU, h, n[u]) || onVoxelEdge(q[v], perV, h, n[v])) {
    return mix(colour, edge.rgb, edge.a);
  }
  return colour;
}
