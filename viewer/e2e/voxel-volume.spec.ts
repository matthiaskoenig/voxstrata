// The voxel viewer's volume (voxel/gpu/volume-pass.ts) in Chromium with WebGPU (SwiftShader, as
// CI): the grid of 128 x 64 x 8 voxels of 1 um seen from above, orthographically, one pixel per
// voxel column (harness/voxel-volume.ts): a constant field composites to the analytic opacity of 8
// voxels, maximum intensity shows the largest value of each column, NaN is transparent, a ray ends
// at a vessel's tube, a clip box hides what lies outside it, and a tube halfway down a grid of
// 200 um shows through the volume at the default opacity. The cutaway's faces (a grid of 128 x 64
// x 64 voxels cut at z = 45) show the slice's colours on the cut and keep the side asked for.
import { EDGE_STYLE } from '../src/gpu/style'
import { expect, test, type Page } from '@playwright/test'
import { defaultExtinction } from '../voxel/ui/ranges'

type Vec3 = [number, number, number]
const linear = (p: Vec3): number => 1 + 0.5 * p[0] + 0.25 * p[1] + 0.125 * p[2]

let errors: string[] = []
test.beforeEach(({ page }) => {
  errors = []
  page.on('console', (message) => {
    if (message.type() === 'error') errors.push(message.text())
  })
  page.on('pageerror', (error) => errors.push(String(error)))
})
test.afterEach(() => {
  expect(errors).toEqual([])
})

async function open(page: Page, field: 'linear' | 'constant' | 'labels'): Promise<void> {
  await page.goto('/e2e/harness/voxel-volume.html')
  await page.waitForFunction(() => 'voxelVolume' in window)
  await page.evaluate((f) => window.voxelVolume.init(f), field)
}

/** The alpha of `n` voxels of opacity `a` each, as a byte. */
const alphaOf = (a: number, n: number): number => Math.round(255 * (1 - (1 - a) ** n))

test('a_constant_field_composites_to_the_analytic_opacity', async ({ page }) => {
  await open(page, 'constant')
  await page.evaluate(() => window.voxelVolume.upload(0, [0, 0, 0]))
  await page.evaluate(() => window.voxelVolume.upload(0, [1, 0, 0]))
  const rgba = await page.evaluate(() =>
    window.voxelVolume.colours({ mode: 'composite', opacity: 0.1 }),
  )
  const want = alphaOf(0.1, 8)
  for (const [x, y] of [
    [3, 3],
    [64, 32],
    [127, 63],
  ] as const) {
    const a = rgba[(y * 128 + x) * 4 + 3] ?? -1
    expect(Math.abs(a - want)).toBeLessThanOrEqual(1)
  }
})

test('mip_shows_the_largest_value_on_each_ray', async ({ page }) => {
  await open(page, 'linear')
  await page.evaluate(() => window.voxelVolume.upload(0, [0, 0, 0]))
  await page.evaluate(() => window.voxelVolume.upload(0, [1, 0, 0]))
  const values = await page.evaluate(() => window.voxelVolume.mip())
  for (let y = 0; y < 64; y += 7)
    for (let x = 0; x < 128; x += 5) {
      // the field grows with z: the top voxel's centre, z = 7.5 um
      expect(values[y * 128 + x]).toBe(Math.fround(linear([x + 0.5, y + 0.5, 7.5])))
    }
})

test('nan_regions_are_transparent', async ({ page }) => {
  await open(page, 'constant')
  await page.evaluate(() => window.voxelVolume.upload(0, [0, 0, 0], true))
  await page.evaluate(() => window.voxelVolume.upload(0, [1, 0, 0]))
  const rgba = await page.evaluate(() =>
    window.voxelVolume.colours({ mode: 'composite', opacity: 0.1 }),
  )
  expect(rgba[(10 * 128 + 10) * 4 + 3]).toBe(0)
  expect(rgba[(10 * 128 + 100) * 4 + 3]).toBeGreaterThan(0)
})

