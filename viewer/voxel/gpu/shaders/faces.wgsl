// The faces of a box of the voxel grid (the cutaway's kept box), drawn with depth among the
// vessels' tubes: six faces of two triangles each, made from the box's corners by the vertex
// index, wound counterclockwise seen from outside (the faces turned away are culled). Each
// fragment samples the atlas (atlas.wgsl, prepended) at its point, as the slice does (the
// coordinate along the face's normal exactly the face's), and maps the value through the range
// (linear or log) to the colormap, with the edges of the voxels of the level drawn where `edges`
// (`withVoxelEdges`, edges.wgsl, prepended). A face on the grid's boundary is lit by a light at
// the camera as the FEM viewer's surface is (`lit`; Lambert on its normal plus ambient); a cut
// face, inside the grid, is unlit, its colours those of the legend, as the slice's. Where the
// store holds no value (NaN, a vessel's lumen) the face is left out (`fs`), and the lumen is drawn
// in its own pipeline (`fsLumen`): its neutral colour (`lumen`), the same on either theme, at the
// depth of its floor (`lumenFloor`, where the eye's ray meets a voxel with a value), so that what
// lies in the lumen (a tube, the vessels as lines) shows over it and what lies under its floor,
// in the tissue, does not; an empty lumen (a tree hidden) reads as a lumen, not as the page. The
// iso-lines of another image (the pressure lines, `fsLines`) are drawn over the faces and the
// lumens in a draw of their own, from that image's page table, as the slice's (`lineColour`,
// lines-style.ts, prepended).

