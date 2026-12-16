// The look of the iso-lines a voxel panel draws (the pressure lines, on a slice and on the
// cutaway's faces): the 2D view's pressure lines of a mesh (src/gpu/flow2d-style.ts), white over
// a soft dark halo, both translucent, so that they read on every colour of a map; and the WGSL
// both shaders share, the uniform of the lines and their coverage of a pixel.
import { PRESSURE_LINE_STYLES } from '../../src/gpu/flow2d-style'

/** The most levels of iso-lines drawn. */
export const MAX_LINE_LEVELS = 32

/** The lines' uniform (`LINES_WGSL`): the core's colour, the halo's, count and widths, levels. */
export const LINES_BYTES = 16 + 16 + 16 + MAX_LINE_LEVELS * 4

/** The look of the lines: the core's and the halo's colour (RGBA 0..1) and width (CSS px). */
export interface LinesLook {
  colour: readonly [number, number, number, number]
  widthPx: number
  halo: readonly [number, number, number, number]
  haloPx: number
}

const [HALO, CORE] = PRESSURE_LINE_STYLES
/** The pressure lines' look, as a mesh's in the 2D view. */
export const PRESSURE_LOOK: LinesLook = {
  colour: CORE?.colour ?? [1, 1, 1, 0.9],
  widthPx: CORE?.width ?? 1.25,
  halo: HALO?.colour ?? [0, 0, 0, 0.45],
  haloPx: HALO?.width ?? 3.25,
}

/**
 * The uniform of the lines of `levels` in `look`, its widths in device px of a page of `dpr`
 * device px per CSS px.
 */
export function linesUniform(
  levels: readonly number[],
  look: LinesLook = PRESSURE_LOOK,
  dpr = 1,
): ArrayBuffer {
  const data = new ArrayBuffer(LINES_BYTES)
  const f = new Float32Array(data)
  const u = new Uint32Array(data)
  f.set(look.colour, 0)
  f.set(look.halo, 4)
  const shown = levels.slice(0, MAX_LINE_LEVELS)
  u[8] = shown.length
  f[9] = look.widthPx * dpr
  f[10] = look.haloPx * dpr
  f.set(shown, 12)
  return data
}

/**
 * The lines' uniform at `@group(0) @binding(2)` and `lineColour(v, exact)`: the colour
 * (non-premultiplied RGBA) of a pixel of value `v` (called in uniform control flow: it takes
 * `fwidth(v)`), its core over its halo, each where the value lies within half its width (in
 * pixels, by the value's screen-space change) of a level, antialiased over one pixel; alpha 0 away
 * from every level, where `v` is NaN, and where `v` is not the field's between voxels (`exact` 0,
 * atlas.wgsl `sampleAtlas`: the nearest voxel's beside a voxel without a value, a step at each
 * voxel's border whose change is no gradient), there or at a pixel beside it.
 */
export const LINES_WGSL = /* wgsl */ `
struct Lines {
  colour: vec4f,
  halo: vec4f,
  count: u32,
  widthPx: f32,
  haloPx: f32,
  pad0: u32,
  levels: array<vec4f, 8>,
}

@group(0) @binding(2) var<uniform> lines: Lines;

fn lineColour(v: f32, exact: f32) -> vec4f {
  // the value's change per pixel, and whether the samples about the pixel are all the field's, in
  // uniform control flow before any branch
  let w = fwidth(v);
  let steps = fwidth(exact) > 0.0 || exact < 0.5;
  var d = 3.4e38;
  for (var k = 0u; k < min(lines.count, 32u); k++) {
    d = min(d, abs(v - lines.levels[k / 4u][k % 4u]));
  }
  // a value that does not change across the pixel: on a line only where it is the level itself
  let px = select(d / w, select(1e9, 0.0, d == 0.0), !(w > 0.0));
  let core = lines.colour.a * clamp(0.5 * lines.widthPx + 0.5 - px, 0.0, 1.0);
  let around = lines.halo.a * clamp(0.5 * lines.haloPx + 0.5 - px, 0.0, 1.0);
  let a = core + around * (1.0 - core);
  if (!(a > 0.0) || isNan(v) || steps) {
    return vec4f(0.0);
  }
  return vec4f((lines.colour.rgb * core + lines.halo.rgb * around * (1.0 - core)) / a, a);
}
`
