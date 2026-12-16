// Draws the cutaway of the voxel grid (shaders/faces.wgsl): the faces of the box the clip keeps of
// the grid, each fragment sampling the atlas at its point as the slice does (slice-pass.ts),
// coloured by the colormap over the range, the voxels' edges over it where asked; a voxel without a
// value which the voxels' mask says is a vessel's lumen in `LUMEN_COLOUR`, at the depth of the
// lumen's floor, one outside the field the field's surface behind it, else nothing. Drawn with depth
// into the 3D view's multisampled target (`ISO_SAMPLES` samples, `ISO_DEPTH`), before the vessels'
// tubes and lines and the flow: a face hides the tubes inside the box, the tubes in front of it
// show, and so does what lies in a lumen, over its grey, not what lies under its floor. Its depth
// is set back a little, so that a tube's cap on the cut (the tubes are clipped by the same box) is
// drawn over the face it lies on. The iso-lines of another image of the store (the pressure lines,
// `drawLines`) and the outlines of its tags (`drawTags`) are drawn over the faces and the lumens,
// as on a slice; the outlines at the faces' depth, written, so that what lies in a lumen under the
// face does not cover their half over its grey. The pipelines are the device's, made once (`warm`
// ahead of the first cutaway).
import { EDGE_MIN_PX, EDGE_STYLE, HEADLIGHT } from '../../src/gpu/style'
import { colormaps, COLORMAP_SIZE, type ColormapName } from '../../src/gpu/colormap'
import {
  bindGroupLayout,
  pipelineLayout,
  renderPipeline,
  renderPipelineAsync,
  shaderModule,
} from '../../src/gpu/compiled'
import type { Box3 } from '../../src/slice/plane'
import { ATLAS_WGSL, Atlas, type PageTable } from './atlas'
import { ISO_DEPTH, ISO_SAMPLES } from './iso-pass'
import { LINES_BYTES, LINES_WGSL, linesUniform, PRESSURE_LOOK, type LinesLook } from './lines-style'
import { TAGS_BYTES, TAGS_WGSL, tagsUniform, type TagsLook } from './tags-style'
import edgesCode from './shaders/edges.wgsl?raw'
import facesCode from './shaders/faces.wgsl?raw'

export interface FacesFrame {
  table: PageTable
  /** The box whose faces are drawn (the cutaway's kept box), um. */
  box: Box3
  viewProj: Float32Array
  /** The finest level to draw (the view's level: finer bricks are not wanted). */
  finest: number
  range: [number, number]
  log: boolean
  colormap: ColormapName
  /**
   * The unit vector towards the camera: the faces on the grid's boundary are lit by a light
   * there, as the FEM viewer's surface is, the cut faces not; none: every face unlit.
   */
  toEye?: [number, number, number]
  /** The eye, um: the floors of the lumens lie along its rays. */
  eye: [number, number, number]
  /**
   * The voxels' mask's table (meta.ts `MASK_IMAGE`), which tells a vessel's lumen (grey at its
   * floor) from the outside of the field (the field's surface behind it, or nothing); none: no
   * voxel without a value is a lumen.
   */
  mask?: PageTable
  /**
   * Whether a voxel without a value is taken for a lumen where the mask does not tell (none of
   * its bricks held yet, or no mask): a store with vessel trees, whose voxels without a value are
   * mostly their lumens; default not (the outside of the field).
   */
  unknownLumen?: boolean
  /**
   * The edges of the voxels of the level drawn over the colours (`EDGE_STYLE`'s colour, 1 device
   * px wide), where a voxel is `EDGE_MIN_PX` device px across or more; default none.
   */
  edges?: boolean
}

/** The iso-lines of an image over the faces (`drawLines`): its table, levels and look. */
export interface FacesLinesFrame {
  table: PageTable
  /** The finest level to draw. */
  finest: number
  /** The values whose level sets are drawn (at most lines-style.ts `MAX_LINE_LEVELS`). */
  levels: number[]
  /** Their look (default the pressure lines'), its widths CSS px. */
  look?: LinesLook
  /** Device px per CSS px; default 1. */
  dpr?: number
}

/**
 * The outlines of the tags over the faces (`drawTags`): the voxels' mask's table (the tags' bits
 * and the store's domain), the tags shown.
 */