test('the_volume_ends_at_a_tube', async ({ page }) => {
  // a short tube of radius 2 um on the top of the grid (its axis at z = 8 um, its upper half cut
  // by the grid's top, a cap there) seen from straight above at the middle of the picture, in an
  // opaque white volume: the cap's pixels show its colour alone, as if no volume lay behind it;
  // beside it the volume shows
  await open(page, 'constant')
  await page.evaluate(() => window.voxelVolume.upload(0, [0, 0, 0]))
  await page.evaluate(() => window.voxelVolume.upload(0, [1, 0, 0]))
  const alone = await page.evaluate(() => window.voxelVolume.overTube({ volume: false }))
  const over = await page.evaluate(() => window.voxelVolume.overTube({ volume: true }))
  const at = (rgba: number[], x: number, y: number) =>
    rgba.slice((y * 128 + x) * 4, (y * 128 + x) * 4 + 4)
  const tube = at(alone, 64, 32)
  expect(tube[3]).toBe(255)
  // red, the colour of tree A
  expect(tube[0]).toBeGreaterThan(200)
  for (const [x, y] of [
    [64, 32],
    [63, 31],
    [65, 33],
  ] as const) {
    const want = at(alone, x, y)
    const got = at(over, x, y)
    for (let c = 0; c < 4; c++)
      expect(Math.abs((got[c] ?? 0) - (want[c] ?? 0))).toBeLessThanOrEqual(2)
  }
  // beside the tube: the volume, white, nearly opaque
  for (const [x, y] of [
    [64, 4],
    [10, 32],
  ] as const) {
    expect(at(alone, x, y)[3]).toBe(0)
    expect(at(over, x, y)[3]).toBeGreaterThan(200)
    expect(at(over, x, y)[1]).toBeGreaterThan(200)
  }
})

test('a_clip_box_hides_what_lies_outside', async ({ page }) => {
  await open(page, 'constant')
  await page.evaluate(() => window.voxelVolume.upload(0, [0, 0, 0]))
  await page.evaluate(() => window.voxelVolume.upload(0, [1, 0, 0]))
  // the lower half of the grid along z (4 voxels)
  const rgba = await page.evaluate(() =>
    window.voxelVolume.colours({
      mode: 'composite',
      opacity: 0.1,
      clip: { min: [0, 0, 0], max: [128, 64, 4] },
    }),
  )
  const a = rgba[(20 * 128 + 20) * 4 + 3] ?? -1
  expect(Math.abs(a - alphaOf(0.1, 4))).toBeLessThanOrEqual(1)
})

test('a_ray_cut_short_adds_the_opacity_of_its_length', async ({ page }) => {
  // the clip at z = 4.5 um: 4.5 voxels of path, not 4 or 5 (no bands where a step is cut short)
  await open(page, 'constant')
  await page.evaluate(() => window.voxelVolume.upload(0, [0, 0, 0]))
  await page.evaluate(() => window.voxelVolume.upload(0, [1, 0, 0]))
  const rgba = await page.evaluate(() =>
    window.voxelVolume.colours({
      mode: 'composite',
      opacity: 0.1,
      clip: { min: [0, 0, 0], max: [128, 64, 4.5] },
    }),
  )
  const a = rgba[(20 * 128 + 20) * 4 + 3] ?? -1
  expect(Math.abs(a - alphaOf(0.1, 4.5))).toBeLessThanOrEqual(1)
})

test('the_volume_beside_a_tube_s_outline_has_no_halo', async ({ page }) => {
  // the outline's pixels, partly the tube's: between the tube's colour over the volume inside and
  // the volume's outside, not darker or lighter than both (as where the volume ends for a whole
  // pixel at a tube which covers some of it)
  await open(page, 'constant')
  await page.evaluate(() => window.voxelVolume.upload(0, [0, 0, 0]))
  await page.evaluate(() => window.voxelVolume.upload(0, [1, 0, 0]))
  const alone = await page.evaluate(() => window.voxelVolume.overTube({ volume: false }))
  const over = await page.evaluate(() => window.voxelVolume.overTube({ volume: true }))
  const alpha = (x: number, y: number) => alone[(y * 128 + x) * 4 + 3] ?? 0
  const green = (x: number, y: number) => over[(y * 128 + x) * 4 + 1] ?? 0
  let outline = 0
  for (let y = 1; y < 63; y++)
    for (let x = 1; x < 127; x++) {
      const a = alpha(x, y)
      if (a === 0 || a === 255) continue
      // its neighbours along the row: one inside the tube, one beside it
      const pair = [
        [x - 1, x + 1],
        [x + 1, x - 1],
      ].find(([i, o]) => alpha(i ?? 0, y) === 255 && alpha(o ?? 0, y) === 0)
      if (!pair) continue
      const [inside, outside] = [green(pair[0] ?? 0, y), green(pair[1] ?? 0, y)]
      const g = green(x, y)
      expect(g).toBeGreaterThanOrEqual(Math.min(inside, outside) - 6)
      expect(g).toBeLessThanOrEqual(Math.max(inside, outside) + 6)
      outline++
    }
  expect(outline).toBeGreaterThan(10)
})

