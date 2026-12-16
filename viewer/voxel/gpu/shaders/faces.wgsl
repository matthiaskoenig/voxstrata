// The faces of a box of the voxel grid (the cutaway's kept box), drawn with depth among the
// vessels' tubes: six faces of two triangles each, made from the box's corners by the vertex index,
// wound counterclockwise seen from outside (the faces turned away are culled). Each fragment
// samples the atlas (atlas.wgsl, prepended) at its point, as the slice does (the coordinate along
// the face's normal exactly the face's), and maps the value through the range (linear or log) to
// the colormap, with the edges of the voxels of the level drawn where `edges` (`withVoxelEdges`,
// edges.wgsl, prepended). A face on the grid's boundary is lit by a light at the camera as the FEM
// viewer's surface is (`lit`; Lambert on its normal plus ambient); a cut face, inside the grid, is
// unlit, its colours those of the legend, as the slice's. Where the store holds no value (NaN) the
// face is left out (`fs`), and what lies there is drawn in a pipeline of its own (`fsLumen`), as
// the voxels' mask (meta.ts `MASK_IMAGE`, its table at group 2) tells: a vessel's lumen
// (`MASK_LUMEN`) in its neutral colour (`lumen`), the same on either theme, at the depth of its
// floor (`floorOf`, where the eye's ray meets a voxel with a value), so that what lies in the lumen
// (a tube, the vessels as lines) shows over it and what lies under its floor, in the tissue, does
// not, and an empty lumen (a tree hidden) reads as a lumen, not as the page; a voxel outside the
// field which is no lumen (past a lobule's border) as nothing: the eye looks on along its ray to
// the field's surface (the tissue's wall, as the finite elements' prism shows it), drawn there in
// its voxel's colour, lit as a face of the grid's boundary, else to the page. The iso-lines of
// another image (the pressure lines, `fsLines`) and the outlines of the tags (`fsTags`, of the
// voxels' mask) are drawn over the faces and the lumens in draws of their own, from that image's
// page table, as the slice's (`lineColour`, lines-style.ts, and `tagOutline`, tags-style.ts,
// prepended).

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
  // what a voxel without a value is where the mask does not tell (none held of it yet, or no
  // mask): a lumen (1, a store with vessel trees, whose voxels without a value are mostly their
  // lumens) or the outside of the field (0)
  unknownLumen: u32,
  range: vec2f,
  // the ambient light, and the diffuse light of a face facing the camera
  light: vec2f,
  // the colour of a voxel without a value (a vessel's lumen), lit as the face
  lumen: vec4f,
  // the eye, um: the floors of the lumens lie along its rays
  eye: vec3f,
  // the voxels' mask's table bound at group 2 (1), which tells a lumen from the outside of the
  // field; none (0): no voxel without a value is a lumen
  masked: u32,
  // the voxels' edges' colour, RGBA
  edgeColour: vec4f,
}

