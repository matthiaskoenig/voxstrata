// The voxel viewer's slices (voxel/gpu/slice-pass.ts) in Chromium with WebGPU (SwiftShader, as
// CI): a plane through the atlas drawn in value mode (r and g: the value and the level drawn) and in
// colour mode, on a grid of 128 x 64 x 8 voxels of 1 um whose bricks the harness fills
// (harness/voxel-slice.ts), as the FEM viewer's picture (y downwards across z, z upwards across x
// and y; the harness's row 0 is the picture's bottom): at level 0 every pixel centre on a voxel
// centre reads the stored value exactly, a coarse slice its coarse values, NaN the background, a
// log range decades evenly; and a flat store (a 2D lobule's) in the viewer's page: it opens in a
// slice which draws its values, its volume and iso views say they need more than one layer.
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, test, type Page } from '@playwright/test'
import { PNG } from 'pngjs'
import { EDGE_STYLE, TAG_HALO, TAG_LINE_WIDTH } from '../src/gpu/style'
import { fixtureVoxel, flatFixture, flatValue } from '../scripts/fixture-voxel'
import { serve, type Served } from '../scripts/serve'
import type { DomainPattern, TagsPattern } from './harness/voxel-slice'

type Vec3 = [number, number, number]
const linear = (p: Vec3): number => 1 + 0.5 * p[0] + 0.25 * p[1] + 0.125 * p[2]

let errors: string[] = []
test.beforeEach(({ page }) => {
  errors = []
  page.on('console', (message) => {
    // a store without vessels (a lobule's): the browser logs the 404 of their group, which the
    // viewer reads as none
    const absent = message.location().url.includes('/vessels/') && /\b404\b/.test(message.text())
    if (message.type() === 'error' && !absent) errors.push(message.text())
  })
  page.on('pageerror', (error) => errors.push(String(error)))
})
test.afterEach(() => {
  expect(errors).toEqual([])
})

async function open(
  page: Page,
  field: 'linear' | 'decades' | 'holed' = 'linear',
  dims?: Vec3,
): Promise<void> {
  await page.goto('/e2e/harness/voxel-slice.html')
  await page.waitForFunction(() => 'slice' in window)
  await page.evaluate(({ field, dims }) => window.slice.init(field, dims), { field, dims })
}

test('a_level_0_slice_equals_the_stored_values', async ({ page }) => {
  await open(page)
  await page.evaluate(() => window.slice.upload(0, [0, 0, 0]))
  await page.evaluate(() => window.slice.upload(0, [1, 0, 0]))
  // the plane z = 3.5 um (voxel centres of z index 3), 128 x 64 px over the grid's 128 x 64 um,
  // y downwards: the bottom row is y = 63
  const { values, levels } = await page.evaluate(() =>
    window.slice.values({ axis: 2, positionUm: 3.5, width: 128, height: 64, finest: 0 }),
  )
  for (let y = 0; y < 64; y++)
    for (let x = 0; x < 128; x++) {
      const i = (63 - y) * 128 + x
      expect(levels[i]).toBe(0)
      expect(values[i]).toBe(Math.fround(linear([x + 0.5, y + 0.5, 3.5])))
    }
})

test('a_coarse_slice_equals_the_stored_coarse_values', async ({ page }) => {
  await open(page)
  await page.evaluate(() => window.slice.upload(1, [0, 0, 0]))
  // level 1's voxel centres: x, y = 1, 3, 5, ... um; the plane z = 3 um; 64 x 32 px
  const { values, levels } = await page.evaluate(() =>
    window.slice.values({ axis: 2, positionUm: 3, width: 64, height: 32, finest: 0 }),
  )
  for (let y = 0; y < 32; y++)
    for (let x = 0; x < 64; x++) {
      const i = (31 - y) * 64 + x
      expect(levels[i]).toBe(1)
      expect(values[i]).toBe(Math.fround(linear([2 * x + 1, 2 * y + 1, 3])))
    }
})

test('a_slice_along_x_reads_its_plane', async ({ page }) => {
  await open(page)
  await page.evaluate(() => window.slice.upload(0, [1, 0, 0]))
  // the plane x = 100.5 um: its in-plane axes y (width, 64 px) and z (height, 8 px, upwards)
  const { values, levels } = await page.evaluate(() =>
    window.slice.values({ axis: 0, positionUm: 100.5, width: 64, height: 8, finest: 0 }),
  )
  for (let z = 0; z < 8; z++)
    for (let y = 0; y < 64; y++) {
      const i = z * 64 + y
      expect(levels[i]).toBe(0)
      expect(values[i]).toBe(Math.fround(linear([100.5, y + 0.5, z + 0.5])))
    }
})

test('nan_draws_as_the_background', async ({ page }) => {
  await open(page)
  await page.evaluate(() => window.slice.upload(0, [0, 0, 0], true))
  await page.evaluate(() => window.slice.upload(0, [1, 0, 0]))
  const rgba = await page.evaluate(() =>
    window.slice.colours({
      axis: 2,
      positionUm: 3.5,
      width: 128,
      height: 64,
      range: [0, 200],
      log: false,
      colormap: 'grey',
    }),
  )
  // left half absent: the background (transparent); right half the field, opaque
  expect(rgba.slice(0, 4)).toEqual([0, 0, 0, 0])
  const right = (10 * 128 + 100) * 4
  expect(rgba[right + 3]).toBe(255)
})

