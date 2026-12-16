// A slice of the voxel grid: an axis-aligned plane over the grid's extent, each fragment sampling
// the atlas (atlas.wgsl, prepended) at its position. Value mode writes the value and the level
// drawn (r, g); colour mode maps the value through the range (linear or log) to the colormap, NaN
// to the background colour, with the edges of the voxels of the level drawn where `edges`
// (`withVoxelEdges`, edges.wgsl, prepended). The iso-lines of another image (`fsLines`) and the
// outlines of the tags (`fsTags`) are drawn over it in draws of their own.

struct Slice {
  viewProj: mat4x4f,
  lo: vec3f,
  axis: u32,
  hi: vec3f,
  position: f32,
  range: vec2f,
  logMode: u32,
  valueMode: u32,
  nanColour: vec4f,
  // the voxels' edges: their colour (RGBA), drawn (1) or not, a voxel's least width, device px
  edgeColour: vec4f,
  edges: u32,
  edgeMinPx: f32,
}

@group(0) @binding(0) var<uniform> slice: Slice;
@group(0) @binding(1) var colormap: texture_2d<f32>;

struct Out {
  @builtin(position) clip: vec4f,
  @location(0) world: vec3f,
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> Out {
  // the plane's corners: two triangles over the grid's extent in its two in-plane axes
  let uv = array<vec2f, 6>(
    vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(0.0, 1.0),
    vec2f(0.0, 1.0), vec2f(1.0, 0.0), vec2f(1.0, 1.0),
  )[i];
  var p = mix(slice.lo, slice.hi, vec3f(0.0));
  if (slice.axis == 0u) {
    p = vec3f(slice.position, mix(slice.lo.y, slice.hi.y, uv.x), mix(slice.lo.z, slice.hi.z, uv.y));
  } else if (slice.axis == 1u) {
    p = vec3f(mix(slice.lo.x, slice.hi.x, uv.x), slice.position, mix(slice.lo.z, slice.hi.z, uv.y));
  } else {
    p = vec3f(mix(slice.lo.x, slice.hi.x, uv.x), mix(slice.lo.y, slice.hi.y, uv.y), slice.position);
  }
  var out: Out;
  out.clip = slice.viewProj * vec4f(p, 1.0);
  out.world = p;
  return out;
}

fn normalized(v: f32) -> f32 {
  let lo = slice.range.x;
  let hi = slice.range.y;
  if (slice.logMode == 1u) {
    if (v <= 0.0 || lo <= 0.0 || hi <= lo) {
      return 0.0;
    }
    return clamp((log2(v) - log2(lo)) / (log2(hi) - log2(lo)), 0.0, 1.0);
  }
  if (hi <= lo) {
    return 0.0;
  }
  return clamp((v - lo) / (hi - lo), 0.0, 1.0);
}

// The plane's two axes, after its normal.
fn inPlane() -> vec2u {
  if (slice.axis == 0u) { return vec2u(1u, 2u); }
  if (slice.axis == 1u) { return vec2u(0u, 2u); }
  return vec2u(0u, 1u);
}

@fragment
fn fs(in: Out) -> @location(0) vec4f {
  // the change of the point a px across and down the screen (here, in uniform control flow)
  let dpx = dpdx(in.world);
  let dpy = dpdy(in.world);
  // the position along the plane's normal is exactly the plane's (no interpolation error there)
  var p = in.world;
  if (slice.axis == 0u) { p.x = slice.position; }
  else if (slice.axis == 1u) { p.y = slice.position; }
  else { p.z = slice.position; }
  let s = sampleVoxel(p);
  if (slice.valueMode == 1u) {
    return vec4f(s.x, s.y, 0.0, 1.0);
  }
  if (isNan(s.x)) {
    return slice.nanColour;
  }
  if (vtab.categoryCount > 0u) {
    if (s.x < 0.0 || s.x >= f32(vtab.categoryCount)) { return slice.nanColour; }
    return vec4f(vtab.palette[u32(s.x)].rgb, 1.0);
  }
  let t = normalized(s.x);
  let index = i32(floor(t * 255.0 + 0.5));
  var colour = textureLoad(colormap, vec2i(index, 0), 0).rgb;
  if (slice.edges == 1u) {
    let uv = inPlane();
    colour = withVoxelEdges(
      colour, p, dpx, dpy, uv.x, uv.y, s.y, slice.edgeColour, slice.edgeMinPx, false, false,
    );
  }
  return vec4f(colour, 1.0);
}

// The iso-lines of an image on the slice (pressure lines): drawn in a pass of their own over the
// slice, from the image's page table bound in place of the slice's (`lineColour`, lines-style.ts
// `LINES_WGSL`, prepended): their core over their halo; NaN and pixels away from every level are
// left clear.
@fragment
fn fsLines(in: Out) -> @location(0) vec4f {
  var p = in.world;
  if (slice.axis == 0u) { p.x = slice.position; }
  else if (slice.axis == 1u) { p.y = slice.position; }
  else { p.z = slice.position; }
  let s = sampleAtlas(p);
  let c = lineColour(s.x, s.z);
  if (!(c.a > 0.0)) {
    discard;
  }
  return c;
}

// The outlines of the tags on the slice: drawn in a pass of their own over it, from the tags
// image's page table bound in place of the slice's (`tagOutline`, tags-style.ts `TAGS_WGSL`,
// prepended); pixels away from every outline are left clear.
@fragment
fn fsTags(in: Out) -> @location(0) vec4f {
  // the change of the point a px across and down the screen (here, in uniform control flow)
  let dpx = dpdx(in.world);
  let dpy = dpdy(in.world);
  var p = in.world;
  if (slice.axis == 0u) { p.x = slice.position; }
  else if (slice.axis == 1u) { p.y = slice.position; }
  else { p.z = slice.position; }
  let uv = inPlane();
  let c = tagOutline(p, dpx, dpy, uv.x, uv.y);
  if (!(c.a > 0.0)) {
    discard;
  }
  return c;
}