test('the_volume_at_a_tube_s_outline_over_another_tube_has_no_halo', async ({ page }) => {
  // the outline of the near tube (tree A, its cap on the grid's top: no volume before it) over the
  // far one (tree V) beneath it: the pixel's share the far tube shows (that the near tube's own
  // picture leaves) has the white volume before the far tube, as the far tube's pixels beside it
  await open(page, 'constant')
  await page.evaluate(() => window.voxelVolume.upload(0, [0, 0, 0]))
  await page.evaluate(() => window.voxelVolume.upload(0, [1, 0, 0]))
  const own = await page.evaluate(() => window.voxelVolume.overTube({ volume: false }))
  const both = await page.evaluate(() =>
    window.voxelVolume.overTube({ volume: false, behind: true }),
  )
  const over = await page.evaluate(() =>
    window.voxelVolume.overTube({ volume: true, behind: true }),
  )
  const at = (rgba: number[], x: number, y: number, c: number) => rgba[(y * 128 + x) * 4 + c] ?? 0
  let outline = 0
  for (let y = 1; y < 63; y++)
    for (let x = 0; x < 128; x++) {
      // the near tube's share of the pixel, the rest the far tube's
      const near = at(own, x, y, 3) / 255
      if (near === 0 || near === 1 || at(both, x, y, 3) < 255) continue
      // a neighbour of the far tube's alone: the volume's opacity before it (white: 255 of it)
      const o = [y - 1, y + 1].find((v) => at(own, x, v, 3) === 0 && at(both, x, v, 3) === 255)
      if (o === undefined) continue
      const opacity = (at(over, x, o, 1) - at(both, x, o, 1)) / (255 - at(both, x, o, 1))
      for (const c of [0, 1, 2]) {
        const far = at(both, x, y, c) - at(own, x, y, c)
        const want = at(own, x, y, c) + (1 - near) * 255 * opacity + (1 - opacity) * far
        expect(Math.abs(at(over, x, y, c) - want)).toBeLessThanOrEqual(8)
      }
      outline++
    }
  expect(outline).toBeGreaterThan(4)
})

test('a_tube_shows_through_the_volume_of_a_grid_of_200_um_at_the_default_opacity', async ({
  page,
}) => {
  // the bile run's grid at 200 um (500 x 500 x 100 voxels): the default extinction per voxel of
  // it, over a tube halfway down 100 voxels (44 before it), where the opacity of 0.05 a voxel the
  // viewer had hid it (its picture almost the volume's alone)
  await open(page, 'constant')
  const perVoxel =
    200 * defaultExtinction({ minUm: [0, 0, 0], voxelUm: 200, dims: [500, 500, 100] })
  const alone = await page.evaluate(() => window.voxelVolume.throughVolume(0))
  const shown = await page.evaluate((e) => window.voxelVolume.throughVolume(e), perVoxel)
  const before = await page.evaluate(
    (e) => window.voxelVolume.throughVolume(e),
    -Math.log(1 - 0.05),
  )
  /** How far the tube's pixels are from the volume's beside them, the largest channel, 0 to 1. */
  const contrast = (rgba: number[]): number => {
    const at = (x: number, y: number, c: number) => rgba[(y * 128 + x) * 4 + c] ?? 0
    const tube = (x: number, y: number) => alone[(y * 128 + x) * 4 + 3] === 255
    let sum = 0
    let n = 0
    for (let y = 8; y < 56; y++)
      for (let x = 2; x < 126; x++) {
        if (!tube(x, y)) continue
        // the nearest pixel along the row without the tube, the volume's alone
        let o = x
        while (o < 127 && alone[(y * 128 + o) * 4 + 3] !== 0) o++
        if (o >= 127 || at(o, y, 3) === 0) continue
        sum += Math.max(...[0, 1, 2].map((c) => Math.abs(at(x, y, c) - at(o, y, c)))) / 255
        n++
      }
    expect(n).toBeGreaterThan(50)
    return sum / n
  }
  const now = contrast(shown)
  const then = contrast(before)
  console.log(
    `the tube's contrast: ${now.toFixed(3)} at the default, ${then.toFixed(3)} at 0.05 a voxel`,
  )
  expect(now).toBeGreaterThan(0.2)
  expect(then).toBeLessThan(0.12)
})