test('a_log_range_maps_decades_evenly', async ({ page }) => {
  await open(page, 'decades')
  await page.evaluate(() => window.slice.upload(0, [0, 0, 0]))
  await page.evaluate(() => window.slice.upload(0, [1, 0, 0]))
  // the field is 1 for x < 32 um, 10 below 64, 100 below 96, 1000 beyond; log range [1, 100]
  const rgba = await page.evaluate(() =>
    window.slice.colours({
      axis: 2,
      positionUm: 3.5,
      width: 128,
      height: 64,
      range: [1, 100],
      log: true,
      colormap: 'grey',
    }),
  )
  const grey = (x: number) => rgba[(10 * 128 + x) * 4] ?? -1
  expect(grey(16)).toBe(0)
  expect(Math.abs(grey(48) - 128)).toBeLessThanOrEqual(1)
  expect(grey(80)).toBe(255)
  // past the range: clamped to its end
  expect(grey(112)).toBe(255)
})

test('pressure_lines_on_a_slice_lie_on_the_level_set', async ({ page }) => {
  await open(page)
  await page.evaluate(() => window.slice.upload(0, [0, 0, 0]))
  await page.evaluate(() => window.slice.upload(0, [1, 0, 0]))
  // the lines of the levels 10, 30 and 50 of the linear field on the plane z = 3.5 um, drawn alone
  // over a transparent picture, 256 x 128 px (2 px per um): each pixel a line covers lies within
  // a line's width of a level, every level has its line, and pixels far from every level are
  // clear
  const levels = [10, 30, 50]
  const alpha = await page.evaluate(
    (levels) => window.slice.lines({ axis: 2, positionUm: 3.5, width: 256, height: 128, levels }),
    levels,
  )
  const hits = new Map<number, number>(levels.map((l) => [l, 0]))
  for (let y = 0; y < 128; y++)
    for (let x = 0; x < 256; x++) {
      // y downwards: the bottom row is the plane's highest y
      const a = alpha[(127 - y) * 256 + x] ?? 0
      const v = linear([(x + 0.5) / 2, (y + 0.5) / 2, 3.5])
      // the field changes by about 0.28 per pixel (its gradient 0.5, 0.25 at 2 px per um)
      const nearest = levels.reduce((m, l) => (Math.abs(v - l) < Math.abs(v - m) ? l : m))
      const px = Math.abs(v - nearest) / 0.28
      if (a > 0) {
        expect(px, `pixel ${String(x)}, ${String(y)}: ${String(v)}`).toBeLessThan(2.5)
        if (a > 128) hits.set(nearest, (hits.get(nearest) ?? 0) + 1)
      }
      if (px > 3) expect(a, `pixel ${String(x)}, ${String(y)}`).toBe(0)
    }
  for (const [level, n] of hits) expect(n, `level ${String(level)}`).toBeGreaterThan(50)
})

/**
 * A part of the plane z = 3.5 um about its centre at `pxPerUm`, 64 x 64 px, drawn without and with
 * the voxels' edges (grey over 0 to 64).
 */
async function zoomed(page: Page, pxPerUm: number): Promise<{ plain: number[]; edged: number[] }> {
  const draw = (edges: boolean) =>
    page.evaluate(
      ({ pxPerUm, edges }) =>
        window.slice.colours({
          axis: 2,
          positionUm: 3.5,
          width: 64,
          height: 64,
          range: [0, 64],
          log: false,
          colormap: 'grey',
          pxPerUm,
          edges,
        }),
      { pxPerUm, edges },
    )
  return { plain: await draw(false), edged: await draw(true) }
}

/**
 * Per pixel of a 64 x 64 picture (row 0 its top, as on the screen): whether `edged` has the edge
 * colour over `plain`'s (style.ts `EDGE_STYLE`, over the value's colour), the same colour, or
 * another.
 */
function edgesOf(plain: number[], edged: number[]): ('edge' | 'same' | 'other')[][] {
  const [r, g, b, a] = EDGE_STYLE.colour
  const edge = [r, g, b].map((c) => 255 * c * a)
  return Array.from({ length: 64 }, (_, j) =>
    Array.from({ length: 64 }, (_, c) => {
      // the harness's row 0 is the picture's bottom
      const i = 4 * ((63 - j) * 64 + c)
      const p = [0, 1, 2].map((k) => plain[i + k] ?? 0)
      const e = [0, 1, 2].map((k) => edged[i + k] ?? 0)
      if (e.every((v, k) => v === p[k])) return 'same'
      const over = p.map((v, k) => v * (1 - a) + (edge[k] ?? 0))
      return e.every((v, k) => Math.abs(v - (over[k] ?? 0)) <= 1.5) ? 'edge' : 'other'
    }),
  )
}

/**
 * The edges of `zoomed`'s picture at `period` px a voxel, its borders on the picture's px 0,
 * `period`, ...: a line 1 px wide on every border inside it, on one of the two pixels beside it,
 * every other pixel its value's colour (the field's at the pixel's centre, linear between voxel
 * centres: exact).
 */
function expectEdges(
  { plain, edged }: { plain: number[]; edged: number[] },
  period: number,
  pxPerUm: number,
): void {
  const kind = edgesOf(plain, edged)
  const near = (k: number) => k % period === 0 || k % period === period - 1
  for (let j = 0; j < 64; j++)
    for (let c = 0; c < 64; c++) {
      const at = `pixel ${String(c)}, ${String(j)}`
      expect(kind[j]?.[c], at).not.toBe('other')
      if (!near(c) && !near(j)) {
        expect(kind[j]?.[c], at).toBe('same')
        // the plane's point of the pixel's centre: 8 um x 8 um about (64, 32), y downwards
        const x = 64 + (c + 0.5 - 32) / pxPerUm
        const y = 32 + (j + 0.5 - 32) / pxPerUm
        const grey = Math.round((255 * linear([x, y, 3.5])) / 64)
        const i = 4 * ((63 - j) * 64 + c)
        expect(Math.abs((edged[i] ?? 0) - grey), at).toBeLessThanOrEqual(1)
      }
    }
  // across a row and down a column in the middle of the voxels: one pixel of each inner border
  for (let m = period / 2; m < 64; m += period)
    for (let k = period; k < 64; k += period) {
      const across = [kind[m]?.[k - 1], kind[m]?.[k]].filter((x) => x === 'edge')
      const down = [kind[k - 1]?.[m], kind[k]?.[m]].filter((x) => x === 'edge')
      expect(across, `border x ${String(k)} in row ${String(m)}`).toHaveLength(1)
      expect(down, `border y ${String(k)} in column ${String(m)}`).toHaveLength(1)
    }
}