struct Faces {
  viewProj: mat4x4f,
  // the box drawn, um
  lo: vec3f,
  logMode: u32,
  hi: vec3f,
  lit: u32,
  // the grid's box, um: the points sampled lie within it
  gridLo: vec3f,
  // a voxel's least width on the screen with its edges, device px
  edgeMinPx: f32,
  gridHi: vec3f,
  // the voxels' edges drawn (1) or not
  edges: u32,
  // the unit vector towards the camera, the light's direction
  toEye: vec3f,
  pad0: f32,
  range: vec2f,
  // the ambient light, and the diffuse light of a face facing the camera
  light: vec2f,
  // the colour of a voxel without a value (a vessel's lumen), lit as the face
  lumen: vec4f,
  // the eye, um: the floors of the lumens lie along its rays
  eye: vec3f,
  pad1: f32,
  // the voxels' edges' colour, RGBA
  edgeColour: vec4f,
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

// The point of fragment `in` on its face exactly (no interpolation error along its normal),
// within the grid: a point on its high end samples its last voxels, as the slice there does.
fn onFace(in: Out) -> vec3f {
  var p = in.world;
  p[in.axis] = in.plane;
  let inset = vtab.voxelUm * 1e-3;
  return clamp(p, faces.gridLo, faces.gridHi - vec3f(inset));
}

@fragment
fn fs(in: Out) -> @location(0) vec4f {
  // the change of the point a px across and down the screen (here, in uniform control flow)
  let dpx = dpdx(in.world);
  let dpy = dpdy(in.world);
  let p = onFace(in);
  let s = sampleVoxel(p);
  if (isNan(s.x)) {
    discard;
  }
  let t = normalized(s.x);
  let index = i32(floor(t * 255.0 + 0.5));
  var colour = textureLoad(colormap, vec2i(index, 0), 0).rgb * in.light;
  if (faces.edges == 1u) {
    let u = (in.axis + 1u) % 3u;
    let v = (in.axis + 2u) % 3u;
    colour = withVoxelEdges(
      colour, p, dpx, dpy, u, v, s.y, faces.edgeColour, faces.edgeMinPx, true,
    );
  }
  return vec4f(colour, 1.0);
}

@fragment
fn fsLines(in: Out) -> @location(0) vec4f {
  let s = sampleAtlas(onFace(in));
  let c = lineColour(s.x, s.z);
  if (!(c.a > 0.0)) {
    discard;
  }
  return c;
}

// The most cells a lumen's floor is looked for in along a ray: past them, the floor is where it
// stopped.
const LUMEN_STEPS: u32 = 256u;

// The largest cell holding `x` (um) whose voxels all draw nothing, from the coarsest level down to
// `L`: an absent brick, or a voxel without a value (a coarser level has no value only where none
// of its finer voxels has, the means the store writes); else the voxel of level `L`. Its low
// corner (xyz, um) and its edge (w, um).
fn emptyCell(x: vec3f, L: u32) -> vec4f {
  for (var i = 0u; i < vtab.levels - L; i++) {
    let l = vtab.levels - 1u - i;
    let d = vtab.dims[l];
    let size = vtab.voxelUm * f32(1u << l);
    let c = clamp(vec3i(floor((x - vtab.minUm) / size)), vec3i(0), vec3i(d.xyz) - vec3i(1));
    let b = vec3u(c) / BRICK;
    let nb = (d.xyz + vec3u(BRICK - 1u)) / BRICK;
    let entry = pages[d.w + b.x + nb.x * (b.y + nb.y * b.z)];
    if (entry == ABSENT) {
      let brick = size * f32(BRICK);
      return vec4f(vtab.minUm + vec3f(b) * brick, brick);
    }
    if (entry != NOT_RESIDENT && isNan(texel(slotOrigin(entry), c - vec3i(b * BRICK)))) {
      return vec4f(vtab.minUm + vec3f(c) * size, size);
    }
  }
  let h = vtab.voxelUm * f32(1u << L);
  return vec4f(vtab.minUm + floor((x - vtab.minUm) / h) * h, h);
}

// The floor of the lumen under `p` (um, a point of a face without a value) as the eye sees it: the
// first point along the eye's ray through `p` in a voxel of level `L` with a value (or of which no
// level is held yet), the voxel just past the face first; else where the ray leaves the box drawn,
// or where the march stopped. Empty space is crossed a cell at a time, the largest about the ray
// (`emptyCell`: whole coarse voxels and absent bricks in one step). At least a quarter of a voxel
// behind the face, so that a tube's cap on the face (as near as the face) is drawn over it.
fn lumenFloor(p: vec3f, L: u32) -> vec3f {
  let d = normalize(p - faces.eye);
  let lo = max(faces.lo, faces.gridLo);
  let hi = min(faces.hi, faces.gridHi);
  let h = vtab.voxelUm * f32(1u << L);
  var exit = 1e30;
  for (var a = 0u; a < 3u; a++) {
    if (abs(d[a]) > 1e-6) {
      exit = min(exit, (select(lo[a], hi[a], d[a] > 0.0) - p[a]) / d[a]);
    }
  }
  let least = 0.25 * h;
  // a step into the next cell past a border, along the ray (um)
  let nudge = 1e-3 * h;
  var t = 0.0;
  for (var k = 0u; k < LUMEN_STEPS; k++) {
    if (t >= exit) {
      return p + d * max(exit, least);
    }
    let x = p + d * (t + nudge);
    let held = heldVoxel(L, vec3i(floor((x - vtab.minUm) / h)));
    if (held.y == 0.0 || !isNan(held.x)) {
      return p + d * max(t, least);
    }
    // past the empty cell about `x`: where the ray leaves it
    let cell = emptyCell(x, L);
    var out = 1e30;
    for (var a = 0u; a < 3u; a++) {
      if (abs(d[a]) > 1e-6) {
        out = min(out, (select(cell[a], cell[a] + cell.w, d[a] > 0.0) - p[a]) / d[a]);
      }
    }
    t = max(out, t + nudge);
  }
  return p + d * max(t, least);
}

// A lumen: its colour, at the depth of its floor.
struct Lumen {
  @builtin(frag_depth) depth: f32,
  @location(0) colour: vec4f,
}

@fragment
fn fsLumen(in: Out) -> Lumen {
  let p = onFace(in);
  let s = sampleVoxel(p);
  if (!isNan(s.x)) {
    discard;
  }
  // the level the face drew there (none loaded: the finest wanted)
  let level = select(vtab.finest, u32(s.y), s.y >= 0.0);
  let c = faces.viewProj * vec4f(lumenFloor(p, level), 1.0);
  return Lumen(clamp(c.z / c.w, 0.0, 1.0), vec4f(faces.lumen.rgb * in.light, 1.0));
}
