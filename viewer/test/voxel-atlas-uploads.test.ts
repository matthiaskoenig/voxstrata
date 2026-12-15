// The atlas's uploads (voxel/gpu/atlas.ts) on a device of the test's own: a brick goes through a
// staging buffer mapped in the page and is copied to its slot when the frame's uploads are
// flushed, never through `queue.writeTexture` (whose copy through Chromium's transfer buffer held
// the page up to 19 ms a brick when the GPU process fell behind); with every staging buffer on its
// way back from the GPU, a brick waits for a later frame instead of the frame waiting for it.
import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { Atlas, NOT_RESIDENT, PageTable } from '../voxel/gpu/atlas'

const BRICK_VALUES = 64 ** 3

interface FakeBuffer {
  label: string
  usage: number
  state: 'mapped' | 'unmapped' | 'pending'
  range: ArrayBuffer
  getMappedRange(): ArrayBuffer
  unmap(): void
  mapAsync(mode: number): Promise<void>
  destroy(): void
}

interface Copy {
  buffer: FakeBuffer
  values: Float32Array
  origin: number[]
}

function fakeDevice() {
  const staging: FakeBuffer[] = []
  /** The staging buffers asked to map again, in order. */
  const mapping: { buffer: FakeBuffer; done: () => void; fail: () => void }[] = []
  const submits: Copy[][] = []
  const device = {
    limits: { maxBufferSize: 2 ** 32 },
    pushErrorScope: () => undefined,
    popErrorScope: () => Promise.resolve(null),
    createTexture: () => ({ destroy: () => undefined, createView: () => ({}) }),
    createBuffer: (d: {
      label?: string
      size: number
      usage: number
      mappedAtCreation?: boolean
    }) => {
      const b: FakeBuffer = {
        label: d.label ?? '',
        usage: d.usage,
        state: d.mappedAtCreation === true ? 'mapped' : 'unmapped',
        range: new ArrayBuffer(d.size),
        getMappedRange() {
          if (this.state !== 'mapped') throw new Error(`${this.label} is not mapped`)
          return this.range
        },
        unmap() {
          this.state = 'unmapped'
        },
        mapAsync() {
          if (this.state !== 'unmapped') throw new Error(`${this.label} maps twice`)
          this.state = 'pending'
          return new Promise<void>((resolve, reject) => {
            mapping.push({
              buffer: this,
              done: () => {
                this.state = 'mapped'
                resolve()
              },
              fail: () => {
                this.state = 'unmapped'
                reject(new Error('AbortError: the buffer was destroyed'))
              },
            })
          })
        },
        destroy: () => undefined,
      }
      if (d.usage & GPUBufferUsage.MAP_WRITE) staging.push(b)
      return b
    },
    createCommandEncoder: () => {
      const copies: Copy[] = []
      return {
        copyBufferToTexture: (
          src: { buffer: FakeBuffer; bytesPerRow: number; rowsPerImage: number },
          dst: { origin: number[] },
          size: number[],
        ) => {
          expect(src.buffer.state).toBe('unmapped')
          expect([src.bytesPerRow, src.rowsPerImage, ...size]).toEqual([256, 64, 64, 64, 64])
          copies.push({
            buffer: src.buffer,
            values: new Float32Array(src.buffer.range.slice(0)),
            origin: dst.origin,
          })
        },
        finish: () => copies,
      }
    },
    queue: {
      submit: (buffers: Copy[][]) => {
        submits.push(...buffers)
      },
      writeBuffer: () => undefined,
      // no writeTexture: an upload through it fails here
    },
  }
  return { device: device as unknown as GPUDevice, staging, mapping, submits }
}

/** A brick of `value` everywhere. */
const brick = (value: number) => new Float32Array(BRICK_VALUES).fill(value)

/** Lets the promises settled so far run their callbacks. */
const settle = () => new Promise((done) => setTimeout(done, 0))

beforeEach(() => {
  vi.stubGlobal('GPUBufferUsage', {
    MAP_WRITE: 2,
    COPY_SRC: 4,
    COPY_DST: 8,
    UNIFORM: 64,
    STORAGE: 128,
  })
  vi.stubGlobal('GPUTextureUsage', { COPY_DST: 2, TEXTURE_BINDING: 4 })
  vi.stubGlobal('GPUMapMode', { READ: 1, WRITE: 2 })
})
afterEach(() => {
  vi.unstubAllGlobals()
})