test('voxel_edges_are_drawn_at_the_level_drawn', async ({ page }) => {
  await open(page)
  // level 1 alone: its voxels of 2 um, 16 px at 8 px per um, their edges every 16 px
  await page.evaluate(() => window.slice.upload(1, [0, 0, 0]))
  expectEdges(await zoomed(page, 8), 16, 8)
  // level 0 drawn: the 1 um grid at 8 px a voxel, its edges every 8 px; at 4 px a voxel, the
  // least width drawn, every 4 px
  await page.evaluate(() => window.slice.upload(0, [0, 0, 0]))
  await page.evaluate(() => window.slice.upload(0, [1, 0, 0]))
  expectEdges(await zoomed(page, 8), 8, 8)
  expectEdges(await zoomed(page, 4), 4, 4)
})

test('voxel_edges_against_no_value_lie_on_the_valued_side', async ({ page }) => {
  // the 1 um grid at 6.3 px a voxel (its borders anywhere within a pixel), with no value from
  // x = 62 to 64 um: every border has exactly one edge pixel on a pixel with a value, those against
  // the hole too (where the pixel over the border has its centre in the hole, the one beside it on
  // the valued side), and the hole none
  await open(page, 'holed')
  await page.evaluate(() => window.slice.upload(0, [0, 0, 0]))
  await page.evaluate(() => window.slice.upload(0, [1, 0, 0]))
  const pxPerUm = 6.3
  const { plain, edged } = await zoomed(page, pxPerUm)
  const kind = edgesOf(plain, edged)
  const valued = (j: number, c: number) => plain[4 * ((63 - j) * 64 + c) + 3] === 255
  // the screen position of x (or y) um, px from the picture's left (top)
  const at = (um: number, centre: number) => 32 + (um - centre) * pxPerUm
  const offBorder = (j: number) => {
    const y = 32 + (j + 0.5 - 32) / pxPerUm
    return Math.abs(y - Math.round(y)) * pxPerUm >= 1.5
  }
  let rows = 0
  for (let j = 0; j < 64; j++) {
    if (!offBorder(j)) continue
    rows++
    for (let c = 0; c < 64; c++) {
      const where = `pixel ${String(c)}, ${String(j)}`
      expect(kind[j]?.[c], where).not.toBe('other')
      if (!valued(j, c)) expect(edged[4 * ((63 - j) * 64 + c) + 3], where).toBe(0)
    }
    // the borders with a voxel with a value on a side (not x = 63, inside the hole)
    for (const x of [59, 60, 61, 62, 64, 65, 66, 67, 68, 69]) {
      const b = at(x, 64)
      const near = [Math.floor(b - 1), Math.floor(b), Math.floor(b + 1)].filter(
        (c) => c >= 0 && c < 64 && Math.abs(c + 0.5 - b) < 1 && valued(j, c),
      )
      const drawn = near.filter((c) => kind[j]?.[c] === 'edge')
      expect(drawn, `border x ${String(x)} in row ${String(j)}`).toHaveLength(1)
    }
    // away from every border: the value's colour
    for (let c = 0; c < 64; c++) {
      const x = 64 + (c + 0.5 - 32) / pxPerUm
      if (Math.abs(x - Math.round(x)) * pxPerUm >= 1) {
        expect(kind[j]?.[c], `pixel ${String(c)}, ${String(j)}`).toBe('same')
      }
    }
  }
  expect(rows).toBeGreaterThan(20)
})

test('voxel_edges_are_hidden_below_4_px', async ({ page }) => {
  await open(page)
  // level 1 alone at 2.5 px per um: its voxels 5 px across, edged
  await page.evaluate(() => window.slice.upload(1, [0, 0, 0]))
  const five = await zoomed(page, 2.5)
  const coarse = edgesOf(five.plain, five.edged)
  expect(coarse.flat().filter((k) => k === 'edge').length).toBeGreaterThan(64)
  expect(coarse.flat().filter((k) => k === 'other')).toHaveLength(0)
  // level 0 drawn at 2 and 3 px a voxel: no edge
  await page.evaluate(() => window.slice.upload(0, [0, 0, 0]))
  await page.evaluate(() => window.slice.upload(0, [1, 0, 0]))
  for (const pxPerUm of [2, 3, 2.5]) {
    const { plain, edged } = await zoomed(page, pxPerUm)
    expect(edged, `${String(pxPerUm)} px a voxel`).toEqual(plain)
  }
})

test('pressure_lines_stop_where_the_field_falls_back_to_the_nearest_voxel', async ({ page }) => {
  // the lines of the field with no value from x = 62 to 64 um, at 2 px per um: beside the hole
  // (x 61.5 to 62 and 64 to 64.5 um, the pixels 123 and 128) the sample is its nearest voxel's,
  // a step at each voxel's border, not the field: no line there (before, short dashes along the
  // voxels' borders), and the lines elsewhere as before
  await open(page, 'holed')
  await page.evaluate(() => window.slice.upload(0, [0, 0, 0]))
  await page.evaluate(() => window.slice.upload(0, [1, 0, 0]))
  const levels = [34, 36, 38, 40, 42, 44, 46, 48]
  const alpha = await page.evaluate(
    (levels) => window.slice.lines({ axis: 2, positionUm: 3.5, width: 256, height: 128, levels }),
    levels,
  )
  for (let r = 0; r < 128; r++)
    for (const x of [123, 128]) {
      expect(alpha[r * 256 + x], `pixel ${String(x)}, row ${String(r)}`).toBe(0)
    }
  // each level's line elsewhere, away from the hole
  for (const level of levels) {
    let hits = 0
    for (let r = 0; r < 128; r++)
      for (let x = 0; x < 256; x++) {
        if (x > 118 && x < 133) continue
        const v = linear([(x + 0.5) / 2, (127 - r + 0.5) / 2, 3.5])
        if ((alpha[r * 256 + x] ?? 0) > 128 && Math.abs(v - level) < 0.5) hits++
      }
    expect(hits, `level ${String(level)}`).toBeGreaterThan(20)
  }
})

