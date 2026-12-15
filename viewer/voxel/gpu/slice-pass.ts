// Draws a slice of the voxel grid (shaders/slice.wgsl): an axis-aligned plane through the atlas,
// in colour (the colormap over the range, the voxels' edges over it where asked) or as values (the
// value and the level drawn, for the tests; the probe reads the bricks on the host,
// voxel/bricks/host-cache.ts); over it, in draws of their own, the iso-lines of another image
// (`drawLines`) and the outlines of the tags (`drawTags`, of the tags image's table).
import { colormaps, COLORMAP_SIZE, type ColormapName } from '../../src/gpu/colormap'
import { EDGE_MIN_PX, EDGE_STYLE } from '../../src/gpu/style'
import {
  bindGroupLayout,
  pipelineLayout,
  renderPipeline,
  renderPipelineAsync,
  shaderModule,
} from '../../src/gpu/compiled'
import { ATLAS_WGSL, Atlas, type PageTable } from './atlas'
import { LINES_BYTES, LINES_WGSL, linesUniform, PRESSURE_LOOK, type LinesLook } from './lines-style'
import { TAGS_BYTES, TAGS_WGSL, tagsUniform, type TagsLook } from './tags-style'
import edgesCode from './shaders/edges.wgsl?raw'
import sliceCode from './shaders/slice.wgsl?raw'

export interface SliceFrame {
  table: PageTable
  /** The plane's normal: 0 x, 1 y, 2 z. */
  axis: 0 | 1 | 2
  positionUm: number
  viewProj: Float32Array
  /** The finest level to draw (the view's level: finer bricks are not wanted). */
  finest: number
  range: [number, number]
  log: boolean
  colormap: ColormapName
  /** The colour of NaN (no data), RGBA 0..1; default transparent. */
  nanColour?: [number, number, number, number]
  /**
   * The edges of the voxels of the level drawn over the colours (`EDGE_STYLE`'s colour, 1 device
   * px wide), where a voxel is `EDGE_MIN_PX` device px across or more; default none.
   */
  edges?: boolean
}

const UNIFORM_BYTES = 64 + 16 + 16 + 16 + 16 + 16 + 16

/** The iso-lines of an image on a slice: its table, the levels, the colour and width. */
export interface LinesFrame {
  table: PageTable
  axis: 0 | 1 | 2
  positionUm: number
  viewProj: Float32Array
  finest: number
  /** The values whose level sets are drawn (at most lines-style.ts `MAX_LINE_LEVELS`). */
  levels: number[]
  /** Their look (default the pressure lines', white over a dark halo), its widths CSS px. */
  look?: LinesLook
  /** Device px per CSS px; default 1. */
  dpr?: number
}

/**
 * The outlines of the tags on a slice: the tags image's table, the tags shown, their colours; the
 * store's domain's table (`domain`: where the field ends, a boundary tag's outline).
 */
export interface TagsFrame extends TagsLook {
  table: PageTable
  domain: PageTable
  axis: 0 | 1 | 2
  positionUm: number
  viewProj: Float32Array
  finest: number
}

/**
 * The bind group layouts of the slice's tags: the plane's uniform and the tags'; the atlas with
 * the tags image's table; the domain's table.
 */
function tagsLayouts(
  device: GPUDevice,
): [GPUBindGroupLayout, GPUBindGroupLayout, GPUBindGroupLayout] {
  return [
    bindGroupLayout(device, {
      label: 'voxel slice tags',
      entries: [
        {
          binding: 0,
          visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT,
          buffer: { type: 'uniform' },
        },
        { binding: 3, visibility: GPUShaderStage.FRAGMENT, buffer: { type: 'uniform' } },
      ],
    }),
    Atlas.layout(device, GPUShaderStage.FRAGMENT),
    Atlas.tableLayout(device, GPUShaderStage.FRAGMENT),
  ]
}

/**
 * The tags' pipeline of a slice into targets of `format`: the outlines blended over the slice.
 * The device's, made once: ahead (`SlicePass.warmTags`) where a store has tags.
 */
function tagsDescriptor(device: GPUDevice, format: GPUTextureFormat): GPURenderPipelineDescriptor {
  const module = shaderModule(device, {
    label: 'voxel slice tags',
    code: ATLAS_WGSL + LINES_WGSL + TAGS_WGSL + edgesCode + sliceCode,
  })
  return {
    label: 'voxel slice tags',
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
    primitive: { topology: 'triangle-list' },
  }
}

export class SlicePass {
  /** Compiles the tags' pipeline into `format` ahead, off a frame's path (a store with tags). */
  static async warmTags(device: GPUDevice, format: GPUTextureFormat): Promise<void> {
    await renderPipelineAsync(device, tagsDescriptor(device, format))
  }