// The 3D pick (voxel/gpu/pick-pass.ts): what the pixel under the pointer shows first, read back
// from one 1 x 1 pass of its depth and its identity, as the engine runs it on pointer moves.

const dist = (a: readonly number[], b: readonly number[]): number =>
  Math.hypot((a[0] ?? 0) - (b[0] ?? 0), (a[1] ?? 0) - (b[1] ?? 0), (a[2] ?? 0) - (b[2] ?? 0))

test('a_pick_on_an_iso_surface_lies_on_it', async ({ page }) => {
  // a sphere field (each voxel's distance from the centre of a grid of 64^3 voxels of 1 um), its
  // iso-surface at 20 um seen in perspective, the centre in the middle of the picture: a pick on
  // the sphere lies 20 um from the centre within a voxel, on its side towards the eye; beside the
  // sphere an iso view picks nothing (no volume, so no point where the ray enters the grid)
  await open(page, 'constant')
  const { picks, eye } = await page.evaluate(() =>
    window.voxelVolume.pickIso([
      [64, 32],
      [58, 28],
      [71, 37],
      [2, 2],
    ]),
  )
  for (const pick of picks.slice(0, 3)) {
    if (!pick) throw new Error('no pick on the sphere')
    expect(pick.surface).toBe('iso')
    expect(pick.vessel).toBeUndefined()
    expect(Math.abs(dist(pick.um, [32, 32, 32]) - 20)).toBeLessThanOrEqual(1)
    expect(dist(pick.um, eye)).toBeLessThan(dist([32, 32, 32], eye))
    // the ray, from the eye through the point
    const d = dist(pick.um, eye)
    for (let a = 0; a < 3; a++) {
      expect(pick.ray[a]).toBeCloseTo(((pick.um[a] ?? 0) - (eye[a] ?? 0)) / d, 3)
    }
    expect(pick.reach).toBeGreaterThan(0)
  }
  expect(picks[3]).toBeNull()
})

test('a_pick_on_a_tube_names_its_tree_and_radius', async ({ page }) => {
  // seen from above: two pieces of tree V (radius 4 um) along x through the middle of the grid of
  // 64^3 voxels, one tube of their run, and a piece of tree A (radius 2 um) beside them. A pick at
  // a piece's axis names its tree, its radius and that piece (not the run), its point on the
  // tube's upper half; between the tubes nothing (no volume)
  await open(page, 'constant')
  const picks = await page.evaluate(() =>
    window.voxelVolume.pickTubes([
      [20, 32, 32],
      [44, 32, 32],
      [32, 50, 32],
      [32, 10, 32],
    ]),
  )
  const want = [
    { segment: 0, tree: 'V', radius: 4, axis: [20, 32, 32] },
    { segment: 1, tree: 'V', radius: 4, axis: [44, 32, 32] },
    { segment: 2, tree: 'A', radius: 2, axis: [32, 50, 32] },
  ]
  for (const [k, w] of want.entries()) {
    const pick = picks[k]
    if (!pick) throw new Error(`no pick on the tube at ${String(w.axis)}`)
    expect(pick.surface).toBe('tube')
    expect(pick.vessel).toEqual({ segment: w.segment, tree: w.tree, radius: w.radius })
    // on the tube (its radius from its axis along x, within half a voxel), its upper half, seen
    // from above near the point asked
    const [x, y, z] = pick.um
    expect(Math.abs(Math.hypot(y - (w.axis[1] ?? 0), z - 32) - w.radius)).toBeLessThanOrEqual(0.5)
    expect(z).toBeGreaterThan(32)
    expect(Math.abs(x - (w.axis[0] ?? 0))).toBeLessThanOrEqual(1)
    expect(Math.abs(y - (w.axis[1] ?? 0))).toBeLessThanOrEqual(1)
  }
  expect(picks[3]).toBeNull()
})