type Rgb = [number, number, number]

/**
 * The voxels' mask of the harness's grid (its tags `pattern`, its `domain` where given) uploaded
 * at level 0 (bricks 0 and 1 along x) and the values with them; with `coarse`, the mask's brick 1
 * at level 1 only (level 1's one brick); with `coarse` `'all'`, the whole mask at level 1 only.
 */
async function tagged(
  page: Page,
  pattern: TagsPattern = 'blocks',
  coarse: boolean | 'all' = false,
  domain?: DomainPattern,
): Promise<void> {
  await open(page)
  for (const x of [0, 1]) {
    const b: Vec3 = [x, 0, 0]
    await page.evaluate((b) => window.slice.upload(0, b), b)
    if (coarse === false || (coarse === true && x === 0)) {
      await page.evaluate(
        ({ b, pattern, domain }) => window.slice.uploadMask(0, b, pattern, domain),
        { b, pattern, domain },
      )
    }
  }
  if (coarse !== false) {
    await page.evaluate(
      ({ pattern, domain }) => window.slice.uploadMask(1, [0, 0, 0], pattern, domain),
      { pattern, domain },
    )
  }
}

/** The plane z = 3.5 um drawn `width` x `height` px about its centre at `px` per um. */
async function drawn(
  page: Page,
  view: {
    width: number
    height: number
    px: number
    tags?: { shown: number; colours: Rgb[]; dpr?: number; outside?: number; inside?: number }
    tagsOnly?: boolean
    panPx?: number
  },
): Promise<number[]> {
  return page.evaluate(
    (view) =>
      window.slice.colours({
        axis: 2,
        positionUm: 3.5,
        width: view.width,
        height: view.height,
        range: [0, 200],
        log: false,
        colormap: 'grey',
        pxPerUm: view.px,
        ...(view.tags ? { tags: view.tags } : {}),
        ...(view.tagsOnly ? { tagsOnly: true } : {}),
        ...(view.panPx !== undefined ? { panPx: view.panPx } : {}),
      }),
    view,
  )
}

/** The halo's colour of a tag outline, sRGB bytes (style.ts `TAG_HALO`). */
const HALO_RGB = TAG_HALO.colour.slice(0, 3).map((c) => Math.round(255 * c)) as Rgb

test('a_tag_is_outlined_where_its_bit_changes', async ({ page }) => {
  // a block of bit 0 (x 40 to 56 um, y 20 to 36 um, every z) in a tags image on the grid, the
  // plane z = 3.5 um at 4 px per um about its centre (x 32 to 96 um, y 16 to 48 um, y downwards):
  // the mesh's outline (style.ts `tagStyles`) on the block's border, centred on it: its line 2 px
  // wide in the tag's colour over a halo 4 px wide; every pixel past the halo the value's colour,
  // as without the tags
  await tagged(page)
  const [W, H, PX] = [256, 128, 4]
  const portal: Rgb = [255, 110, 110]
  const plain = await drawn(page, { width: W, height: H, px: PX })
  const outlined = await drawn(page, {
    width: W,
    height: H,
    px: PX,
    tags: { shown: 1, colours: [portal, [110, 198, 255]] },
  })
  /** Pixel (`c`, `j`) of `rgba` (row 0 the top, as on the screen). */
  const at = (rgba: number[], c: number, j: number) => {
    const i = 4 * ((H - 1 - j) * W + c)
    return [rgba[i] ?? 0, rgba[i + 1] ?? 0, rgba[i + 2] ?? 0]
  }
  // the pixel's centre in um, and its distance (px) from the block's border along x and y
  const um = (c: number, j: number) => [64 + (c + 0.5 - W / 2) / PX, 32 + (j + 0.5 - H / 2) / PX]
  let lined = 0
  let haloed = 0
  for (let j = 0; j < H; j++)
    for (let c = 0; c < W; c++) {
      const [x = 0, y = 0] = um(c, j)
      const dx = Math.min(Math.abs(x - 40), Math.abs(x - 56)) * PX
      const dy = Math.min(Math.abs(y - 20), Math.abs(y - 36)) * PX
      // along a side, 3 px or more from the block's corners: the line's or the halo's
      const alongY = y > 20.75 && y < 35.25
      const alongX = x > 40.75 && x < 55.25
      const d = Math.min(alongY ? dx : Infinity, alongX ? dy : Infinity)
      const where = `pixel ${String(c)}, ${String(j)}`
      const far = Math.min(Math.hypot(Math.min(dx, 99), Math.min(dy, 99)), dx, dy)
      if (d === 0.5) {
        expect(at(outlined, c, j), where).toEqual(portal)
        lined++
      } else if (d === 1.5) {
        expect(at(outlined, c, j), where).toEqual(HALO_RGB)
        haloed++
      } else if (Math.min(dx, dy) > 2.5 && far > 2.5) {
        expect(at(outlined, c, j), where).toEqual(at(plain, c, j))
      }
    }
  // two pixels across each side (a border on a pixel's edge), on 58 rows or columns, and the
  // halo's two beside them
  expect(lined).toBe(4 * 2 * 58)
  expect(haloed).toBe(4 * 2 * 58)
  // the inside the value's colour: grey over 0 to 200 at (48, 28) um
  const inside = at(outlined, 4 * (48 - 32), 4 * (28 - 16))
  expect(inside).toEqual(at(plain, 4 * (48 - 32), 4 * (28 - 16)))
  // a tag not shown, or shown and carried by no voxel: no outline
  for (const shown of [0, 2]) {
    const tags = { shown, colours: [portal, [110, 198, 255]] as Rgb[] }
    expect(await drawn(page, { width: W, height: H, px: PX, tags })).toEqual(plain)
  }
  // a block on the grid's side (x 0 to 8 um, y 40 to 56 um) at 4.302734375 px per um, 600 px
  // wide about the plane's centre: the grid's side x = 0 at 24.625 px, the first pixel drawn 25;
  // the outline lies wholly inside the grid there, its halo from the side on (none of it past the
  // plane), its line 2 px inside
  const px = 4.302734375
  const side = await drawn(page, {
    width: 600,
    height: 256,
    px,
    tags: { shown: 1, colours: [portal] },
    tagsOnly: true,
  })
  // pixel (`c`, `j`), row j from the top: y = 32 + (j + 0.5 - 128) / px um
  const rgba = (c: number, j: number) => {
    const i = 4 * ((256 - 1 - j) * 600 + c)
    return [side[i] ?? 0, side[i + 1] ?? 0, side[i + 2] ?? 0, side[i + 3] ?? 0]
  }
  for (let j = 182; j < 218; j++) {
    const row = `row ${String(j)}`
    expect(rgba(24, j)[3], row).toBe(0)
    // the halo's first pixel whole; the line's middle on 26.625 px
    expect(rgba(25, j)[3], row).toBe(255)
    expect(rgba(26, j).slice(0, 3), row).toEqual(portal)
    const ink = [25, 26, 27, 28, 29].reduce((sum, c) => sum + (rgba(c, j)[3] ?? 0) / 255, 0)
    expect(ink, row).toBeCloseTo(TAG_HALO.width - 0.375, 1)
  }
})