export interface FacesTagsFrame extends TagsLook {
  table: PageTable
  /** The finest level to draw. */
  finest: number
}

const UNIFORM_BYTES = 64 + 16 * 5 + 16 + 16 + 16 + 16

/**
 * The colour of a voxel without a value on the faces (a vessel's lumen, RGB 0..1): a neutral grey,
 * apart from the colormaps' ends and either theme's page.
 */
export const LUMEN_COLOUR: readonly [number, number, number] = [0.5, 0.5, 0.5]

export class FacesPass {
  readonly #device: GPUDevice
  readonly #atlas: Atlas
  readonly #format: GPUTextureFormat
  readonly #layouts: [GPUBindGroupLayout, GPUBindGroupLayout]
  readonly #maskLayout: GPUBindGroupLayout
  readonly #uniform: GPUBuffer
  readonly #colormaps = new Map<ColormapName, GPUTexture>()
  readonly #groups = new WeakMap<PageTable, GPUBindGroup>()
  /** The voxels' masks' tables as the lumens' second table. */
  readonly #maskGroups = new WeakMap<PageTable, GPUBindGroup>()
  /** The lines' uniform and bind group, made at the first lines. */
  #lines: { uniform: GPUBuffer; group: GPUBindGroup } | undefined
  /** The tags' uniform and bind group, made at the first outlines. */
  #tags: { uniform: GPUBuffer; group: GPUBindGroup } | undefined