test('a_pick_on_the_cutaway_is_on_its_face_or_on_a_tube_it_cuts', async ({ page }) => {
  // the tubes of `pickTubes` (tree V of radius 4 um along y = 32 at z = 32) seen from above in a
  // cutaway, its faces opaque: cut at z = 40 the tube lies inside the box kept, hidden, and a pick
  // over it is on the cut face; cut at z = 32 through its axis, its cap on the cut is picked, and
  // beside it the face
  await open(page, 'constant')
  const over = await page.evaluate(() =>
    window.voxelVolume.pickCutaway(
      [
        [20, 32, 32],
        [32, 10, 32],
      ],
      40,
    ),
  )
  for (const pick of over) {
    expect(pick?.surface).toBe('face')
    expect(pick?.vessel).toBeUndefined()
    expect(Math.abs((pick?.um[2] ?? 0) - 40)).toBeLessThanOrEqual(0.01)
  }
  const through = await page.evaluate(() =>
    window.voxelVolume.pickCutaway(
      [
        [20, 32, 32],
        [32, 10, 32],
      ],
      32,
    ),
  )
  expect(through[0]?.surface).toBe('tube')
  expect(through[0]?.vessel).toEqual({ segment: 0, tree: 'V', radius: 4 })
  expect(Math.abs((through[0]?.um[2] ?? 0) - 32)).toBeLessThanOrEqual(0.5)
  expect(through[1]?.surface).toBe('face')
  expect(Math.abs((through[1]?.um[2] ?? 0) - 32)).toBeLessThanOrEqual(0.01)
})

test('a_pick_in_a_volume_without_a_surface_is_where_the_ray_enters_the_box', async ({ page }) => {
  // the grid of 128 x 64 x 8 voxels of 1 um seen from above and the side in perspective, the
  // volume view: the pixel of a point on a face of the box towards the eye, with no surface, picks
  // the point of that face its ray enters (on it within half a voxel, within two pixels of the
  // point), or of the box a cutaway keeps; a pixel beside the box picks nothing
  await open(page, 'constant')
  const { eye } = await page.evaluate(() => window.voxelVolume.pickEntry([]))
  for (const box of [
    { min: [0, 0, 0], max: [128, 64, 8] },
    { min: [0, 0, 0], max: [128, 64, 4] },
  ] as { min: Vec3; max: Vec3 }[]) {
    const top = box.max[2]
    // the side faces towards the eye: x and y
    const sx = eye[0] > box.max[0] ? box.max[0] : box.min[0]
    const sy = eye[1] > box.max[1] ? box.max[1] : box.min[1]
    const points: Vec3[] = [
      [64, 32, top],
      [20, 10, top],
      [110, 55, top],
      [sx, 30, top * 0.75],
      [70, sy, top * 0.75],
    ]
    const clip = box.max[2] < 8 ? box : undefined
    const { picks, corner } = await page.evaluate(
      ({ points, clip }) => window.voxelVolume.pickEntry(points, clip),
      { points, clip },
    )
    for (const [k, pick] of picks.entries()) {
      const want = points[k] ?? [0, 0, 0]
      if (!pick) throw new Error(`no pick at ${String(want)}`)
      expect(pick.surface).toBe('entry')
      // within the box, on one of its faces
      let face: { axis: number; side: number } | undefined
      for (let a = 0; a < 3; a++) {
        const v = pick.um[a] ?? NaN
        expect(v).toBeGreaterThanOrEqual(box.min[a] ?? 0)
        expect(v).toBeLessThanOrEqual(box.max[a] ?? 0)
        if (Math.abs(v - (box.min[a] ?? 0)) <= 0.5) face = { axis: a, side: -1 }
        if (Math.abs(v - (box.max[a] ?? 0)) <= 0.5) face = { axis: a, side: 1 }
      }
      if (!face) throw new Error(`${String(pick.um)} is on no face of the box`)
      // a face the ray enters: it comes from outside, against the face's outward normal
      expect((pick.ray[face.axis] ?? 0) * face.side).toBeLessThan(0)
      // where the point asked lies, within the two pixels a pick may be off
      expect(dist(pick.um, want)).toBeLessThanOrEqual(pick.reach)
    }
    // the top face's points lie on it exactly
    for (const pick of picks.slice(0, 3)) expect(pick?.um[2]).toBe(top)
    expect(corner).toBeNull()
  }
})

