// The atlas: one r32float 3D texture of a fixed budget holding 64^3 bricks of any store, image,
// level and time, and per (store, image, time) a page table telling the shaders which slot holds
// which brick (shaders/atlas.wgsl). A brick evicted to make room clears its entry, so the shaders
// fall back to a coarser level; nothing in the atlas grows with the stores. A brick goes to the
// GPU through a staging buffer mapped in the page (see `Atlas.upload`).
import { bindGroupLayout } from '../../src/gpu/compiled'
import { BRICK, MAX_CATEGORIES, type VoxelDisplay } from '../store/meta'
import { BRICK_BYTES, SlotAllocator, slotLayout } from './slots'
import atlasCode from './shaders/atlas.wgsl?raw'

export const NOT_RESIDENT = 0xffffffff
export const ABSENT = 0xfffffffe
/** The levels a table holds at most (the uniform's array). */
export const MAX_LEVELS = 12
/**
 * The atlas's staging buffers at most, a brick each (never more than its slots): the bricks a
 * frame can upload while the GPU copies those of the frames before. They are made as bricks need
 * them, not with the atlas: 32 at once took 33 to 53 ms of the engine's start.
 */
export const STAGING_BRICKS = 32
/**
 * What `Atlas.upload` did with a brick: `'put'`, or why it waits for a later frame: `'staging'`
 * (every staging buffer is still in use by the GPU) or `'full'` (every slot holds a brick drawn in
 * the frame).
 */
export type Upload = 'put' | 'staging' | 'full'
/** The bytes of the uniform `VoxelTable`. */
const TABLE_UNIFORM_BYTES = 32 + 16 * MAX_LEVELS + 16 + 16 * MAX_CATEGORIES

/** The WGSL every pass that samples the atlas includes. */
export const ATLAS_WGSL = atlasCode

export interface TableLevel {
  /** The level's voxels along x, y and z. */
  dims: [number, number, number]
}

export class PageTable {
  readonly key: string
  readonly levels: {
    offset: number
    bricks: [number, number, number]
    dims: [number, number, number]
  }[]
  readonly entries: Uint32Array<ArrayBuffer>
  readonly buffer: GPUBuffer
  readonly uniform: GPUBuffer
  readonly minUm: [number, number, number]
  readonly voxelUm: number
  #dirty = true
  /** The finest level the last view drawing the table asked for. */
  #finest = 0

  constructor(
    device: GPUDevice,
    key: string,
    levels: TableLevel[],
    minUm: [number, number, number],
    voxelUm: number,
    private readonly display?: VoxelDisplay,
  ) {
    if (levels.length > MAX_LEVELS)
      throw new Error(`a table holds at most ${String(MAX_LEVELS)} levels`)
    this.key = key
    this.minUm = minUm
    this.voxelUm = voxelUm
    let offset = 0
    this.levels = levels.map((l) => {
      const bricks = l.dims.map((d) => Math.ceil(d / BRICK)) as [number, number, number]
      const level = { offset, bricks, dims: l.dims }
      offset += bricks[0] * bricks[1] * bricks[2]
      return level
    })
    this.entries = new Uint32Array(Math.max(1, offset)).fill(NOT_RESIDENT)
    this.buffer = device.createBuffer({
      label: `voxel pages ${key}`,
      size: this.entries.byteLength,
      usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST,
    })
    this.uniform = device.createBuffer({
      label: `voxel table ${key}`,
      size: TABLE_UNIFORM_BYTES,
      usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
    })
  }

  index(level: number, brick: [number, number, number]): number {
    const l = this.levels[level]
    if (!l) return -1
    const [bx, by, bz] = l.bricks
    const [x, y, z] = brick
    if (x < 0 || y < 0 || z < 0 || x >= bx || y >= by || z >= bz) return -1
    return l.offset + x + bx * (y + by * z)
  }

  set(level: number, brick: [number, number, number], entry: number): void {
    const i = this.index(level, brick)
    if (i < 0) return
    this.entries[i] = entry
    this.#dirty = true
  }