test('a_tag_outline_keeps_the_mesh_s_width_and_halo_at_any_phase', async ({ page }) => {
  // the block's outline alone over a clear picture at 4.302734375 px per um (its borders at every
  // phase of the pixels), panned by quarters of a px, at 1 and 2 device px per CSS px: across
  // each side of the block, the line's ink adds up to its width (style.ts `TAG_LINE_WIDTH`) and
  // the halo's to its (`TAG_HALO`), in device px, centred on the border
  await tagged(page)
  const red: Rgb = [255, 0, 0]
  const [W, H, PX] = [300, 160, 4.302734375]
  const h = TAG_HALO.colour[0]
  for (const dpr of [1, 2])
    for (const panPx of [0, 0.25, 0.5, 0.75]) {
      const rgba = await drawn(page, {
        width: W,
        height: H,
        px: PX,
        tags: { shown: 1, colours: [red], dpr },
        tagsOnly: true,
        panPx,
      })
      // (alpha, the line's share) of pixel (c, j), row j from the top: as blended over clear,
      // red = line + h (alpha - line)
      const ink = (c: number, j: number) => {
        const i = 4 * ((H - 1 - j) * W + c)
        const a = (rgba[i + 3] ?? 0) / 255
        return [a, ((rgba[i] ?? 0) / 255 - h * a) / (1 - h)] as const
      }
      // the screen's x of x um and y of y um
      const sx = (x: number) => W / 2 + (x - 64) * PX + panPx
      const sy = (y: number) => H / 2 + (y - 32) * PX
      const sides: { at: number; across: (k: number) => readonly [number, number] }[] = [
        ...[40, 56].map((x) => ({ at: sx(x), across: (k: number) => ink(k, Math.floor(sy(28))) })),
        ...[20, 36].map((y) => ({ at: sy(y), across: (k: number) => ink(Math.floor(sx(48)), k) })),
      ]
      for (const { at, across } of sides) {
        const where = `dpr ${String(dpr)}, pan ${String(panPx)} px, side at ${at.toFixed(3)} px`
        let [line, halo, moment] = [0, 0, 0]
        for (let k = Math.floor(at) - 12; k <= Math.floor(at) + 12; k++) {
          const [a, l] = across(k)
          line += l
          halo += a
          moment += a * (k + 0.5)
        }
        expect(line, `${where}: the line`).toBeCloseTo(TAG_LINE_WIDTH * dpr, 1)
        expect(halo, `${where}: the halo`).toBeCloseTo(TAG_HALO.width * dpr, 1)
        expect(Math.abs(moment / halo - at), `${where}: centred`).toBeLessThan(0.1)
      }
    }
})

test('a_tag_neighbour_held_coarser_is_compared_at_its_level', async ({ page }) => {
  // tags at x = 62 and x = 65 um, either side of the bricks' border x = 64 um; brick 1 of the
  // tags at level 1 only (its level 0 not loaded): level 1's voxels of 62 to 64 and of 64 to 66
  // um both carry the tag, so the border x = 64 um is no border of it at level 1. Fine voxel 63
  // (no tag) beside the coarse voxel of 64 to 66 (the tag) is no change of it either: no outline
  // there; the fine borders x = 62 and 63 um of brick 0 have theirs
  await tagged(page, 'seam', true)
  const [W, H, PX] = [128, 64, 8]
  const rgba = await drawn(page, {
    width: W,
    height: H,
    px: PX,
    tags: { shown: 1, colours: [[255, 0, 0]] },
    tagsOnly: true,
  })
  // the row through y = 28 um (row j from the top: y = 32 + (j + 0.5 - 32) / 8 um), its columns
  // x = 64 + (c + 0.5 - 64) / 8 um
  const j = Math.floor(H / 2 + (28 - 32) * PX)
  const alpha = (c: number) => rgba[4 * ((H - 1 - j) * W + c) + 3] ?? 0
  for (let c = 59; c <= 68; c++) expect(alpha(c), `column ${String(c)}, x = 64 um`).toBe(0)
  expect(alpha(48), 'the border x = 62 um').toBeGreaterThan(200)
  expect(alpha(55), 'the border x = 63 um').toBeGreaterThan(200)
})

