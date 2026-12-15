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
import { EDGE_STYLE } from '../src/gpu/style'
import { fixtureVoxel, flatFixture, flatValue } from '../scripts/fixture-voxel'
import { serve, type Served } from '../scripts/serve'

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

async function open(page: Page, field: 'linear' | 'decades' | 'holed' = 'linear'): Promise<void> {
  await page.goto('/e2e/harness/voxel-slice.html')
  await page.waitForFunction(() => 'slice' in window)
  await page.evaluate((f) => window.slice.init(f), field)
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

test('a_tag_is_outlined_where_its_bit_changes', async ({ page }) => {
  // a block of bit 0 (x 40 to 56 um, y 20 to 36 um, every z) in a tags image on the grid, the
  // plane z = 3.5 um at 4 px per um about its centre (x 32 to 96 um, y 16 to 48 um, y downwards):
  // a line 1.5 px wide on the block's border in the tag's colour (its pixels within 0.75 px of
  // it), every other pixel the value's colour, as without the tags
  await open(page)
  for (const x of [0, 1]) {
    await page.evaluate((b) => window.slice.upload(0, b), [x, 0, 0] as [number, number, number])
    await page.evaluate((b) => window.slice.uploadTags(0, b), [x, 0, 0] as [number, number, number])
  }
  const [W, H, PX] = [256, 128, 4]
  const portal: [number, number, number] = [255, 110, 110]
  const draw = (tags?: { shown: number; colours: [number, number, number][] }) =>
    page.evaluate(
      (view) =>
        window.slice.colours({
          axis: 2,
          positionUm: 3.5,
          width: view.W,
          height: view.H,
          range: [0, 200],
          log: false,
          colormap: 'grey',
          pxPerUm: view.PX,
          ...(view.tags ? { tags: view.tags } : {}),
        }),
      { W, H, PX, tags },
    )
  const plain = await draw()
  const outlined = await draw({ shown: 1, colours: [portal, [110, 198, 255]] })
  /** Pixel (`c`, `j`) of `rgba` (row 0 the top, as on the screen). */
  const at = (rgba: number[], c: number, j: number) => {
    const i = 4 * ((H - 1 - j) * W + c)
    return [rgba[i] ?? 0, rgba[i + 1] ?? 0, rgba[i + 2] ?? 0]
  }
  // the pixel's centre in um, and its distance (px) from the block's border along x and y
  const um = (c: number, j: number) => [64 + (c + 0.5 - W / 2) / PX, 32 + (j + 0.5 - H / 2) / PX]
  let lined = 0
  for (let j = 0; j < H; j++)
    for (let c = 0; c < W; c++) {
      const [x = 0, y = 0] = um(c, j)
      const dx = Math.min(Math.abs(x - 40), Math.abs(x - 56)) * PX
      const dy = Math.min(Math.abs(y - 20), Math.abs(y - 36)) * PX
      const alongY = y > 20.5 && y < 35.5
      const alongX = x > 40.5 && x < 55.5
      const where = `pixel ${String(c)}, ${String(j)}`
      if ((dx < 0.75 && alongY) || (dy < 0.75 && alongX)) {
        expect(at(outlined, c, j), where).toEqual(portal)
        lined++
      } else if (Math.min(dx, dy) > 1.5 || (!alongY && dy > 1.5) || (!alongX && dx > 1.5)) {
        expect(at(outlined, c, j), where).toEqual(at(plain, c, j))
      }
    }
  // two pixels across each side (a border on a pixel's edge): 2 x (60 + 60) + 2 x (60 + 60)
  expect(lined).toBe(480)
  // the inside the value's colour: grey over 0 to 200 at (48, 28) um
  const inside = at(outlined, 4 * (48 - 32), 4 * (28 - 16))
  expect(inside).toEqual(at(plain, 4 * (48 - 32), 4 * (28 - 16)))
  expect(inside).not.toEqual(portal)
  // a tag not shown, or shown and carried by no voxel: no outline
  expect(await draw({ shown: 0, colours: [portal, [110, 198, 255]] })).toEqual(plain)
  expect(await draw({ shown: 2, colours: [portal, [110, 198, 255]] })).toEqual(plain)
  // a block on the grid's side (x 0 to 8 um, y 40 to 56 um) at 4.302734375 px per um, 600 px
  // wide about the plane's centre: the grid's side x = 0 at 24.625 px, the first pixel drawn 25,
  // its centre 0.875 px inside, further than half the line from the border: the line lies inside
  // the grid there, its width on the block's first pixels (none of it past the plane)
  const px = 4.302734375
  const side = await page.evaluate(
    ({ c, px }) =>
      window.slice.colours({
        axis: 2,
        positionUm: 3.5,
        width: 600,
        height: 256,
        range: [0, 200],
        log: false,
        colormap: 'grey',
        pxPerUm: px,
        tags: { shown: 1, colours: [c] },
      }),
    { c: portal, px },
  )
  // pixel (`c`, `j`), row j from the top: y = 32 + (j + 0.5 - 128) / px um
  const rgba = (c: number, j: number) => {
    const i = 4 * ((256 - 1 - j) * 600 + c)
    return [side[i] ?? 0, side[i + 1] ?? 0, side[i + 2] ?? 0, side[i + 3] ?? 0]
  }
  for (let j = 168; j < 226; j++) {
    expect(rgba(24, j)[3], `row ${String(j)}`).toBe(0)
    expect(rgba(25, j), `row ${String(j)}`).toEqual([...portal, 255])
    expect(rgba(26, j).slice(0, 3), `row ${String(j)}`).not.toEqual(portal)
  }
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
    for (const [x, y] of [
      [50, 40],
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
      [50, 40],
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