describe("the atlas's uploads", () => {
  test('a_brick_goes_through_a_mapped_staging_buffer_and_is_copied_at_the_flush', async () => {
    const { device, mapping, submits } = fakeDevice()
    // 4 slots, along x: slot k at x 64 k
    const atlas = await Atlas.create(device, 4 * 1024 ** 2)
    const table = new PageTable(device, 't', [{ dims: [128, 64, 64] }], [0, 0, 0], 1)
    expect(atlas.upload(table, 0, [1, 0, 0], brick(7), 1)).toBe('put')
    const slot = table.get(0, [1, 0, 0])
    expect(slot).not.toBe(NOT_RESIDENT)
    // nothing goes to the GPU before the flush
    expect(submits).toEqual([])
    atlas.flush()
    expect(submits).toHaveLength(1)
    const [copy] = submits[0] ?? []
    expect(submits[0]).toHaveLength(1)
    expect(copy?.values.every((v) => v === 7)).toBe(true)
    expect(copy?.origin).toEqual([
      (slot % atlas.axes[0]) * 64,
      (Math.floor(slot / atlas.axes[0]) % atlas.axes[1]) * 64,
      Math.floor(slot / (atlas.axes[0] * atlas.axes[1])) * 64,
    ])
    // the staging buffer maps again for a later brick
    expect(mapping.map((m) => m.buffer)).toEqual([copy?.buffer])
    // a flush with nothing put submits nothing
    atlas.flush()
    expect(submits).toHaveLength(1)
  })

  test('the_staging_buffers_are_made_as_bricks_need_them', async () => {
    const { device, staging, mapping } = fakeDevice()
    // making 32 mapped buffers at once took 33 to 53 ms of the engine's start (hu-gpu)
    const atlas = await Atlas.create(device, 4 * 1024 ** 2)
    expect(staging).toHaveLength(0)
    const table = new PageTable(device, 't', [{ dims: [256, 64, 64] }], [0, 0, 0], 1)
    expect(atlas.upload(table, 0, [0, 0, 0], brick(1), 1)).toBe('put')
    expect(staging).toHaveLength(1)
    expect(atlas.upload(table, 0, [1, 0, 0], brick(2), 1)).toBe('put')
    expect(staging).toHaveLength(2)
    atlas.flush()
    for (const m of mapping) m.done()
    await settle()
    // the two back from the GPU serve the next bricks: none made
    expect(atlas.upload(table, 0, [2, 0, 0], brick(3), 2)).toBe('put')
    expect(atlas.upload(table, 0, [3, 0, 0], brick(4), 2)).toBe('put')
    expect(staging).toHaveLength(2)
  })

  test('the_bricks_of_a_frame_go_in_one_submit', async () => {
    const { device, submits } = fakeDevice()
    const atlas = await Atlas.create(device, 4 * 1024 ** 2)
    const table = new PageTable(device, 't', [{ dims: [256, 64, 64] }], [0, 0, 0], 1)
    for (const x of [0, 1, 2]) expect(atlas.upload(table, 0, [x, 0, 0], brick(x), 1)).toBe('put')
    atlas.flush()
    expect(submits).toHaveLength(1)
    expect(submits[0]?.map((c) => c.values[0])).toEqual([0, 1, 2])
    expect(new Set(submits[0]?.map((c) => c.buffer)).size).toBe(3)
  })

  test('with_every_staging_buffer_on_its_way_a_brick_waits_and_evicts_nothing', async () => {
    const { device, staging, mapping, submits } = fakeDevice()
    // 2 slots: 2 staging buffers at most (never more than the atlas holds)
    const atlas = await Atlas.create(device, 2 * 1024 ** 2)
    const table = new PageTable(device, 't', [{ dims: [192, 64, 64] }], [0, 0, 0], 1)
    expect(atlas.upload(table, 0, [0, 0, 0], brick(1), 1)).toBe('put')
    expect(atlas.upload(table, 0, [1, 0, 0], brick(2), 1)).toBe('put')
    atlas.flush()
    // both staging buffers wait for the GPU's copies: the next brick waits (no third buffer
    // made), and the bricks resident keep their slots
    expect(atlas.upload(table, 0, [2, 0, 0], brick(3), 2)).toBe('staging')
    expect(staging).toHaveLength(2)
    expect(table.get(0, [2, 0, 0])).toBe(NOT_RESIDENT)
    expect(atlas.has(table, 0, [0, 0, 0]) && atlas.has(table, 0, [1, 0, 0])).toBe(true)
    // one comes back: the brick goes, in place of the least recently drawn
    mapping[0]?.done()
    await settle()
    expect(atlas.upload(table, 0, [2, 0, 0], brick(3), 2)).toBe('put')
    expect(atlas.has(table, 0, [0, 0, 0])).toBe(false)
    atlas.flush()
    expect(submits[1]?.map((c) => c.values[0])).toEqual([3])
  })

  test('a_staging_buffer_of_a_destroyed_atlas_is_not_taken_again', async () => {
    const { device, mapping } = fakeDevice()
    const atlas = await Atlas.create(device, 1024 ** 2)
    const table = new PageTable(device, 't', [{ dims: [64, 64, 64] }], [0, 0, 0], 1)
    expect(atlas.upload(table, 0, [0, 0, 0], brick(1), 1)).toBe('put')
    atlas.flush()
    atlas.destroy()
    mapping[0]?.done()
    await settle()
    expect(atlas.upload(table, 0, [0, 0, 0], brick(1), 2)).toBe('staging')
  })

  test('a_full_atlas_takes_no_staging_buffer', async () => {
    const { device, mapping, submits } = fakeDevice()
    // 2 slots, 2 staging buffers
    const atlas = await Atlas.create(device, 2 * 1024 ** 2)
    const table = new PageTable(device, 't', [{ dims: [192, 64, 64] }], [0, 0, 0], 1)
    expect(atlas.upload(table, 0, [0, 0, 0], brick(1), 1)).toBe('put')
    atlas.flush()
    mapping[0]?.done()
    await settle()
    // two staging buffers free again, one slot free: the brick drawn in frame 2 takes it; the
    // first brick is drawn in frame 2 too
    expect(atlas.upload(table, 0, [1, 0, 0], brick(2), 2)).toBe('put')
    atlas.touch(table, 0, [0, 0, 0], 2)
    // both slots drawn in frame 2: full; the one staging buffer left stays free
    expect(atlas.upload(table, 0, [2, 0, 0], brick(3), 2)).toBe('full')
    expect(table.get(0, [2, 0, 0])).toBe(NOT_RESIDENT)
    expect(atlas.upload(table, 0, [2, 0, 0], brick(3), 3)).toBe('put')
    atlas.flush()
    expect(submits[1]?.map((c) => c.values[0])).toEqual([2, 3])
  })

  test('a_brick_of_the_wrong_length_is_an_error_that_takes_nothing', async () => {
    const { device, submits } = fakeDevice()
    const atlas = await Atlas.create(device, 2 * 1024 ** 2)
    const table = new PageTable(device, 't', [{ dims: [128, 64, 64] }], [0, 0, 0], 1)
    for (const n of [BRICK_VALUES + 1, BRICK_VALUES - 64]) {
      expect(() => atlas.upload(table, 0, [0, 0, 0], new Float32Array(n), 1)).toThrow(/64\^3/)
      expect(table.get(0, [0, 0, 0])).toBe(NOT_RESIDENT)
      expect(atlas.has(table, 0, [0, 0, 0])).toBe(false)
    }
    // both staging buffers and both slots still there
    expect(atlas.upload(table, 0, [0, 0, 0], brick(1), 1)).toBe('put')
    expect(atlas.upload(table, 0, [1, 0, 0], brick(2), 1)).toBe('put')
    atlas.flush()
    expect(submits[0]?.map((c) => c.values[0])).toEqual([1, 2])
  })

  test('a_map_that_fails_leaves_its_buffer_out_and_no_rejection_unhandled', async () => {
    const unhandled: unknown[] = []
    const seen = (reason: unknown) => unhandled.push(reason)
    process.on('unhandledRejection', seen)
    try {
      const { device, mapping } = fakeDevice()
      const atlas = await Atlas.create(device, 1024 ** 2)
      const table = new PageTable(device, 't', [{ dims: [64, 64, 64] }], [0, 0, 0], 1)
      expect(atlas.upload(table, 0, [0, 0, 0], brick(1), 1)).toBe('put')
      atlas.flush()
      // the device lost (or the atlas destroyed) while the buffer maps again
      mapping[0]?.fail()
      await settle()
      await settle()
      expect(unhandled).toEqual([])
      expect(atlas.upload(table, 0, [0, 0, 0], brick(1), 2)).toBe('staging')
    } finally {
      process.off('unhandledRejection', seen)
    }
  })

  test('two_frames_writing_one_slot_copy_in_frame_order', async () => {
    const { device, mapping, submits } = fakeDevice()
    // one slot: frame 2's brick takes frame 1's slot
    const atlas = await Atlas.create(device, 1024 ** 2)
    const table = new PageTable(device, 't', [{ dims: [128, 64, 64] }], [0, 0, 0], 1)
    expect(atlas.upload(table, 0, [0, 0, 0], brick(1), 1)).toBe('put')
    atlas.flush()
    mapping[0]?.done()
    await settle()
    expect(atlas.upload(table, 0, [1, 0, 0], brick(2), 2)).toBe('put')
    atlas.flush()
    expect(table.get(0, [0, 0, 0])).toBe(NOT_RESIDENT)
    expect(table.get(0, [1, 0, 0])).toBe(0)
    // one submit a frame, in frame order, to the same origin: the newer values land last
    expect(submits.map((s) => s.map((c) => [c.values[0], ...c.origin]))).toEqual([
      [[1, 0, 0, 0]],
      [[2, 0, 0, 0]],
    ])
  })

  test('a_brick_already_in_the_atlas_goes_again_to_its_own_slot', async () => {
    const { device, mapping, submits } = fakeDevice()
    const atlas = await Atlas.create(device, 2 * 1024 ** 2)
    const table = new PageTable(device, 't', [{ dims: [128, 64, 64] }], [0, 0, 0], 1)
    expect(atlas.upload(table, 0, [1, 0, 0], brick(1), 1)).toBe('put')
    const slot = table.get(0, [1, 0, 0])
    atlas.flush()
    mapping[0]?.done()
    await settle()
    expect(atlas.upload(table, 0, [1, 0, 0], brick(5), 2)).toBe('put')
    atlas.flush()
    expect(table.get(0, [1, 0, 0])).toBe(slot)
    expect(atlas.used).toBe(1)
    expect(submits.map((s) => s.map((c) => c.values[0]))).toEqual([[1], [5]])
    expect(submits[1]?.[0]?.origin).toEqual(submits[0]?.[0]?.origin)
  })
})
