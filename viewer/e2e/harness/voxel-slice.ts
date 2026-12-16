// The page of the slices' end-to-end test (e2e/voxel-slice.spec.ts): an atlas with one page table
// on a grid of 128 x 64 x 8 voxels of 1 um (or of other dims; two levels), bricks filled from a
// field of the position, and a slice pass (voxel/gpu/slice-pass.ts) drawing a plane face on into
// an offscreen target, as the viewer draws it (the FEM viewer's picture: y downwards across z, z
// upwards across x and y; the whole plane, or a part of it zoomed in, with the voxels' edges or
// without, and the outlines of the tags of a second table on the same grid, a voxels' mask's: the
// tags' bits and the domain, meta.ts `MASK_IMAGE`), read back.
import { acquireDevice } from '../../src/gpu/device'
import type { ColormapName } from '../../src/gpu/colormap'
import { Atlas, PageTable } from '../../voxel/gpu/atlas'
import { put } from './atlas-put'
import { SlicePass } from '../../voxel/gpu/slice-pass'
import { orthoForCamera, planeAxes } from '../../voxel/gpu/plane'
import { MASK_DOMAIN } from '../../voxel/store/meta'
import { toPicture } from '../../src/slice/plane'

type Vec3 = [number, number, number]
let DIMS: Vec3 = [128, 64, 8]

/** The tags of the harness's grid (`SliceHarness.uploadMask`). */
export type TagsPattern = 'blocks' | 'seam' | 'skin' | 'junction' | 'far' | 'edge'
/** The domain of the harness's grid (`SliceHarness.uploadMask`). */
export type DomainPattern = 'cut' | 'vein' | 'junction' | 'all'

export interface SliceHarness {
  /** The grid of `dims` voxels (default 128 x 64 x 8), its level 1 half as many (rounded up). */
  init(field: 'linear' | 'decades' | 'holed', dims?: Vec3): Promise<void>
  upload(level: number, brick: Vec3, absent?: boolean): Promise<boolean>
  /**
   * The voxels' mask's brick of `level`, its bits as the engine streams them (float32): the tags'
   * bits of `pattern` and, with `domain`, `MASK_DOMAIN` where a voxel lies in the domain; a coarse
   * voxel the OR of its block. Tags, of level 0's voxels, every z: `blocks`, bit 0 on x 40 to 55,
   * y 20 to 35, and on x 0 to 7, y 40 to 55, on the grid's side; `seam`, bit 0 on x 62 and x 65,
   * y 20 to 35, either side of the border x = 64 of the bricks along x; `skin`, bit 0 on x 60, y
   * 24 to 39, the layer beside the field's end at x = 60 um (the domain `cut`); `junction`, a vein
   * (bit 0) on x 44 to 55, y 21 to 35, and the outer cut (bit 1) on x 44 beside it, the domain's
   * layer beside nothing (the domain `junction`); `far`, bit 0 on the last 9 voxels along x, y 20
   * to 35, on the grid's far side; `edge`, bit 0 on x 0, y 40 to 55, on the grid's side. Domain:
   * `cut`, x 60 on; `vein`, x 44 on but the block x 40 to 55, y 20 to 35 (a vein reaching past
   * the tissue); `junction`, x 44 on but the vein of `junction`; `all`, every voxel.
   */
  uploadMask(
    level: number,
    brick: Vec3,
    pattern?: TagsPattern,
    domain?: DomainPattern,
  ): Promise<boolean>
  /**
   * The plane drawn in value mode: per pixel its value and level, row 0 at the picture's bottom
   * (the plane's high y across z, its low z across x and y).
   */
  values(view: {
    axis: 0 | 1 | 2
    positionUm: number
    width: number
    height: number
    finest: number
  }): Promise<{ values: number[]; levels: number[] }>
  /**
   * The plane drawn in colour mode: RGBA bytes per pixel (row 0 at the picture's bottom); the
   * whole plane, or at `pxPerUm` its part around the plane's centre; with the voxels' edges where
   * `edges`.
   */
  colours(view: {
    axis: 0 | 1 | 2
    positionUm: number
    width: number
    height: number
    range: [number, number]
    log: boolean
    colormap: ColormapName
    pxPerUm?: number
    edges?: boolean
    /**
     * The outlines of the tags of `shown` (a bit per tag), in their colours (sRGB bytes), at `dpr`
     * device px per CSS px (default 1).
     */
    tags?: {
      shown: number
      colours: [number, number, number][]
      dpr?: number
      /**
       * The boundary tags (outlined where the field ends) whose voxels lie outside the domain (a
       * vein's wall) and inside it (the outer cut); the others are regions.
       */
      outside?: number
      inside?: number
    }
    /** Only the outlines, over a clear picture (none of the slice's colours). */
    tagsOnly?: boolean
    /** The camera moved this many px to the right of the plane's centre (a sub-pixel pan). */
    panPx?: number
  }): Promise<number[]>
  /**
   * Only the iso-lines of `levels` of the field, drawn over a clear picture: alpha per pixel (row 0
   * at the picture's bottom).
   */
  lines(view: {
    axis: 0 | 1 | 2
    positionUm: number
    width: number
    height: number
    levels: number[]
  }): Promise<number[]>
}