test('a_boundary_tag_is_outlined_once_where_the_field_ends', async ({ page }) => {
  // the store's domain ends at x = 60 um (the voxels the field covers: none before it), whatever
  // the image drawn (here one with a value everywhere, as a pressure), and the layer of voxels of x
  // 60 to 61 um, y 24 to 40 um, carries the tag (an outer cut): as a boundary of the field, it is
  // outlined once, on the border x = 60 um where the domain ends, not on its side towards the
  // field (x = 61 um) nor across its ends (y = 24 and 40 um); as a region, on its whole border
  await tagged(page, 'skin', false, 'cut')
  const [W, H, PX] = [256, 192, 8]
  // the outer cut's voxels lie inside the domain
  const draw = (inside: number) =>
    drawn(page, {
      width: W,
      height: H,
      px: PX,
      tags: { shown: 1, colours: [[255, 0, 0]], inside },
      tagsOnly: true,
    })
  // pixel (c, j)'s alpha, row j from the top: x = 64 + (c + 0.5 - 128) / 8, y = 32 + (j + 0.5 -
  // 96) / 8 um
  const alpha = (rgba: number[], c: number, j: number) => rgba[4 * ((H - 1 - j) * W + c) + 3] ?? 0
  const col = (x: number) => Math.round(W / 2 + (x - 64) * PX)
  const row = (y: number) => Math.round(H / 2 + (y - 32) * PX)
  const near = (rgba: number[], c: number, j: number, along: 'x' | 'y') =>
    Math.max(...[-1, 0].map((k) => (along === 'x' ? alpha(rgba, c + k, j) : alpha(rgba, c, j + k))))
  const ink = (from: number, to: number, at: (k: number) => number) =>
    Array.from({ length: to - from + 1 }, (_, k) => at(from + k)).reduce((a, b) => a + b, 0)
  const boundary = await draw(1)
  const middle = row(32)
  expect(near(boundary, col(60), middle, 'x'), 'x = 60 um, where the field ends').toBe(255)
  const inner = ink(col(61) - 3, col(61) + 3, (c) => alpha(boundary, c, middle))
  expect(inner, 'x = 61 um, towards the field').toBe(0)
  const ends = [24, 40].map((y) =>
    ink(row(y) - 3, row(y) + 3, (j) => alpha(boundary, col(60.5), j)),
  )
  expect(ends, 'y = 24 and 40 um, its ends').toEqual([0, 0])
  const region = await draw(0)
  expect(near(region, col(60), middle, 'x')).toBe(255)
  expect(near(region, col(61), middle, 'x'), 'x = 61 um, as a region').toBe(255)
  for (const y of [24, 40])
    expect(near(region, col(60.5), row(y), 'y'), `y = ${String(y)}`).toBe(255)
})

test('a_wall_is_outlined_where_it_meets_the_field', async ({ page }) => {
  // a vein: the block x 40 to 56 um, y 20 to 36 um carries the tag and lies outside the domain,
  // the tissue (the domain) from x = 44 um on around it, nothing before (the vein reaches past the
  // tissue): as a boundary, it is outlined where it meets the tissue (its side x = 56 um, its
  // sides y = 20 and 36 um from x = 44 um on), not past the tissue (its side x = 40 um, its sides
  // y = 20 and 36 um before x = 44 um); as a region, on its whole border
  await tagged(page, 'blocks', false, 'vein')
  const [W, H, PX] = [256, 192, 4]
  // a vein's voxels lie outside the domain
  const draw = (outside: number) =>
    drawn(page, {
      width: W,
      height: H,
      px: PX,
      tags: { shown: 1, colours: [[255, 0, 0]], outside },
      tagsOnly: true,
    })
  const alpha = (rgba: number[], c: number, j: number) => rgba[4 * ((H - 1 - j) * W + c) + 3] ?? 0
  const col = (x: number) => Math.round(W / 2 + (x - 64) * PX)
  const row = (y: number) => Math.round(H / 2 + (y - 32) * PX)
  const across = (rgba: number[], c: number, j: number, along: 'x' | 'y') =>
    Math.max(...[-1, 0].map((k) => (along === 'x' ? alpha(rgba, c + k, j) : alpha(rgba, c, j + k))))
  const quiet = (rgba: number[], c: number, j: number, along: 'x' | 'y') =>
    [-4, -3, -2, -1, 0, 1, 2, 3]
      .map((k) => (along === 'x' ? alpha(rgba, c + k, j) : alpha(rgba, c, j + k)))
      .reduce((a, b) => a + b, 0)
  const wall = await draw(1)
  expect(across(wall, col(56), row(28), 'x'), 'x = 56 um, towards the tissue').toBe(255)
  expect(quiet(wall, col(40), row(28), 'x'), 'x = 40 um, past the tissue').toBe(0)
  for (const y of [20, 36]) {
    expect(across(wall, col(50), row(y), 'y'), `y = ${String(y)} um at x = 50`).toBe(255)
    expect(quiet(wall, col(41), row(y), 'y'), `y = ${String(y)} um at x = 41`).toBe(0)
  }
  const region = await draw(0)
  expect(across(region, col(40), row(28), 'x'), 'x = 40 um, as a region').toBe(255)
  expect(across(region, col(41), row(20), 'y'), 'y = 20 um at x = 41, as a region').toBe(255)
})

/** The colour (RGB) and alpha of pixel (`c`, `j`) of `rgba` drawn `w` px wide, `h` high, row j from the top. */
function pixelOf(rgba: number[], w: number, h: number, c: number, j: number): [Rgb, number] {
  const i = 4 * ((h - 1 - j) * w + c)
  return [[rgba[i] ?? 0, rgba[i + 1] ?? 0, rgba[i + 2] ?? 0], rgba[i + 3] ?? 0]
}

