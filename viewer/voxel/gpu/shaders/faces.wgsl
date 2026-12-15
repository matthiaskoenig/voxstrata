// The faces of a box of the voxel grid (the cutaway's kept box), drawn with depth among the
// vessels' tubes: six faces of two triangles each, made from the box's corners by the vertex
// index, wound counterclockwise seen from outside (the faces turned away are culled). Each
// fragment samples the atlas (atlas.wgsl, prepended) at its point, as the slice does (the
// coordinate along the face's normal exactly the face's), and maps the value through the range
// (linear or log) to the colormap. A face on the grid's boundary is lit by a light at the camera
// as the FEM viewer's surface is (`lit`; Lambert on its normal plus ambient); a cut face, inside
// the grid, is unlit, its colours those of the legend, as the slice's. Where the store holds no
// value (NaN, a vessel's lumen) the face is left out, and what lies in the lumen under it shows
// (a tube's cap, the vessels as lines); where nothing does, the lumen's neutral colour (`lumen`,
// `fsLumen`), the same on either theme, drawn behind everything after the rest: a lumen without
// its tube (a tree hidden) reads as a lumen, not as the page. The iso-lines
// of another image (the pressure lines, `fsLines`) are drawn over the faces in a draw of their
// own, from that image's page table, as the slice's (`lineColour`, lines-style.ts, prepended).

struct Faces {
  viewProj: mat4x4f,
  // the box drawn, um
  lo: vec3f,
  logMode: u32,
  hi: vec3f,
  lit: u32,
  // the grid's box, um: the points sampled lie within it
  gridLo: vec3f,
  pad0: f32,
  gridHi: vec3f,
  pad1: f32,
  // the unit vector towards the camera, the light's direction
  toEye: vec3f,
  pad2: f32,
  range: vec2f,
  // the ambient light, and the diffuse light of a face facing the camera
  light: vec2f,
  // the colour of a voxel without a value (a vessel's lumen), lit as the face
  lumen: vec4f,
}

@group(0) @binding(0) var<uniform> faces: Faces;
@group(0) @binding(1) var colormap: texture_2d<f32>;

struct Out {
  @builtin(position) clip: vec4f,
  @location(0) world: vec3f,
  // the face's normal axis and its coordinate on it, um
  @location(1) @interpolate(flat) axis: u32,
  @location(2) @interpolate(flat) plane: f32,
  @location(3) @interpolate(flat) light: f32,
}

fn component(v: vec3f, a: u32) -> f32 {
  if (a == 0u) { return v.x; }
  if (a == 1u) { return v.y; }
  return v.z;
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> Out {
  // face f: its normal axis a, on the box's low (side 0) or high (side 1) end of it
  let f = i / 6u;
  let a = f / 2u;
  let side = f % 2u;
  // the quad's corners in the face's two other axes, taken in turn after a (u = a + 1, v = a + 2:
  // u x v = a), counterclockwise about the high face's outward normal; swapped on the low face
  var uv = array<vec2f, 6>(
    vec2f(0.0, 0.0), vec2f(1.0, 0.0), vec2f(0.0, 1.0),
    vec2f(0.0, 1.0), vec2f(1.0, 0.0), vec2f(1.0, 1.0),
  )[i % 6u];
  if (side == 0u) {
    uv = uv.yx;
  }
  let u = (a + 1u) % 3u;
  let v = (a + 2u) % 3u;
  var t = vec3f(0.0);
  t[a] = f32(side);
  t[u] = uv.x;
  t[v] = uv.y;
  let p = mix(faces.lo, faces.hi, t);
  let plane = component(p, a);
  // a face on the grid's boundary is lit; one inside it (the cut) is not
  let boundary = select(
    plane <= component(faces.gridLo, a),
    plane >= component(faces.gridHi, a),
    side == 1u,
  );
  var n = vec3f(0.0);
  n[a] = select(-1.0, 1.0, side == 1u);
  var light = 1.0;
  if (faces.lit == 1u && boundary) {
    light = faces.light.x + faces.light.y * max(dot(n, faces.toEye), 0.0);
  }
  var out: Out;
  out.clip = faces.viewProj * vec4f(p, 1.0);
  out.world = p;
  out.axis = a;
  out.plane = plane;
  out.light = light;
  return out;
}

fn normalized(v: f32) -> f32 {
  let lo = faces.range.x;
  let hi = faces.range.y;
  if (faces.logMode == 1u) {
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

@fragment
fn fs(in: Out) -> @location(0) vec4f {
  // on the face exactly (no interpolation error along its normal), within the grid: a point on
  // its high end samples its last voxels, as the slice there does
  var p = in.world;
  p[in.axis] = in.plane;
  let inset = vtab.voxelUm * 1e-3;
  p = clamp(p, faces.gridLo, faces.gridHi - vec3f(inset));
  let s = sampleVoxel(p);
  if (isNan(s.x)) {
    discard;
  }
  let t = normalized(s.x);
  let index = i32(floor(t * 255.0 + 0.5));
  return vec4f(textureLoad(colormap, vec2i(index, 0), 0).rgb * in.light, 1.0);
}

@fragment
fn fsLines(in: Out) -> @location(0) vec4f {
  var p = in.world;
  p[in.axis] = in.plane;
  let inset = vtab.voxelUm * 1e-3;
  p = clamp(p, faces.gridLo, faces.gridHi - vec3f(inset));
  let c = lineColour(sampleVoxel(p).x);
  if (!(c.a > 0.0)) {
    discard;
  }
  return c;
}

// The lumen's colour where nothing else was drawn: at the far plane's edge (`LUMEN_DEPTH`), so that
// a tube or a line in the lumen, drawn before it, stays; a value's face is not drawn here.
struct Lumen {
  @builtin(frag_depth) depth: f32,
  @location(0) colour: vec4f,
}

@fragment
fn fsLumen(in: Out) -> Lumen {
  var p = in.world;
  p[in.axis] = in.plane;
  let inset = vtab.voxelUm * 1e-3;
  p = clamp(p, faces.gridLo, faces.gridHi - vec3f(inset));
  if (!isNan(sampleVoxel(p).x)) {
    discard;
  }
  return Lumen(0.9999999, vec4f(faces.lumen.rgb * in.light, 1.0));
}