test('picks_run_one_at_a_time_and_the_last_wins', async ({ page }) => {
  // Review Focus 3: the pointer swept over the sphere, 10 moves in a frame, then 10 more while
  // that frame's pick is in flight: never more than one pick in flight, one for the first frame
  // and one for the last position asked meanwhile, and the readout (the last pick told) is that
  // of the last position, as a pick there alone reads it
  await open(page, 'constant')
  const swept = await page.evaluate(() => window.voxelVolume.sweep())
  expect(swept.most).toBe(1)
  expect(swept.runs).toBe(2)
  expect(swept.told.at(-1)?.at).toEqual(swept.last)
  const told = swept.told.at(-1)?.pick
  if (!told || !swept.alone) throw new Error('no pick at the last position')
  expect(told.surface).toBe('iso')
  expect(dist(told.um, swept.alone.um)).toBeLessThan(1e-6)
  // each pick told once, in their order: the first frame's last position, then the last one
  expect(swept.told.map((t) => t.at)).toEqual([swept.first, swept.last])
})

/** The largest difference of the colour channels of pixel `i` of `a` and `b`. */
function colourGap(a: number[], b: number[], i: number): number {
  return Math.max(...[0, 1, 2].map((c) => Math.abs((a[4 * i + c] ?? 0) - (b[4 * i + c] ?? 0))))
}

test('the_cut_face_shows_the_plane_s_values', async ({ page }) => {
  // the side below z = 45 kept, seen from straight above: the cut face is all that shows, each
  // pixel the colour the slice z = 45 has there (the field grows along x and y: no two columns
  // alike)
  await open(page, 'linear')
  const faces = await page.evaluate(() =>
    window.voxelVolume.faces({ cut: 45, side: 'below', view: 'above' }),
  )
  const slice = await page.evaluate(() => window.voxelVolume.facesSlice(45))
  let worst = 0
  for (let y = 1; y < 63; y++)
    for (let x = 1; x < 127; x++) {
      const i = y * 128 + x
      expect(faces[4 * i + 3]).toBe(255)
      worst = Math.max(worst, colourGap(faces, slice, i))
    }
  expect(worst).toBeLessThanOrEqual(2)
  // the slice's colours change over the face: it is not one colour
  const corner = (x: number, y: number) => slice.slice(4 * (y * 128 + x), 4 * (y * 128 + x) + 3)
  const [low, high] = [corner(1, 1), corner(126, 62)]
  expect(Math.max(...low.map((c, k) => Math.abs(c - (high[k] ?? 0))))).toBeGreaterThan(40)
})