declare global {
  interface Window {
    slice: SliceHarness
  }
}

let device: GPUDevice | undefined
let atlas: Atlas | undefined
let table: PageTable | undefined
let maskTable: PageTable | undefined
let field: (p: Vec3) => number = () => 0

/** The tags' bits of each pattern at level 0's voxel (x, y). */
const TAGS: Record<TagsPattern, (x: number, y: number) => number> = {
  blocks: (x, y) =>
    (x >= 40 && x < 56 && y >= 20 && y < 36) || (x < 8 && y >= 40 && y < 56) ? 1 : 0,
  seam: (x, y) => ((x === 62 || x === 65) && y >= 20 && y < 36 ? 1 : 0),
  skin: (x, y) => (x === 60 && y >= 24 && y < 40 ? 1 : 0),
  junction: (x, y) => (junctionVein(x, y) ? 1 : x === 44 && !junctionVein(x, y) ? 2 : 0),
  far: (x, y) => (x >= DIMS[0] - 9 && y >= 20 && y < 36 ? 1 : 0),
  edge: (x, y) => (x === 0 && y >= 40 && y < 56 ? 1 : 0),
}

/** The vein of the pattern `junction`: x 44 to 55 um, y 21 to 35 um. */
function junctionVein(x: number, y: number): boolean {
  return x >= 44 && x < 56 && y >= 21 && y < 36
}

/** Whether level 0's voxel (x, y) lies in each domain. */
const DOMAINS: Record<DomainPattern, (x: number, y: number) => boolean> = {
  cut: (x) => x >= 60,
  vein: (x, y) => x >= 44 && !(x >= 40 && x < 56 && y >= 20 && y < 36),
  junction: (x, y) => x >= 44 && !junctionVein(x, y),
  all: () => true,
}

/** The level-1 dims of a grid of `dims`. */
const halved = (dims: Vec3): Vec3 => dims.map((d) => Math.ceil(d / 2)) as Vec3

const linear = (p: Vec3) => 1 + 0.5 * p[0] + 0.25 * p[1] + 0.125 * p[2]
const fields = {
  linear,
  decades: (p: Vec3) => 10 ** Math.floor(p[0] / 32),
  // the linear field with no value from x = 62 to 64 um (a lumen across the plane), at both levels
  holed: (p: Vec3) => (p[0] >= 62 && p[0] < 64 ? NaN : linear(p)),
}

/**
 * The view-projection of the plane normal to `axis` filling a target of `width` px across its u:
 * the whole plane, its picture as the viewer's; at `pxPerUm` (none: the whole plane's) about the
 * plane's centre.
 */