  get(level: number, brick: [number, number, number]): number {
    const i = this.index(level, brick)
    return i < 0 ? NOT_RESIDENT : (this.entries[i] ?? NOT_RESIDENT)
  }

  /**
   * Writes the entries and the uniform as they are, the finest level the last view asked for kept
   * (a pass that reads levels of its own, the iso-surfaces' and the flow's, so never changes what
   * the panels draw).
   */
  syncKeeping(device: GPUDevice, slotsX: number, slotsY: number): void {
    this.sync(device, this.#finest, slotsX, slotsY)
  }

  /** The finest level the last view drawing the table asked for. */
  get finest(): number {
    return this.#finest
  }

  /** Writes the entries and the uniform for a view drawing levels from `finest` on. */
  sync(device: GPUDevice, finest: number, slotsX: number, slotsY: number): void {
    this.#finest = finest
    if (this.#dirty) {
      device.queue.writeBuffer(this.buffer, 0, this.entries)
      this.#dirty = false
    }
    const data = new ArrayBuffer(TABLE_UNIFORM_BYTES)
    const f = new Float32Array(data)
    const u = new Uint32Array(data)
    f.set(this.minUm, 0)
    f[3] = this.voxelUm
    u[4] = this.levels.length
    u[5] = Math.min(Math.max(0, finest), Math.max(0, this.levels.length - 1))
    u[6] = slotsX
    u[7] = slotsY
    this.levels.forEach((l, k) => {
      u.set([l.dims[0], l.dims[1], l.dims[2], l.offset], 8 + 4 * k)
    })
    const offset = 8 + 4 * MAX_LEVELS
    const categories = this.display?.categories
    u[offset] = categories?.length ?? 0
    u[offset + 1] = categories || this.display?.nearest ? 1 : 0
    categories?.forEach(({ color, hidden }, i) => {
      const rgb = parseInt(color.slice(1), 16)
      f.set(
        [(rgb >> 16) / 255, ((rgb >> 8) & 255) / 255, (rgb & 255) / 255, hidden ? 0 : 1],
        offset + 4 + 4 * i,
      )
    })
    device.queue.writeBuffer(this.uniform, 0, data)
  }

  destroy(): void {
    this.buffer.destroy()
    this.uniform.destroy()
  }
}

export class Atlas {
  readonly device: GPUDevice
  readonly texture: GPUTexture
  readonly axes: [number, number, number]
  readonly #slots: SlotAllocator
  /** Which table entry a slot's brick fills. */
  readonly #owners = new Map<
    string,
    { table: PageTable; level: number; brick: [number, number, number] }
  >()
  /** Every staging buffer made, mapped or on its way back from the GPU. */
  readonly #staging: GPUBuffer[] = []
  /** The staging buffers the atlas makes at most. */
  readonly #stagingMost: number
  /** The staging buffers mapped in the page, free for a brick. */
  readonly #free: GPUBuffer[] = []
  /** The bricks put since the last flush: their staging buffers and their slots' origins. */
  #pending: { buffer: GPUBuffer; origin: [number, number, number] }[] = []
  #destroyed = false

  private constructor(device: GPUDevice, texture: GPUTexture, axes: [number, number, number]) {
    this.device = device
    this.texture = texture
    this.axes = axes
    this.#slots = new SlotAllocator(axes[0] * axes[1] * axes[2])
    this.#stagingMost = Math.min(STAGING_BRICKS, this.#slots.slots)
  }

  /** A staging buffer mapped in the page: a free one, else a new one while fewer are made. */
  #stagingBuffer(): GPUBuffer | undefined {
    const free = this.#free.at(-1)
    if (free || this.#destroyed || this.#staging.length >= this.#stagingMost) return free
    const buffer = this.device.createBuffer({
      label: `voxel atlas staging ${String(this.#staging.length)}`,
      size: BRICK_BYTES,
      usage: GPUBufferUsage.MAP_WRITE | GPUBufferUsage.COPY_SRC,
      mappedAtCreation: true,
    })
    this.#staging.push(buffer)
    this.#free.push(buffer)
    return buffer
  }

