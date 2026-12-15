// Draws the cutaway of the voxel grid (shaders/faces.wgsl): the faces of the box the clip keeps of
// the grid, each fragment sampling the atlas at its point as the slice does (slice-pass.ts),
// coloured by the colormap over the range. Drawn with depth into the 3D view's multisampled target
// (`ISO_SAMPLES` samples, `ISO_DEPTH`), the vessels' tubes among them: a face hides the tubes
// inside the box, the tubes in front of it (and in a vessel's lumen, where the face has no value)
// show. Its depth is set back a little, so that a tube's cap on the cut (the tubes are clipped by
// the same box) is drawn over the face it lies on. The pipeline is the device's, made once
// (`warm` ahead of the first cutaway).
import { HEADLIGHT } from '../../src/gpu/style'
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
}

const UNIFORM_BYTES = 64 + 16 * 5 + 16

export class FacesPass {
  readonly #device: GPUDevice
  readonly #atlas: Atlas
  readonly #format: GPUTextureFormat
  readonly #layouts: [GPUBindGroupLayout, GPUBindGroupLayout]
  readonly #uniform: GPUBuffer
  readonly #colormaps = new Map<ColormapName, GPUTexture>()
  readonly #groups = new WeakMap<PageTable, GPUBindGroup>()

  constructor(device: GPUDevice, atlas: Atlas, format: GPUTextureFormat) {
    this.#device = device
    this.#atlas = atlas
    this.#format = format
    this.#layouts = facesLayouts(device)
    this.#uniform = device.createBuffer({
      label: 'voxel faces',
      size: UNIFORM_BYTES,
      usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
    })
  }

  /** Compiles the pipeline of faces drawn into `format` ahead, off the frame's path. */
  static async warm(device: GPUDevice, format: GPUTextureFormat): Promise<void> {
    await renderPipelineAsync(device, facesDescriptor(device, format))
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

  /** Draws the faces of `frame.box` into `pass`, a pass of `ISO_SAMPLES` samples with depth. */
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
    f.set(
      table.minUm.map((m, a) => m + (dims[a] ?? 0) * table.voxelUm),
      28,
    )
    f.set(frame.toEye ?? [0, 0, 1], 32)
    f[36] = frame.range[0]
    f[37] = frame.range[1]
    f[38] = HEADLIGHT.ambient
    f[39] = HEADLIGHT.diffuse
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
  }

  destroy(): void {
    this.#uniform.destroy()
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

/** The faces' pipeline into targets of `format`: `ISO_SAMPLES` samples, `ISO_DEPTH` depth. */
function facesDescriptor(device: GPUDevice, format: GPUTextureFormat): GPURenderPipelineDescriptor {
  const module = shaderModule(device, { label: 'voxel faces', code: ATLAS_WGSL + facesCode })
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