test('cut_face_edges_are_antialiased', async ({ page }) => {
  // the cut face z = 45 seen from above at 6.5 px per um: the borders of the 1 um voxels lie on a
  // pixel's edge (x even) or on a pixel's centre (x odd). Each border's edge carries the ink of one
  // pixel in all (style.ts EDGE_STYLE over the face's colour), over the pixels about it: on a
  // pixel's edge half on each side, not all on one; so that, turned, a line does not jump from
  // pixel to pixel
  await open(page, 'linear')
  const draw = (edges: boolean) =>
    page.evaluate(
      (edges) =>
        window.voxelVolume.faces({ cut: 45, side: 'below', view: 'above', pxPerUm: 6.5, edges }),
      edges,
    )
  const [plain, edged] = [await draw(false), await draw(true)]
  const pxPerUm = 6.5
  const x0 = 64 - 64 / pxPerUm
  const y0 = 32 - 32 / pxPerUm
  /** The share of the edge's ink on pixel (c, j): 0 none, 1 all of it. */
  const ink = (c: number, j: number) => {
    const i = 4 * (j * 128 + c)
    const shares = [0, 1, 2]
      .filter((k) => (plain[i + k] ?? 0) > 40)
      .map((k) => 1 - (edged[i + k] ?? 0) / (plain[i + k] ?? 1))
    return shares.reduce((a, b) => a + b, 0) / shares.length / EDGE_STYLE.colour[3]
  }
  let rows = 0
  for (let j = 0; j < 64; j++) {
    const y = y0 + (j + 0.5) / pxPerUm
    if (Math.abs(y - Math.round(y)) * pxPerUm < 2) continue
    rows++
    for (let x = Math.ceil(x0) + 1; x < x0 + 128 / pxPerUm - 1; x++) {
      const b = (x - x0) * pxPerUm
      const about = [-2, -1, 0, 1].map((d) => Math.floor(b) + d)
      const shares = about.map((c) => ink(c, j))
      const sum = shares.reduce((a, s) => a + s, 0)
      const where = `border x ${String(x)} in row ${String(j)}: ${shares.map((s) => s.toFixed(2)).join(' ')}`
      expect(Math.abs(sum - 1), where).toBeLessThan(0.25)
      if (x % 2 === 0) expect(Math.max(...shares), where).toBeLessThan(0.65)
    }
  }
  expect(rows).toBeGreaterThanOrEqual(15)
})

test('cut_face_edges_against_a_lumen_carry_one_pixel_of_ink_at_every_phase', async ({ page }) => {
  // the cut face z = 45 of the grid with no value from x = 62 to 64 um (its lumen, grey), seen
  // from above at zooms which put the lumen's two borders at different phases of the pixels: the
  // ink of each border's line, all on the side with values, adds up to one pixel's at each zoom,
  // not between a half and one as the pixels over the border fall in the lumen or not
  await open(page, 'linear')
  for (const pxPerUm of [6.3, 6.5, 6.7, 7.1]) {
    const draw = (edges: boolean) =>
      page.evaluate(
        ({ pxPerUm, edges }) =>
          window.voxelVolume.faces({
            cut: 45,
            side: 'below',
            view: 'above',
            pxPerUm,
            edges,
            holed: true,
          }),
        { pxPerUm, edges },
      )
    const [plain, edged] = [await draw(false), await draw(true)]
    const x0 = 64 - 64 / pxPerUm
    const y0 = 32 - 32 / pxPerUm
    const ink = (c: number, j: number) => {
      const i = 4 * (j * 128 + c)
      const shares = [0, 1, 2]
        .filter((k) => (plain[i + k] ?? 0) > 40)
        .map((k) => 1 - (edged[i + k] ?? 0) / (plain[i + k] ?? 1))
      // a pixel drawn in none (the page through the lumen's grey, a dark colour): no ink
      if (shares.length === 0) return 0
      return shares.reduce((a, b) => a + b, 0) / shares.length / EDGE_STYLE.colour[3]
    }
    let rows = 0
    for (let j = 0; j < 64; j++) {
      const y = y0 + (j + 0.5) / pxPerUm
      if (Math.abs(y - Math.round(y)) * pxPerUm < 2.5) continue
      rows++
      for (const x of [62, 64]) {
        const b = (x - x0) * pxPerUm
        const about = [-3, -2, -1, 0, 1, 2].map((d) => Math.floor(b) + d)
        const shares = about.map((c) => ink(c, j))
        const sum = shares.reduce((a, s) => a + s, 0)
        const where = `${String(pxPerUm)} px per um, border x ${String(x)} in row ${String(j)}: ${shares.map((s) => s.toFixed(2)).join(' ')}`
        expect(Math.abs(sum - 1), where).toBeLessThan(0.15)
      }
    }
    expect(rows).toBeGreaterThanOrEqual(10)
  }
})