  /**
   * An atlas of at most `budgetBytes`: where the GPU refuses the texture (out of memory), the
   * largest half of the budget it accepts, down to one brick.
   */
  static async create(device: GPUDevice, budgetBytes: number): Promise<Atlas> {
    let budget = atlasBudget(budgetBytes, device.limits).bytes
    for (;;) {
      const { axes } = slotLayout(budget)
      device.pushErrorScope('out-of-memory')
      device.pushErrorScope('validation')
      const texture = device.createTexture({
        label: 'voxel atlas',
        dimension: '3d',
        format: 'r32float',
        size: [axes[0] * BRICK, axes[1] * BRICK, axes[2] * BRICK],
        usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST,
      })
      const invalid = await device.popErrorScope()
      const oom = await device.popErrorScope()
      const slots = axes[0] * axes[1] * axes[2]
      if (!invalid && !oom) return new Atlas(device, texture, axes)
      texture.destroy()
      if (slots <= 1)
        throw new Error(`the GPU refuses an atlas of one brick: ${(invalid ?? oom)?.message ?? ''}`)
      budget = (slots * BRICK ** 3 * 4) / 2
    }
  }

  get slots(): number {
    return this.#slots.slots
  }

  get used(): number {
    return this.#slots.used
  }

  /** The bytes the atlas holds on the GPU (its texture). */
  get bytes(): number {
    return this.slots * BRICK ** 3 * 4
  }

  static id(table: PageTable, level: number, brick: [number, number, number]): string {
    return `${table.key}/${String(level)}/${brick.join(',')}`
  }

  has(table: PageTable, level: number, brick: [number, number, number]): boolean {
    return this.#slots.has(Atlas.id(table, level, brick))
  }

  /**
   * Puts a brick in the atlas (`'absent'`: marks it absent, no slot), drawn in `frame`. Its values
   * go to a staging buffer mapped in the page, and to its slot at `flush`; not through
   * `queue.writeTexture`, whose copy through Chromium's command buffer could hold the page up.
   * A brick that finds no staging buffer or no slot waits for a later frame (`Upload`): the frame
   * never waits for the GPU. A brick of other than 64^3 values is an error that takes nothing.
   */
  upload(
    table: PageTable,
    level: number,
    brick: [number, number, number],
    data: Float32Array | 'absent',
    frame: number,
  ): Upload {
    if (data === 'absent') {
      table.set(level, brick, ABSENT)
      return 'put'
    }
    // the engine gives a brick's buffer back to the decoding workers once uploaded (moved, empty
    // here after): one read again would upload nothing
    if (data.byteLength === 0) {
      throw new Error('a brick given back to the decoding workers is uploaded again')
    }
    if (data.length !== BRICK ** 3) {
      throw new Error(`a brick of ${String(data.length)} values, not 64^3`)
    }
    const buffer = this.#stagingBuffer()
    if (!buffer) return 'staging'
    const id = Atlas.id(table, level, brick)
    const { slot, evicted } = this.#slots.acquire(id, frame)
    if (slot < 0) return 'full'
    this.#free.pop()
    if (evicted !== undefined) {
      const owner = this.#owners.get(evicted)
      this.#owners.delete(evicted)
      owner?.table.set(owner.level, owner.brick, NOT_RESIDENT)
    }
    this.#owners.set(id, { table, level, brick })
    const [sx, sy] = this.axes
    const origin: [number, number, number] = [
      (slot % sx) * BRICK,
      (Math.floor(slot / sx) % sy) * BRICK,
      Math.floor(slot / (sx * sy)) * BRICK,
    ]
    new Float32Array(buffer.getMappedRange()).set(data)
    this.#pending.push({ buffer, origin })
    table.set(level, brick, slot)
    return 'put'
  }