/** The colour of the most opaque of the pixels `pixels` (the core of a line across them). */
function coreOf(rgba: number[], w: number, h: number, pixels: [number, number][]): Rgb {
  const seen = pixels.map(([c, j]) => pixelOf(rgba, w, h, c, j))
  return seen.reduce((best, p) => (p[1] > best[1] ? p : best))[0]
}

const VEIN: Rgb = [255, 0, 0]
const CUT: Rgb = [0, 0, 255]

test('a_wall_takes_its_vein_s_colour_where_it_meets_the_outer_cut', async ({ page }) => {
  // a vein (bit 0, its voxels outside the domain) on x 44 to 56 um, y 21 to 36 um, beside the
  // outer cut (bit 1, its voxels inside it) on x 44 to 45 um, the domain's layer beside nothing
  // (x < 44 um): where the cut's voxel (44, 20) meets the vein's (44, 21) the domain ends, both
  // carry a boundary tag, and the border is the vein's wall (the outer voxel's tag first), as the
  // finite elements tag that facet; where the cut meets nothing (x = 44 um, y = 12 um) it is the
  // cut; where the vein meets the tissue (x = 56 um), the wall
  await tagged(page, 'junction', false, 'junction')
  const [W, H, PX] = [512, 384, 8]
  const rgba = await drawn(page, {
    width: W,
    height: H,
    px: PX,
    tags: { shown: 3, colours: [VEIN, CUT], outside: 1, inside: 2 },
    tagsOnly: true,
  })
  const col = (x: number) => Math.floor(W / 2 + (x - 64) * PX)
  const row = (y: number) => Math.floor(H / 2 + (y - 32) * PX)
  const across = (c: number, j: number, along: 'x' | 'y'): [number, number][] =>
    [-1, 0].map((k) => (along === 'x' ? [c + k, j] : [c, j + k]))
  expect(coreOf(rgba, W, H, across(col(44.5), row(21), 'y')), 'the cut meets the vein').toEqual(
    VEIN,
  )
  expect(coreOf(rgba, W, H, across(col(44), row(12), 'x')), 'the cut meets nothing').toEqual(CUT)
  expect(coreOf(rgba, W, H, across(col(56), row(28), 'x')), 'the vein meets the tissue').toEqual(
    VEIN,
  )
})

test('a_coarse_voxel_takes_a_boundary_tag_from_its_own_side', async ({ page }) => {
  // the vein and the outer cut of the test before, the mask held at level 1 only (voxels of 2 um):
  // the coarse voxel x 44 to 46 um, y 20 to 22 um holds the cut's voxel (44, 20), tissue and the
  // vein's voxels (44, 21) and (45, 21), so it is inside the domain (the OR) and carries both
  // bits; beside the empty coarse voxel x 42 to 44 um, the border x = 44 um is the cut's (its tag
  // inside the domain), not the vein's, whose wall lies elsewhere. The coarse voxel below it, all
  // vein, meets it on y = 22 um with the vein's wall: a boundary drawn from a coarse level
  await tagged(page, 'junction', 'all', 'junction')
  const [W, H, PX] = [512, 384, 8]
  const rgba = await drawn(page, {
    width: W,
    height: H,
    px: PX,
    tags: { shown: 3, colours: [VEIN, CUT], outside: 1, inside: 2 },
    tagsOnly: true,
  })
  const col = (x: number) => Math.floor(W / 2 + (x - 64) * PX)
  const row = (y: number) => Math.floor(H / 2 + (y - 32) * PX)
  const across = (c: number, j: number, along: 'x' | 'y'): [number, number][] =>
    [-1, 0].map((k) => (along === 'x' ? [c + k, j] : [c, j + k]))
  expect(coreOf(rgba, W, H, across(col(44), row(21), 'x')), 'x = 44 um at y = 21 um').toEqual(CUT)
  expect(coreOf(rgba, W, H, across(col(50), row(22), 'y')), 'y = 22 um at x = 50 um').toEqual(VEIN)
})

test('a_tag_on_the_grid_s_far_side_keeps_its_line_where_the_side_s_brick_is_coarser', async ({
  page,
}) => {
  // a grid of 129 voxels along x (its level 1 of 65): a tag on its last 9 voxels along x, y 20 to
  // 36 um, its level 0 held but for brick 2 (x 128 um alone), held at level 1. A fragment of brick
  // 1 near the side x = 129 um draws from level 0, its side's voxel 128 from level 1: the voxel
  // past the side stays outside there (its index halved would be the side's own coarse voxel), so
  // the line along the side is whole, at 1.5 px per voxel as at any zoom
  await open(page, 'linear', [129, 64, 8])
  for (const x of [0, 1]) {
    const b: Vec3 = [x, 0, 0]
    await page.evaluate((b) => window.slice.uploadMask(0, b, 'far'), b)
    await page.evaluate((b) => window.slice.uploadMask(1, b, 'far'), b)
  }
  const [W, H, PX] = [256, 128, 1.5]
  const rgba = await drawn(page, {
    width: W,
    height: H,
    px: PX,
    tags: { shown: 1, colours: [VEIN] },
    tagsOnly: true,
  })
  // the side x = 129 um on the screen, about the plane's centre (64.5, 32) um
  const side = W / 2 + (129 - 64.5) * PX
  for (const y of [24, 28, 32]) {
    const j = Math.floor(H / 2 + (y - 32) * PX)
    let ink = 0
    for (let c = Math.floor(side) - 6; c < Math.ceil(side); c++)
      ink += pixelOf(rgba, W, H, c, j)[1] / 255
    expect(ink, `the halo's ink across the side at y = ${String(y)} um`).toBeGreaterThan(
      TAG_HALO.width - 1,
    )
  }
})