test('the_cutaway_shows_the_field_s_surface_behind_its_outside_and_grey_in_a_lumen', async ({
  page,
}) => {
  // a field constant along y whose voxels of y 0 to 8 um have no value: outside the field (the
  // voxels' mask: neither in the domain nor a lumen), the cutaway seen from the side shows the
  // field's surface behind them, y = 8 um, as the face of the field with values there (its
  // colours along x and z, lit as the grid's boundary), not a grey slab; seen from above, the cut
  // face over them shows the page (the rays find no surface down to the grid's bottom). Where the
  // mask says they are a vessel's lumen, they are grey, from the side and from above
  await open(page, 'linear')
  const draw = (front: 'tissue' | 'lumen' | 'void', view: 'side' | 'above') =>
    page.evaluate(
      ({ front, view }) => window.voxelVolume.faces({ cut: 45, side: 'below', view, front }),
      { front, view },
    )
  const [tissue, outside, lumen] = [
    await draw('tissue', 'side'),
    await draw('void', 'side'),
    await draw('lumen', 'side'),
  ]
  const rgba = (bytes: number[], i: number) => bytes.slice(4 * i, 4 * i + 4)
  // faces-pass.ts `LUMEN_COLOUR`, 0.5, lit facing the camera by the whole of `HEADLIGHT`
  const grey = 128
  for (const x of [2, 40, 64, 100, 125]) {
    for (const z of [2, 20, 43]) {
      const i = z * 128 + x
      const where = `x ${String(x)}, z ${String(z)}`
      const [seen, behind] = [rgba(tissue, i), rgba(outside, i)]
      expect(behind[3], where).toBe(255)
      for (const k of [0, 1, 2]) {
        const off = Math.abs((behind[k] ?? 0) - (seen[k] ?? 0))
        expect(off, `${where}, channel ${String(k)}`).toBeLessThanOrEqual(1)
      }
      for (const c of rgba(lumen, i).slice(0, 3))
        expect(Math.abs(c - grey), where).toBeLessThanOrEqual(1)
    }
  }
  const [voidAbove, lumenAbove] = [await draw('void', 'above'), await draw('lumen', 'above')]
  for (const x of [10, 64, 120]) {
    for (const y of [1, 4, 7]) {
      const i = y * 128 + x
      expect(rgba(voidAbove, i)[3], `above, x ${String(x)}, y ${String(y)}`).toBe(0)
      for (const c of rgba(lumenAbove, i).slice(0, 3))
        expect(Math.abs(c - grey)).toBeLessThanOrEqual(1)
    }
    // the cut face with values beside them, as ever
    expect(rgba(voidAbove, 20 * 128 + x)[3]).toBe(255)
  }
})

test('the_kept_side_follows_side', async ({ page }) => {
  // seen from the side (a row per um of z): the side above z = 45 kept shows its faces from z = 45
  // up, nothing below; the side below the opposite
  await open(page, 'linear')
  const above = await page.evaluate(() =>
    window.voxelVolume.faces({ cut: 45, side: 'above', view: 'side' }),
  )
  const below = await page.evaluate(() =>
    window.voxelVolume.faces({ cut: 45, side: 'below', view: 'side' }),
  )
  const alpha = (rgba: number[], x: number, z: number) => rgba[4 * (z * 128 + x) + 3]
  for (const x of [1, 40, 64, 100, 126]) {
    for (const z of [1, 20, 44]) {
      expect(alpha(above, x, z)).toBe(0)
      expect(alpha(below, x, z)).toBe(255)
    }
    for (const z of [46, 55, 62]) {
      expect(alpha(above, x, z)).toBe(255)
      expect(alpha(below, x, z)).toBe(0)
    }
  }
})

test('categorical voxels keep their colors across a boundary with hidden background', async ({
  page,
}) => {
  await open(page, 'labels')
  const rgba = await page.evaluate(async () => {
    await window.voxelVolume.upload(0, [0, 0, 0])
    await window.voxelVolume.upload(0, [1, 0, 0])
    return window.voxelVolume.colours({ mode: 'composite', opacity: 0.1 })
  })
  const pixel = (x: number) => rgba.slice(x * 4, x * 4 + 4)
  expect(pixel(31)).toEqual([255, 85, 0, 255])
  expect(pixel(32)).toEqual([0, 119, 255, 255])
  expect(pixel(64)).toEqual([0, 0, 0, 0])
  const { picks } = await page.evaluate(() =>
    window.voxelVolume.pickEntry([
      [40, 32, 3.5],
      [96, 32, 3.5],
    ]),
  )
  expect(picks[0]?.surface).toBe('face')
  expect(Math.floor(picks[0]?.um[2] ?? -1)).toBe(3)
  expect(picks[1]).toBeNull()
})