function wholePlane(
  axis: 0 | 1 | 2,
  width: number,
  height: number,
  pxPerUm?: number,
  panPx = 0,
): Float32Array {
  const [u, v] = planeAxes(axis)
  const px = pxPerUm ?? width / (DIMS[u] ?? 1)
  const centre = toPicture([(DIMS[u] ?? 0) / 2, (DIMS[v] ?? 0) / 2], axis)
  return orthoForCamera(axis, [centre[0] - panPx / px, centre[1]], px, width, height)
}

/** Draws into an offscreen texture of `format`, reads its rows back, the picture's bottom first. */
async function draw(
  format: GPUTextureFormat,
  width: number,
  height: number,
  bytesPerPixel: number,
  record: (pass: GPURenderPassEncoder) => void,
): Promise<ArrayBuffer> {
  if (!device) throw new Error('init first')
  const texture = device.createTexture({
    size: [width, height],
    format,
    usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC,
  })
  const bytesPerRow = Math.ceil((width * bytesPerPixel) / 256) * 256
  const read = device.createBuffer({
    size: bytesPerRow * height,
    usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ,
  })
  const encoder = device.createCommandEncoder()
  const pass = encoder.beginRenderPass({
    colorAttachments: [
      {
        view: texture.createView(),
        loadOp: 'clear',
        storeOp: 'store',
        clearValue: { r: -7, g: -2, b: 0, a: 0 },
      },
    ],
  })
  record(pass)
  pass.end()
  encoder.copyTextureToBuffer({ texture }, { buffer: read, bytesPerRow }, [width, height])
  device.queue.submit([encoder.finish()])
  await read.mapAsync(GPUMapMode.READ)
  const rows = new Uint8Array(read.getMappedRange())
  // the texture's row 0 is the top of the picture: flipped, its bottom first
  const out = new Uint8Array(width * height * bytesPerPixel)
  for (let r = 0; r < height; r++) {
    out.set(
      rows.subarray(r * bytesPerRow, r * bytesPerRow + width * bytesPerPixel),
      (height - 1 - r) * width * bytesPerPixel,
    )
  }
  read.unmap()
  read.destroy()
  texture.destroy()
  return out.buffer
}