test('a_side_line_ends_round_past_its_end_at_coarse_zoom', async ({ page }) => {
  // a boundary tag inside the domain (as the outer cut) on the grid's side x = 0, y 40 to 56 um,
  // every voxel in the domain: its line along the side at 1.5 px per voxel ends round past y = 56
  // um, the halo's half on (the side's voxels within the window's reach looked at), and nothing
  // past the halo
  await tagged(page, 'edge', false, 'all')
  const [W, H, PX] = [256, 128, 1.5]
  const rgba = await drawn(page, {
    width: W,
    height: H,
    px: PX,
    tags: { shown: 1, colours: [CUT], inside: 1 },
    tagsOnly: true,
  })
  const side = Math.round(W / 2 + (0 - 64) * PX)
  const end = H / 2 + (56 - 32) * PX
  const alpha = (c: number, j: number) => pixelOf(rgba, W, H, c, j)[1]
  // the line's middle, half its halo inside the side
  const c = side + 2
  expect(alpha(c, Math.floor(end) - 3), 'before its end').toBe(255)
  expect(alpha(c, Math.floor(end) + 1), 'just past its end: the cap').toBeGreaterThan(0)
  expect(alpha(c, Math.floor(end) + 5), 'past the cap').toBe(0)
})

// A flat store, as the voxel engine writes for a 2D lobule (scripts/fixture-voxel.ts, flatFixture:
// 100 x 80 x 1 voxels of 10 um), opened in the viewer's page over HTTP.
test.describe('a flat store', () => {
  let dir: string
  let server: Served
  test.beforeAll(async () => {
    dir = await mkdtemp(join(tmpdir(), 'voxstrata-voxel-flat-'))
    await fixtureVoxel(join(dir, 'flat.zarr'), flatFixture())
    server = await serve(dir)
  })
  test.afterAll(async () => {
    await server.close()
    await rm(dir, { recursive: true, force: true })
  })

  test('a_flat_store_opens_in_the_slice_view', async ({ page }) => {
    await page.goto(
      `/voxel.html?${new URLSearchParams({ store: `${server.url}flat.zarr` }).toString()}`,
    )
    await page.waitForFunction(() => window.voxelViewer?.ready === true, null, { timeout: 30_000 })
    await page.waitForFunction(
      () => {
        const s = window.voxelViewer?.stats()
        return s?.loading === 0 && s.resident > 0 && s.frames > 0
      },
      null,
      { timeout: 30_000 },
    )
    // a slice across z, its one plane through the voxels' centres; no note of what it cannot draw
    const state = await page.evaluate(() => window.voxelViewer?.state())
    expect(state?.panels.map((p) => [p.image, p.view, p.axis])).toEqual([['S', 'slice', 2]])
    expect(state?.slice[2]).toBe(5)
    const viewer = page.locator('voxstrata-voxel-viewer')
    await expect(viewer.locator('input[aria-label="plane position"]')).toBeDisabled()
    await expect(viewer.locator('.panel-note')).not.toContainText('layer')
    // the slice's values at voxel centres are the stored ones, at level 0
    const time = state?.time ?? 0
    // voxels of tissue, away from the veins
    for (const [x, y] of [
      [35, 40],
      [30, 25],
      [70, 60],
    ] as const) {
      const got = await page.evaluate((p) => window.voxelViewer?.probeAt(0, p), [
        10 * x + 5,
        10 * y + 5,
        5,
      ] as [number, number, number])
      // within the rounding of the probe's position (the value grows by 0.5 per voxel along x)
      expect(got?.level).toBe(0)
      expect(got?.value).toBeCloseTo(flatValue(0, time, x, y), 4)
    }
    // drawn: a grey slice over the values' range, each pixel at a voxel's centre its value's grey
    const [lo, hi] = [20, 80]
    await page.evaluate(
      (r) => {
        window.voxelViewer?.setPanel(0, { colormap: 'grey', range: { range: r, log: false } })
      },
      [lo, hi] as [number, number],
    )
    await page.waitForFunction(() => window.voxelViewer?.drawnLog(0) === false)
    await page.waitForTimeout(300)
    const png = PNG.sync.read(await viewer.locator('canvas').first().screenshot())
    for (const [x, y] of [
      [35, 45],
      [40, 30],
      [65, 50],
    ] as const) {
      const at = await page.evaluate((p) => window.voxelViewer?.screenOf(0, p), [
        10 * x + 5,
        10 * y + 5,
        5,
      ] as [number, number, number])
      if (!at) throw new Error('the voxel is not on the canvas')
      const i = (Math.floor(at[1]) * png.width + Math.floor(at[0])) * 4
      const grey = (255 * (flatValue(0, time, x, y) - lo)) / (hi - lo)
      expect(Math.abs((png.data[i] ?? 0) - grey), `voxel ${String(x)}, ${String(y)}`).toBeLessThan(
        2,
      )
      expect(png.data[i + 3]).toBe(255)
    }
    // the volume and the iso-surfaces say why they draw nothing
    for (const [view, says] of [
      ['volume', 'the volume view needs more than one layer'],
      ['iso', 'iso-surfaces need more than one layer'],
    ] as const) {
      await page.evaluate((v) => window.voxelViewer?.setPanel(0, { view: v }), view)
      await expect(viewer.locator('.panel-note')).toHaveText(
        `${says}, and this store is one voxel thick along z: the slice view shows it`,
      )
    }
    // a slice across x or y, one line of voxels: not drawn, said
    await page.evaluate(() => window.voxelViewer?.setPanel(0, { view: 'slice', axis: 0 }))
    await expect(viewer.locator('.panel-note')).toHaveText(
      'this store is one voxel thick along z: the slice across z shows it, not one across x',
    )
  })
})