  /** Makes the tags' pipeline of `warmTags` at once (where the one made ahead failed). */
  static makeTags(device: GPUDevice, format: GPUTextureFormat): void {
    renderPipeline(device, tagsDescriptor(device, format))
  }

  readonly #device: GPUDevice
  readonly #atlas: Atlas
  readonly #pipeline: GPURenderPipeline
  #linesPipeline: GPURenderPipeline | undefined
  readonly #module: GPUShaderModule
  readonly #format: GPUTextureFormat
  readonly #uniform: GPUBuffer
  readonly #linesUniform: GPUBuffer
  readonly #linesSlice: GPUBuffer
  /** The tags' uniform and their copy of the plane's, made at the first outlines. */
  #tags: { uniform: GPUBuffer; slice: GPUBuffer } | undefined
  readonly #colormaps = new Map<ColormapName, GPUTexture>()
  readonly #groups = new WeakMap<PageTable, GPUBindGroup>()
  readonly #linesGroups = new WeakMap<PageTable, GPUBindGroup>()
  readonly #tagsGroups = new WeakMap<PageTable, GPUBindGroup>()
  readonly #valueGroups = new WeakMap<PageTable, GPUBindGroup>()
  readonly #value: boolean

  constructor(device: GPUDevice, atlas: Atlas, format: GPUTextureFormat, mode: 'colour' | 'value') {
    this.#device = device
    this.#atlas = atlas
    this.#value = mode === 'value'
    const module = device.createShaderModule({
      label: 'voxel slice',
      code: ATLAS_WGSL + LINES_WGSL + TAGS_WGSL + edgesCode + sliceCode,
    })
    this.#module = module
    this.#format = format
    this.#pipeline = device.createRenderPipeline({
      label: 'voxel slice',
      layout: 'auto',
      vertex: { module, entryPoint: 'vs' },
      fragment: {
        module,
        entryPoint: 'fs',
        targets: [
          this.#value
            ? { format }
            : {
                format,
                blend: {
                  color: { srcFactor: 'src-alpha', dstFactor: 'one-minus-src-alpha' },
                  alpha: { srcFactor: 'one', dstFactor: 'one-minus-src-alpha' },
                },
              },
        ],
      },
      primitive: { topology: 'triangle-list' },
    })
    this.#uniform = device.createBuffer({
      label: 'voxel slice',
      size: UNIFORM_BYTES,
      usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
    })
    this.#linesUniform = device.createBuffer({
      label: 'voxel slice lines',
      size: LINES_BYTES,
      usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
    })
    // the lines' own copy of the plane's uniform: a frame draws the slice and its lines with
    // the same queue writes in flight
    this.#linesSlice = device.createBuffer({
      label: 'voxel slice lines plane',
      size: UNIFORM_BYTES,
      usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
    })
  }

  /** The plane's uniform of `frame` (value mode as the pass's). */
  #planeData(
    frame: Pick<SliceFrame, 'table' | 'axis' | 'positionUm' | 'viewProj'> &
      Partial<Pick<SliceFrame, 'range' | 'log' | 'nanColour' | 'edges'>>,
  ): ArrayBuffer {
    const { table } = frame
    const dims = table.levels[0]?.dims ?? [1, 1, 1]
    const data = new ArrayBuffer(UNIFORM_BYTES)
    const f = new Float32Array(data)
    const u = new Uint32Array(data)
    f.set(frame.viewProj, 0)
    f.set(table.minUm, 16)
    u[19] = frame.axis
    f.set(
      table.minUm.map((m, a) => m + (dims[a] ?? 0) * table.voxelUm),
      20,
    )
    f[23] = frame.positionUm
    f[24] = frame.range?.[0] ?? 0
    f[25] = frame.range?.[1] ?? 1
    u[26] = frame.log ? 1 : 0
    u[27] = this.#value ? 1 : 0
    f.set(frame.nanColour ?? [0, 0, 0, 0], 28)
    f.set(EDGE_STYLE.colour, 32)
    u[36] = frame.edges === true && !this.#value ? 1 : 0
    f[37] = EDGE_MIN_PX
    return data
  }

  /** Draws the iso-lines of `frame.table`'s image at `frame.levels` on the plane. */
  drawLines(pass: GPURenderPassEncoder, frame: LinesFrame): void {
    const { table } = frame
    if (frame.levels.length === 0) return
    // made at the first lines: a pass in value mode draws none (its format does not blend)
    this.#linesPipeline ??= this.#device.createRenderPipeline({
      label: 'voxel slice lines',
      layout: 'auto',
      vertex: { module: this.#module, entryPoint: 'vs' },
      fragment: {
        module: this.#module,
        entryPoint: 'fsLines',
        targets: [
          {
            format: this.#format,
            blend: {
              color: { srcFactor: 'src-alpha', dstFactor: 'one-minus-src-alpha' },
              alpha: { srcFactor: 'one', dstFactor: 'one-minus-src-alpha' },
            },
          },
        ],
      },
      primitive: { topology: 'triangle-list' },
    })
    const pipeline = this.#linesPipeline
    table.sync(this.#device, frame.finest, this.#atlas.axes[0], this.#atlas.axes[1])
    this.#device.queue.writeBuffer(this.#linesSlice, 0, this.#planeData(frame))
    const data = linesUniform(frame.levels, frame.look ?? PRESSURE_LOOK, frame.dpr ?? 1)
    this.#device.queue.writeBuffer(this.#linesUniform, 0, data)
    const group0 = this.#device.createBindGroup({
      label: 'voxel slice lines',
      layout: pipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: { buffer: this.#linesSlice } },
        { binding: 2, resource: { buffer: this.#linesUniform } },
      ],
    })
    pass.setPipeline(pipeline)
    pass.setBindGroup(0, group0)
    let group1 = this.#linesGroups.get(table)
    if (!group1) {
      group1 = this.#atlas.bindGroup(pipeline.getBindGroupLayout(1), table)
      this.#linesGroups.set(table, group1)
    }
    pass.setBindGroup(1, group1)
    pass.draw(6)
  }

  /**
   * Draws the outlines of the tags `frame.shown` of `frame.table` (the tags image's) on the plane,
   * each in its colour: none in value mode, nor where no tag is shown.
   */
  drawTags(pass: GPURenderPassEncoder, frame: TagsFrame): void {
    if (this.#value || frame.shown === 0) return
    const { table } = frame
    // the one made ahead (`warmTags`), else made now
    const pipeline = renderPipeline(this.#device, tagsDescriptor(this.#device, this.#format))
    const layouts = tagsLayouts(this.#device)
    this.#tags ??= {
      uniform: this.#device.createBuffer({
        label: 'voxel slice tags',
        size: TAGS_BYTES,
        usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
      }),
      // the outlines' own copy of the plane's uniform, as the lines'
      slice: this.#device.createBuffer({
        label: 'voxel slice tags plane',
        size: UNIFORM_BYTES,
        usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
      }),
    }
    table.sync(this.#device, frame.finest, this.#atlas.axes[0], this.#atlas.axes[1])
    frame.domain.sync(this.#device, frame.finest, this.#atlas.axes[0], this.#atlas.axes[1])
    this.#device.queue.writeBuffer(this.#tags.slice, 0, this.#planeData(frame))
    this.#device.queue.writeBuffer(this.#tags.uniform, 0, tagsUniform(frame))
    const group0 = this.#device.createBindGroup({
      label: 'voxel slice tags',
      layout: layouts[0],
      entries: [
        { binding: 0, resource: { buffer: this.#tags.slice } },
        { binding: 3, resource: { buffer: this.#tags.uniform } },
      ],
    })
    pass.setPipeline(pipeline)
    pass.setBindGroup(0, group0)
    let group1 = this.#tagsGroups.get(table)
    if (!group1) {
      group1 = this.#atlas.bindGroup(layouts[1], table)
      this.#tagsGroups.set(table, group1)
    }
    pass.setBindGroup(1, group1)
    let group2 = this.#valueGroups.get(frame.domain)
    if (!group2) {
      group2 = this.#atlas.tableBindGroup(layouts[2], frame.domain)
      this.#valueGroups.set(frame.domain, group2)
    }
    pass.setBindGroup(2, group2)
    pass.draw(6)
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

  draw(pass: GPURenderPassEncoder, frame: SliceFrame): void {
    const { table } = frame
    table.sync(this.#device, frame.finest, this.#atlas.axes[0], this.#atlas.axes[1])
    const data = this.#planeData(frame)
    this.#device.queue.writeBuffer(this.#uniform, 0, data)
    const group0 = this.#device.createBindGroup({
      label: 'voxel slice',
      layout: this.#pipeline.getBindGroupLayout(0),
      entries: [
        { binding: 0, resource: { buffer: this.#uniform } },
        { binding: 1, resource: this.#colormap(frame.colormap).createView() },
      ],
    })
    let group1 = this.#groups.get(table)
    if (!group1) {
      group1 = this.#atlas.bindGroup(this.#pipeline.getBindGroupLayout(1), table)
      this.#groups.set(table, group1)
    }
    pass.setPipeline(this.#pipeline)
    pass.setBindGroup(0, group0)
    pass.setBindGroup(1, group1)
    pass.draw(6)
  }

  destroy(): void {
    this.#uniform.destroy()
    this.#linesUniform.destroy()
    this.#linesSlice.destroy()
    this.#tags?.uniform.destroy()
    this.#tags?.slice.destroy()
    for (const t of this.#colormaps.values()) t.destroy()
  }
}