  constructor(device: GPUDevice, atlas: Atlas, format: GPUTextureFormat) {
    this.#device = device
    this.#atlas = atlas
    this.#format = format
    this.#layouts = facesLayouts(device)
    this.#maskLayout = lumenLayouts(device)[2]
    this.#uniform = device.createBuffer({
      label: 'voxel faces',
      size: UNIFORM_BYTES,
      usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
    })
  }

  /**
   * Compiles the pipelines of the faces, their lumens and their lines into `format` ahead, off a
   * frame's path.
   */
  static async warm(device: GPUDevice, format: GPUTextureFormat): Promise<void> {
    await Promise.all(descriptors(device, format).map((d) => renderPipelineAsync(device, d)))
  }

  /** Makes the pipelines of `warm` at once (where those made ahead failed). */
  static make(device: GPUDevice, format: GPUTextureFormat): void {
    for (const d of descriptors(device, format)) renderPipeline(device, d)
  }

  #colormap(name: ColormapName): GPUTexture {
    let texture = this.#colormaps.get(name)
    if (!texture) {
      texture = this.#device.createTexture({
        label: `voxel colormap ${name}`,
        size: [COLORMAP_SIZE, 1],
        format: 'rgba8unorm',
        usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST,
      })
      this.#device.queue.writeTexture(
        { texture },
        colormaps[name] as Uint8Array<ArrayBuffer>,
        { bytesPerRow: COLORMAP_SIZE * 4 },
        [COLORMAP_SIZE, 1],
      )
      this.#colormaps.set(name, texture)
    }
    return texture
  }

  /**
   * Draws the faces of `frame.box` and their lumens into `pass`, a pass of `ISO_SAMPLES` samples
   * with depth: first, before what lies in the lumens (the tubes, the vessels' lines, the flow),
   * which shows over their grey where it lies above their floors.
   */
  draw(pass: GPURenderPassEncoder, frame: FacesFrame): void {
    const { table, box } = frame
    const dims = table.levels[0]?.dims ?? [1, 1, 1]
    table.sync(this.#device, frame.finest, this.#atlas.axes[0], this.#atlas.axes[1])
    const data = new ArrayBuffer(UNIFORM_BYTES)
    const f = new Float32Array(data)
    const u = new Uint32Array(data)
    f.set(frame.viewProj, 0)
    f.set(box.min, 16)
    u[19] = frame.log ? 1 : 0
    f.set(box.max, 20)
    u[23] = frame.toEye ? 1 : 0
    f.set(table.minUm, 24)
    f[27] = EDGE_MIN_PX
    f.set(
      table.minUm.map((m, a) => m + (dims[a] ?? 0) * table.voxelUm),
      28,
    )
    u[31] = frame.edges === true ? 1 : 0
    f.set(frame.toEye ?? [0, 0, 1], 32)
    u[35] = frame.unknownLumen === true ? 1 : 0
    f[36] = frame.range[0]
    f[37] = frame.range[1]
    f[38] = HEADLIGHT.ambient
    f[39] = HEADLIGHT.diffuse
    f.set(LUMEN_COLOUR, 40)
    f[43] = 1
    f.set(frame.eye, 44)
    u[47] = frame.mask ? 1 : 0
    f.set(EDGE_STYLE.colour, 48)
    this.#device.queue.writeBuffer(this.#uniform, 0, data)
    const group0 = this.#device.createBindGroup({
      label: 'voxel faces',
      layout: this.#layouts[0],
      entries: [
        { binding: 0, resource: { buffer: this.#uniform } },
        { binding: 1, resource: this.#colormap(frame.colormap).createView() },
      ],
    })
    let group1 = this.#groups.get(table)
    if (!group1) {
      group1 = this.#atlas.bindGroup(this.#layouts[1], table)
      this.#groups.set(table, group1)
    }
    pass.setPipeline(renderPipeline(this.#device, facesDescriptor(this.#device, this.#format)))
    pass.setBindGroup(0, group0)
    pass.setBindGroup(1, group1)
    pass.draw(36)
    // where the faces left a voxel without a value out: a lumen, or the field's surface behind
    // it, with the same groups and the mask's table (none: the image's own, unread)
    if (frame.mask)
      frame.mask.sync(this.#device, frame.finest, this.#atlas.axes[0], this.#atlas.axes[1])
    const masked = frame.mask ?? table
    let group2 = this.#maskGroups.get(masked)
    if (!group2) {
      group2 = this.#atlas.tableBindGroup(this.#maskLayout, masked)
      this.#maskGroups.set(masked, group2)
    }
    pass.setPipeline(renderPipeline(this.#device, lumenDescriptor(this.#device, this.#format)))
    pass.setBindGroup(2, group2)
    pass.draw(36)
  }

  /**
   * Draws the iso-lines of `frame.table`'s image over the faces and lumens `draw` drew last into
   * `pass` (the same box and camera): after `draw`, in the same pass.
   */
  drawLines(pass: GPURenderPassEncoder, frame: FacesLinesFrame): void {
    if (frame.levels.length === 0) return
    const { table } = frame
    table.sync(this.#device, frame.finest, this.#atlas.axes[0], this.#atlas.axes[1])
    if (!this.#lines) {
      const uniform = this.#device.createBuffer({
        label: 'voxel faces lines',
        size: LINES_BYTES,
        usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
      })
      const group = this.#device.createBindGroup({
        label: 'voxel faces lines',
        layout: linesLayouts(this.#device)[0],
        entries: [
          { binding: 0, resource: { buffer: this.#uniform } },
          { binding: 2, resource: { buffer: uniform } },
        ],
      })
      this.#lines = { uniform, group }
    }
    this.#device.queue.writeBuffer(
      this.#lines.uniform,
      0,
      linesUniform(frame.levels, frame.look ?? PRESSURE_LOOK, frame.dpr ?? 1),
    )
    let group1 = this.#groups.get(table)
    if (!group1) {
      group1 = this.#atlas.bindGroup(this.#layouts[1], table)
      this.#groups.set(table, group1)
    }
    pass.setPipeline(renderPipeline(this.#device, linesDescriptor(this.#device, this.#format)))
    pass.setBindGroup(0, this.#lines.group)
    pass.setBindGroup(1, group1)
    pass.draw(36)
  }

  /**
   * Draws the outlines of the tags `frame.shown` of `frame.table` (the voxels' mask's) over the faces
   * and lumens `draw` drew last into `pass`: after `draw`, in the same pass; none where no tag is
   * shown.
   */
  drawTags(pass: GPURenderPassEncoder, frame: FacesTagsFrame): void {
    if (frame.shown === 0) return
    const { table } = frame
    table.sync(this.#device, frame.finest, this.#atlas.axes[0], this.#atlas.axes[1])
    if (!this.#tags) {
      const uniform = this.#device.createBuffer({
        label: 'voxel faces tags',
        size: TAGS_BYTES,
        usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
      })
      const group = this.#device.createBindGroup({
        label: 'voxel faces tags',
        layout: tagsLayouts(this.#device)[0],
        entries: [
          { binding: 0, resource: { buffer: this.#uniform } },
          { binding: 3, resource: { buffer: uniform } },
        ],
      })
      this.#tags = { uniform, group }
    }
    this.#device.queue.writeBuffer(this.#tags.uniform, 0, tagsUniform(frame))
    let group1 = this.#groups.get(table)
    if (!group1) {
      group1 = this.#atlas.bindGroup(this.#layouts[1], table)
      this.#groups.set(table, group1)
    }
    pass.setPipeline(renderPipeline(this.#device, tagsDescriptor(this.#device, this.#format)))
    pass.setBindGroup(0, this.#tags.group)
    pass.setBindGroup(1, group1)
    pass.draw(36)
  }

  destroy(): void {
    this.#uniform.destroy()
    this.#lines?.uniform.destroy()
    this.#tags?.uniform.destroy()
    for (const t of this.#colormaps.values()) t.destroy()
  }
}

/** The bind group layouts of the faces: their uniforms and colormap; the atlas. */
function facesLayouts(device: GPUDevice): [GPUBindGroupLayout, GPUBindGroupLayout] {
  const both = GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT
  return [
    bindGroupLayout(device, {
      label: 'voxel faces',
      entries: [
        { binding: 0, visibility: both, buffer: { type: 'uniform' } },
        { binding: 1, visibility: GPUShaderStage.FRAGMENT, texture: { sampleType: 'float' } },
      ],
    }),
    Atlas.layout(device, GPUShaderStage.FRAGMENT),
  ]
}

/** The bind group layouts of the faces' lines: the faces' uniforms and the lines'; the atlas. */
function linesLayouts(device: GPUDevice): [GPUBindGroupLayout, GPUBindGroupLayout] {
  const both = GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT
  return [
    bindGroupLayout(device, {
      label: 'voxel faces lines',
      entries: [
        { binding: 0, visibility: both, buffer: { type: 'uniform' } },
        { binding: 2, visibility: GPUShaderStage.FRAGMENT, buffer: { type: 'uniform' } },
      ],
    }),
    Atlas.layout(device, GPUShaderStage.FRAGMENT),
  ]
}

/**
 * The bind group layouts of the faces' lumens: the faces' (their uniforms and colormap; the atlas
 * with the image's table) and the voxels' mask's table.
 */
function lumenLayouts(
  device: GPUDevice,
): [GPUBindGroupLayout, GPUBindGroupLayout, GPUBindGroupLayout] {
  return [...facesLayouts(device), Atlas.tableLayout(device, GPUShaderStage.FRAGMENT)]
}

/**
 * The bind group layouts of the faces' tags: the faces' uniforms and the tags'; the atlas with the
 * voxels' mask's table.
 */
function tagsLayouts(device: GPUDevice): [GPUBindGroupLayout, GPUBindGroupLayout] {
  const both = GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT
  return [
    bindGroupLayout(device, {
      label: 'voxel faces tags',
      entries: [
        { binding: 0, visibility: both, buffer: { type: 'uniform' } },
        { binding: 3, visibility: GPUShaderStage.FRAGMENT, buffer: { type: 'uniform' } },
      ],
    }),
    Atlas.layout(device, GPUShaderStage.FRAGMENT),
  ]
}

/** The faces' shader module (atlas.wgsl, the lines', the tags' and the edges' code prepended). */
function facesModule(device: GPUDevice): GPUShaderModule {
  return shaderModule(device, {
    label: 'voxel faces',
    code: ATLAS_WGSL + LINES_WGSL + TAGS_WGSL + edgesCode + facesCode,
  })
}

/**
 * The faces' tags' pipeline into targets of `format`, as the lines': blended over the faces, a
 * little nearer than them; their depth written, so that what lies in a lumen under the face (drawn
 * after them) does not cover their half over its grey, as the face it lies on would not.
 */
function tagsDescriptor(device: GPUDevice, format: GPUTextureFormat): GPURenderPipelineDescriptor {
  const module = facesModule(device)
  return {
    label: 'voxel faces tags',
    layout: pipelineLayout(device, { bindGroupLayouts: tagsLayouts(device) }),
    vertex: { module, entryPoint: 'vs' },
    fragment: {
      module,
      entryPoint: 'fsTags',
      targets: [
        {
          format,
          blend: {
            color: { srcFactor: 'src-alpha', dstFactor: 'one-minus-src-alpha' },
            alpha: { srcFactor: 'one', dstFactor: 'one-minus-src-alpha' },
          },
        },
      ],
    },
    primitive: { topology: 'triangle-list', cullMode: 'back', frontFace: 'ccw' },
    depthStencil: {
      format: ISO_DEPTH,
      depthWriteEnabled: true,
      depthCompare: 'less-equal',
      depthBias: 2,
      depthBiasSlopeScale: 0.5,
    },
    multisample: { count: ISO_SAMPLES },
  }
}

/**
 * The faces' lines' pipeline into targets of `format`, as the faces': blended over them, at a
 * depth a little nearer than theirs (set back less), not written, so that they lie on the faces
 * and under what is in front of them.
 */
function linesDescriptor(device: GPUDevice, format: GPUTextureFormat): GPURenderPipelineDescriptor {
  const module = facesModule(device)
  return {
    label: 'voxel faces lines',
    layout: pipelineLayout(device, { bindGroupLayouts: linesLayouts(device) }),
    vertex: { module, entryPoint: 'vs' },
    fragment: {
      module,
      entryPoint: 'fsLines',
      targets: [
        {
          format,
          blend: {
            color: { srcFactor: 'src-alpha', dstFactor: 'one-minus-src-alpha' },
            alpha: { srcFactor: 'one', dstFactor: 'one-minus-src-alpha' },
          },
        },
      ],
    },
    primitive: { topology: 'triangle-list', cullMode: 'back', frontFace: 'ccw' },
    depthStencil: {
      format: ISO_DEPTH,
      depthWriteEnabled: false,
      depthCompare: 'less-equal',
      depthBias: 2,
      depthBiasSlopeScale: 0.5,
    },
    multisample: { count: ISO_SAMPLES },
  }
}

/**
 * The pipelines of the faces into targets of `format`: the faces, their lines, the outlines of the
 * tags, their lumens.
 */
function descriptors(device: GPUDevice, format: GPUTextureFormat): GPURenderPipelineDescriptor[] {
  return [
    facesDescriptor(device, format),
    linesDescriptor(device, format),
    tagsDescriptor(device, format),
    lumenDescriptor(device, format),
  ]
}

/**
 * The lumens' pipeline into targets of `format`, as the faces': their fragments at the depth of
 * the lumen's floor, or of the field's surface behind the outside of the field (`fsLumen`),
 * written, so that what lies in a lumen, drawn after them, shows over them and what lies under the
 * floor does not.
 */
function lumenDescriptor(device: GPUDevice, format: GPUTextureFormat): GPURenderPipelineDescriptor {
  const module = facesModule(device)
  return {
    label: 'voxel faces lumen',
    layout: pipelineLayout(device, { bindGroupLayouts: lumenLayouts(device) }),
    vertex: { module, entryPoint: 'vs' },
    fragment: { module, entryPoint: 'fsLumen', targets: [{ format }] },
    primitive: { topology: 'triangle-list', cullMode: 'back', frontFace: 'ccw' },
    depthStencil: { format: ISO_DEPTH, depthWriteEnabled: true, depthCompare: 'less' },
    multisample: { count: ISO_SAMPLES },
  }
}

/** The faces' pipeline into targets of `format`: `ISO_SAMPLES` samples, `ISO_DEPTH` depth. */
function facesDescriptor(device: GPUDevice, format: GPUTextureFormat): GPURenderPipelineDescriptor {
  const module = facesModule(device)
  return {
    label: 'voxel faces',
    layout: pipelineLayout(device, { bindGroupLayouts: facesLayouts(device) }),
    vertex: { module, entryPoint: 'vs' },
    fragment: { module, entryPoint: 'fs', targets: [{ format }] },
    primitive: { topology: 'triangle-list', cullMode: 'back', frontFace: 'ccw' },
    // set back a little: a tube's cap on the face it lies on is drawn over it
    depthStencil: {
      format: ISO_DEPTH,
      depthWriteEnabled: true,
      depthCompare: 'less',
      depthBias: 4,
      depthBiasSlopeScale: 1,
    },
    multisample: { count: ISO_SAMPLES },
  }
}