window.slice = {
  async init(kind, dims = [128, 64, 8]) {
    device = await acquireDevice()
    atlas = await Atlas.create(device, 8 * 1024 ** 2)
    field = fields[kind]
    DIMS = dims
    const levels = [{ dims }, { dims: halved(dims) }]
    table = new PageTable(device, 'slice', levels, [0, 0, 0], 1)
    maskTable = new PageTable(device, 'mask', levels, [0, 0, 0], 1)
  },
  async uploadMask(level, brick, pattern = 'blocks', domain) {
    if (!atlas || !maskTable) throw new Error('init first')
    const l = maskTable.levels[level]
    if (!l) throw new Error('no level')
    const h = 2 ** level
    const data = new Float32Array(64 ** 3).fill(NaN)
    const tags = TAGS[pattern]
    const inside = domain ? DOMAINS[domain] : () => false
    for (let z = 0; z < 64; z++)
      for (let y = 0; y < 64; y++)
        for (let x = 0; x < 64; x++) {
          const g: Vec3 = [brick[0] * 64 + x, brick[1] * 64 + y, brick[2] * 64 + z]
          if (g[0] >= l.dims[0] || g[1] >= l.dims[1] || g[2] >= l.dims[2]) continue
          let bits = 0
          for (let i = 0; i < h; i++)
            for (let j = 0; j < h; j++) {
              const [fx, fy] = [g[0] * h + i, g[1] * h + j]
              if (fx >= DIMS[0] || fy >= DIMS[1]) continue
              bits |= tags(fx, fy) | (inside(fx, fy) ? MASK_DOMAIN : 0)
            }
          data[(z * 64 + y) * 64 + x] = bits
        }
    return put(atlas, maskTable, level, brick, data)
  },
  async upload(level, brick, absent = false) {
    if (!atlas || !table) throw new Error('init first')
    if (absent) return put(atlas, table, level, brick, 'absent')
    const l = table.levels[level]
    if (!l) throw new Error('no level')
    const h = 2 ** level
    const data = new Float32Array(64 ** 3).fill(NaN)
    for (let z = 0; z < 64; z++)
      for (let y = 0; y < 64; y++)
        for (let x = 0; x < 64; x++) {
          const g: Vec3 = [brick[0] * 64 + x, brick[1] * 64 + y, brick[2] * 64 + z]
          if (g[0] >= l.dims[0] || g[1] >= l.dims[1] || g[2] >= l.dims[2]) continue
          data[(z * 64 + y) * 64 + x] = field([
            (g[0] + 0.5) * h,
            (g[1] + 0.5) * h,
            (g[2] + 0.5) * h,
          ])
        }
    return put(atlas, table, level, brick, data)
  },
  async values(view) {
    if (!device || !atlas || !table) throw new Error('init first')
    const shown = table
    const pass = new SlicePass(device, atlas, 'rg32float', 'value')
    const viewProj = wholePlane(view.axis, view.width, view.height)
    const bytes = await draw('rg32float', view.width, view.height, 8, (p) => {
      pass.draw(p, {
        table: shown,
        axis: view.axis,
        positionUm: view.positionUm,
        viewProj,
        finest: view.finest,
        range: [0, 1],
        log: false,
        colormap: 'grey',
      })
    })
    const f = new Float32Array(bytes)
    const values: number[] = []
    const levels: number[] = []
    for (let i = 0; i < f.length / 2; i++) {
      values.push(f[2 * i] ?? NaN)
      levels.push(f[2 * i + 1] ?? NaN)
    }
    return { values, levels }
  },
  async colours(view) {
    if (!device || !atlas || !table) throw new Error('init first')
    const shown = table
    const pass = new SlicePass(device, atlas, 'rgba8unorm', 'colour')
    const viewProj = wholePlane(view.axis, view.width, view.height, view.pxPerUm, view.panPx)
    const bytes = await draw('rgba8unorm', view.width, view.height, 4, (p) => {
      if (!view.tagsOnly) {
        pass.draw(p, {
          table: shown,
          axis: view.axis,
          positionUm: view.positionUm,
          viewProj,
          finest: 0,
          range: view.range,
          log: view.log,
          colormap: view.colormap,
          edges: view.edges === true,
        })
      }
      if (view.tags && maskTable) {
        pass.drawTags(p, {
          table: maskTable,
          axis: view.axis,
          positionUm: view.positionUm,
          viewProj,
          finest: 0,
          shown: view.tags.shown,
          colours: view.tags.colours,
          dpr: view.tags.dpr ?? 1,
          outside: view.tags.outside ?? 0,
          inside: view.tags.inside ?? 0,
        })
      }
    })
    return [...new Uint8Array(bytes)]
  },
  async lines(view) {
    if (!device || !atlas || !table) throw new Error('init first')
    const shown = table
    const pass = new SlicePass(device, atlas, 'rgba8unorm', 'colour')
    const viewProj = wholePlane(view.axis, view.width, view.height)
    const bytes = await draw('rgba8unorm', view.width, view.height, 4, (p) => {
      pass.drawLines(p, {
        table: shown,
        axis: view.axis,
        positionUm: view.positionUm,
        viewProj,
        finest: 0,
        levels: view.levels,
        // the core alone, 1.5 px wide: where the lines lie, not the halo the viewer draws them on
        look: { colour: [0.08, 0.08, 0.1, 0.85], widthPx: 1.5, halo: [0, 0, 0, 0], haloPx: 0 },
      })
    })
    const rgba = new Uint8Array(bytes)
    return Array.from({ length: view.width * view.height }, (_, i) => rgba[4 * i + 3] ?? 0)
  },
}