  /**
   * Copies the bricks put since the last flush to their slots, in one submit before anything that
   * draws them (the engine flushes after a frame's uploads); their staging buffers map again
   * meanwhile, free once the GPU has copied them.
   */
  flush(): void {
    if (this.#pending.length === 0) return
    const encoder = this.device.createCommandEncoder({ label: 'voxel atlas uploads' })
    for (const { buffer, origin } of this.#pending) {
      buffer.unmap()
      encoder.copyBufferToTexture(
        { buffer, bytesPerRow: BRICK * 4, rowsPerImage: BRICK },
        { texture: this.texture, origin },
        [BRICK, BRICK, BRICK],
      )
    }
    this.device.queue.submit([encoder.finish()])
    for (const { buffer } of this.#pending) {
      buffer.mapAsync(GPUMapMode.WRITE).then(
        () => {
          if (!this.#destroyed) this.#free.push(buffer)
        },
        // the atlas destroyed or the device lost: the buffer is gone
        () => undefined,
      )
    }
    this.#pending = []
  }

  /** Marks a resident brick drawn in `frame`. */
  touch(table: PageTable, level: number, brick: [number, number, number], frame: number): void {
    this.#slots.touch(Atlas.id(table, level, brick), frame)
  }

  /** Frees every brick of `table` (its time is no longer shown). */
  dropTable(table: PageTable): void {
    for (const [id, owner] of this.#owners) {
      if (owner.table === table) {
        this.#owners.delete(id)
        this.#slots.release(id)
      }
    }
    table.destroy()
  }

  /** The bind group layout of group 1 every atlas-sampling pass uses. */
  static layout(device: GPUDevice, visibility: number): GPUBindGroupLayout {
    return bindGroupLayout(device, {
      label: 'voxel atlas',
      entries: [
        {
          binding: 0,
          visibility,
          texture: { sampleType: 'unfilterable-float', viewDimension: '3d' },
        },
        { binding: 1, visibility, buffer: { type: 'read-only-storage' } },
        { binding: 2, visibility, buffer: { type: 'uniform' } },
      ],
    })
  }

  /**
   * The layout of a second table of a pass (its pages and uniform, the atlas's texture bound with
   * the first, `layout`): a tag outline's field (tags-style.ts).
   */
  static tableLayout(device: GPUDevice, visibility: number): GPUBindGroupLayout {
    return bindGroupLayout(device, {
      label: 'voxel atlas table',
      entries: [
        { binding: 0, visibility, buffer: { type: 'read-only-storage' } },
        { binding: 1, visibility, buffer: { type: 'uniform' } },
      ],
    })
  }

  /** The bind group of `table` as a second table of a pass (`tableLayout`). */
  tableBindGroup(layout: GPUBindGroupLayout, table: PageTable): GPUBindGroup {
    return this.device.createBindGroup({
      label: `voxel atlas table ${table.key}`,
      layout,
      entries: [
        { binding: 0, resource: { buffer: table.buffer } },
        { binding: 1, resource: { buffer: table.uniform } },
      ],
    })
  }

  bindGroup(layout: GPUBindGroupLayout, table: PageTable): GPUBindGroup {
    return this.device.createBindGroup({
      label: `voxel atlas ${table.key}`,
      layout,
      entries: [
        { binding: 0, resource: this.texture.createView() },
        { binding: 1, resource: { buffer: table.buffer } },
        { binding: 2, resource: { buffer: table.uniform } },
      ],
    })
  }

  destroy(): void {
    this.#destroyed = true
    this.#free.length = 0
    this.#pending = []
    for (const buffer of this.#staging) buffer.destroy()
    this.texture.destroy()
  }
}

/**
 * The atlas's budget of `bytes` on a device of `limits`: at most its largest buffer (clearing the
 * atlas takes a buffer of its size; past it the GPU was lost), with a note where it is cut.
 */
export function atlasBudget(
  bytes: number,
  limits: Pick<GPUSupportedLimits, 'maxBufferSize'>,
): { bytes: number; note: string } {
  if (bytes <= limits.maxBufferSize) return { bytes, note: '' }
  const mib = (b: number) => String(Math.floor(b / 1024 ** 2))
  return {
    bytes: limits.maxBufferSize,
    note: `the GPU holds an atlas of at most ${mib(limits.maxBufferSize)} MiB: ?budget=${mib(bytes)} taken as ${mib(limits.maxBufferSize)}`,
  }
}