@group(0) @binding(0) var<uniform> faces: Faces;
@group(0) @binding(1) var colormap: texture_2d<f32>;
// the voxels' mask's page table (the lumens' pipeline's alone), in the same atlas
@group(2) @binding(0) var<storage, read> maskPages: array<u32>;
@group(2) @binding(1) var<uniform> maskTab: VoxelTable;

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
  var colour: vec3f;
  if (vtab.categoryCount > 0u) {
    // a category's colour, as the slice and the volume draw it; a code of none is not drawn
    if (s.x < 0.0 || s.x >= f32(vtab.categoryCount)) {
      discard;
    }
    colour = vtab.palette[u32(s.x)].rgb * in.light;
  } else {
    let t = normalized(s.x);
    let index = i32(floor(t * 255.0 + 0.5));
    colour = textureLoad(colormap, vec2i(index, 0), 0).rgb * in.light;
  }
  if (faces.edges == 1u) {
    let u = (in.axis + 1u) % 3u;
    let v = (in.axis + 2u) % 3u;
    colour = withVoxelEdges(
      colour, p, dpx, dpy, u, v, s.y, faces.edgeColour, faces.edgeMinPx, true, false,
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

@fragment
fn fsTags(in: Out) -> @location(0) vec4f {
  // the change of the point a px across and down the screen (here, in uniform control flow)
  let dpx = dpdx(in.world);
  let dpy = dpdy(in.world);
  let c = tagOutline(onFace(in), dpx, dpy, (in.axis + 1u) % 3u, (in.axis + 2u) % 3u);
  if (!(c.a > 0.0)) {
    discard;
  }
  return c;
}

// The most cells a lumen's floor is looked for in along a ray (a voxel, or a brick the store does
// not hold): past them, the floor is where it stopped.
const LUMEN_STEPS: u32 = 256u;

// Where the eye's ray through a point of a face without a value meets what lies behind it: the
// point (um), what it is (`hit`: 0 the ray leaves the box drawn or the march stopped, 1 a voxel
// with a value, 2 a voxel of which no level is held yet), that voxel of level `L` (`cell`)
// and the axis of the border the ray entered it across (`across`).
struct Floor {
  point: vec3f,
  hit: u32,
  cell: vec3i,
  across: u32,
}

// The floor under `p` (um, a point of a face without a value, on a face of normal axis `axis`)
// as the eye sees it: the first point along the eye's ray through `p` in a voxel of level `L`
// with a value (or of which no level is held yet), the voxel just past the face first; else where
// the ray leaves the box drawn, or where the march stopped. The march steps from voxel to voxel
// of level `L` by their integer indices, along the ray from `p` in the grid's voxels (no step
// lost to the precision of large coordinates), and crosses a brick of level `L` the store does
// not hold (absent: no value in any of its voxels) in one step. Coarser levels are not trusted to
// tell empty space: a coarse voxel is NaN where its block has no weight, which a voxel with a
// value and no weight has too. At least a quarter of a voxel behind the face, so that a tube's cap
// on the face (as near as the face) is drawn over it.
fn floorOf(p: vec3f, L: u32, axis: u32) -> Floor {
  let d = normalize(p - faces.eye);
  let h = vtab.voxelUm * f32(1u << L);
  // in voxels of level `L` from the grid's low corner: the point, and the ray's change per um
  let q0 = (p - vtab.minUm) / h;
  let dv = d / h;
  let lo = (max(faces.lo, faces.gridLo) - vtab.minUm) / h;
  let hi = (min(faces.hi, faces.gridHi) - vtab.minUm) / h;
  let n = vec3i(vtab.dims[L].xyz);
  let nb = (vtab.dims[L].xyz + vec3u(BRICK - 1u)) / BRICK;
  let brick = i32(BRICK);
  // along the ray (um): where it leaves the box, and the voxel it starts in, just past the face
  var exit = 1e30;
  var iv = vec3i(floor(q0));
  for (var a = 0u; a < 3u; a++) {
    if (abs(dv[a]) > 1e-12) {
      exit = min(exit, (select(lo[a], hi[a], dv[a] > 0.0) - q0[a]) / dv[a]);
      if (dv[a] < 0.0 && f32(iv[a]) == q0[a]) {
        iv[a] -= 1;
      }
    }
  }
  let least = 0.25 * h;
  var t = 0.0;
  var across = axis;
  for (var k = 0u; k < LUMEN_STEPS; k++) {
    if (t >= exit || any(iv < vec3i(0)) || any(iv >= n)) {
      return Floor(p + d * max(min(t, exit), least), 0u, iv, across);
    }
    let b = vec3u(iv) / BRICK;
    let entry = pages[vtab.dims[L].w + b.x + nb.x * (b.y + nb.y * b.z)];
    // the cell crossed: a brick the store does not hold, or a voxel without a value
    var first = iv;
    var size = 1;
    if (entry == ABSENT) {
      first = vec3i(b) * brick;
      size = brick;
    } else {
      let held = heldVoxel(L, iv);
      if (held.y == 0.0) {
        return Floor(p + d * max(t, least), 2u, iv, across);
      }
      if (!isNan(held.x)) {
        return Floor(p + d * max(t, least), 1u, iv, across);
      }
    }
    // where the ray leaves the cell, by its integer borders, and across which
    var out = 1e30;
    for (var a = 0u; a < 3u; a++) {
      if (abs(dv[a]) > 1e-12) {
        let border = f32(first[a] + select(0, size, dv[a] > 0.0));
        let ta = (border - q0[a]) / dv[a];
        if (ta < out) {
          out = ta;
          across = a;
        }
      }
    }
    t = max(out, t);
    // the voxel past that border; along the other axes where the ray is, within the cell
    let q = q0 + dv * t;
    for (var a = 0u; a < 3u; a++) {
      iv[a] = clamp(i32(floor(q[a])), first[a], first[a] + size - 1);
    }
    iv[across] = select(first[across] - 1, first[across] + size, dv[across] > 0.0);
  }
  return Floor(p + d * max(min(t, exit), least), 0u, iv, across);
}

// The voxels' mask at voxel `iv` of level `L`, from the finest level from `L` up which holds
// its brick: x its bits (none in an absent brick), y 1 where known (0: no level holds it yet).
fn maskAt(L: u32, iv: vec3i) -> vec2u {
  for (var l = L; l < maskTab.levels; l++) {
    let d = maskTab.dims[l];
    let c = clamp(iv >> vec3u(l - L), vec3i(0), vec3i(d.xyz) - vec3i(1));
    let b = vec3u(c) / BRICK;
    let nb = (d.xyz + vec3u(BRICK - 1u)) / BRICK;
    let entry = maskPages[d.w + b.x + nb.x * (b.y + nb.y * b.z)];
    if (entry == ABSENT) {
      return vec2u(0u, 1u);
    }
    if (entry != NOT_RESIDENT) {
      let v = texel(slotOrigin(entry), c - vec3i(b * BRICK));
      return vec2u(select(u32(v + 0.5), 0u, isNan(v)), 1u);
    }
  }
  return vec2u(0u, 0u);
}

// What lies behind a point of a face without a value: its colour, at its depth.
struct Lumen {
  @builtin(frag_depth) depth: f32,
  @location(0) colour: vec4f,
}

@fragment
fn fsLumen(in: Out) -> Lumen {
  // the change of the point a px across and down the screen (here, in uniform control flow)
  let dpx = dpdx(in.world);
  let dpy = dpdy(in.world);
  let p = onFace(in);
  let s = sampleVoxel(p);
  if (!isNan(s.x)) {
    discard;
  }
  // the level the face drew there (none loaded: the finest wanted)
  let level = select(vtab.finest, u32(s.y), s.y >= 0.0);
  let behind = floorOf(p, level, in.axis);
  // a vessel's lumen, as the mask says (where it is held): its grey at the depth of its floor
  var lumen = faces.unknownLumen == 1u;
  if (faces.masked == 1u) {
    let iv = vec3i(floor((p - vtab.minUm) / (vtab.voxelUm * f32(1u << level))));
    let m = maskAt(level, iv);
    if (m.y == 1u) {
      lumen = (m.x & MASK_LUMEN) != 0u;
    }
  }
  var colour = faces.lumen.rgb * in.light;
  var depthAt = behind.point;
  if (!lumen) {
    // outside the field: the field's surface where the ray meets it, else nothing
    if (behind.hit != 1u) {
      discard;
    }
    let value = heldVoxel(level, behind.cell).x;
    let index = i32(floor(normalized(value) * 255.0 + 0.5));
    var n = vec3f(0.0);
    n[behind.across] = select(1.0, -1.0, (behind.point - faces.eye)[behind.across] > 0.0);
    var light = 1.0;
    if (faces.lit == 1u) {
      light = faces.light.x + faces.light.y * max(dot(n, faces.toEye), 0.0);
    }
    colour = textureLoad(colormap, vec2i(index, 0), 0).rgb * light;
  } else if (faces.edges == 1u) {
    // the share of its valued neighbours' borders' lines this pixel covers
    let u = (in.axis + 1u) % 3u;
    let v = (in.axis + 2u) % 3u;
    colour = withVoxelEdges(
      colour, p, dpx, dpy, u, v, s.y, faces.edgeColour, faces.edgeMinPx, true, true,
    );
  }
  let c = faces.viewProj * vec4f(depthAt, 1.0);
  // short of the far plane (the depth cleared to): a floor on the box's far side, at the far
  // plane, still draws
  return Lumen(clamp(c.z / c.w, 0.0, 0.9999999), vec4f(colour, 1.0));
}
