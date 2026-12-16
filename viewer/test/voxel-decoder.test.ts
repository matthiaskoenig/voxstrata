// The decoding workers' part (voxel/bricks/decoder.ts) on a store of the test's own: a brick's
// buffer given back (`recycle`) is the one the next brick is read into and handed on, moved; one
// not handed on (an absent chunk, an aborted or a failed read) is kept for the next; a read of a
// few voxels (a time course's) hands on their values only and keeps the brick; the vessels' lumen
// values of a field at a time are read and handed on, moved. And the
// metadata a worker gets (pool.ts `workerMeta`): no record of the run, no descriptions; the tags
// image's levels, whose bricks of uint8 or uint16 the worker decodes to float32 (a store of
// scripts/fixture-voxel.ts served over HTTP).
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { describe, expect, test } from 'vitest'
import { fixtureVoxel } from '../scripts/fixture-voxel'
import { serve } from '../scripts/serve'
import { decoder, RECYCLED_KEPT, type WorkerReply } from '../voxel/bricks/decoder'
import { workerMeta } from '../voxel/bricks/pool'
import { MASK_DOMAIN, MASK_IMAGE, MASK_LUMEN, type VoxelMeta } from '../voxel/store/meta'
import { openVoxelStore, type VoxelStore } from '../voxel/store/open'

const BRICK = 64 ** 3

const META = {
  href: 'test.zarr',
  grid: { minUm: [0, 0, 0], voxelUm: 10, dims: [64, 64, 64] },
  times: [0],
  fields: ['data', 'absent', 'fails', 'slow'].map((name) => ({
    name,
    kind: 'field',
    levels: [{ level: 0, shape: [1, 64, 64, 64], scaleUm: 10, ranges: [[0, 1]] }],
    info: { long_name: name },
  })),
  properties: [],
  mriLevel: null,
  vessels: false,
  provenance: { engine: { version: '0.1.0' } },
} as unknown as VoxelMeta

/** A store whose chunks are by their image's name: values, absent, a failure, or slow (abortable). */
function fakeStore(): VoxelStore {
  return {
    meta: META,
    chunk: (name, _level, _t, _brick, signal, into) => {
      if (name === 'absent') return Promise.resolve('absent')
      if (name === 'fails') return Promise.reject(new Error('the chunk does not decode'))
      if (name === 'slow')
        return new Promise((_, reject) => {
          if (signal?.aborted) reject(new Error('aborted'))
          signal?.addEventListener('abort', () => {
            reject(new Error('aborted'))
          })
        })
      return Promise.resolve((into ?? new Float32Array(BRICK)).fill(7))
    },
    // the lumen values of `data`'s pieces at each time; none of the other fields
    vesselValues: (field, t) =>
      Promise.resolve(field === 'data' ? Float32Array.of(t, t + 1, t + 2) : undefined),
  } as VoxelStore
}

function start() {
  const replies: { reply: WorkerReply; transfer: Transferable[] }[] = []
  const d = decoder(
    (reply, transfer = []) => replies.push({ reply, transfer }),
    () => Promise.resolve(fakeStore()),
  )
  void d.handle({ type: 'open', store: 0, source: 'test.zarr', meta: META })
  let id = 0
  const load = async (image: string) => {
    const request = { type: 'load', id: ++id, store: 0, image, level: 0, time: 0 } as const
    await d.handle({ ...request, brick: [0, 0, 0] })
    return replies.at(-1)
  }
  return { d, replies, load }
}

describe('the decoding workers', () => {
  test('the_vessels_lumen_values_are_read_and_handed_on_moved', async () => {
    const { d, replies } = start()
    await d.handle({ type: 'lumen', id: 41, store: 0, field: 'data', time: 2 })
    const got = replies.at(-1)
    const reply = got?.reply
    expect(reply && 'data' in reply ? [...reply.data] : undefined).toEqual([2, 3, 4])
    expect(got?.transfer.length).toBe(1)
    // a field whose values the store does not hold: none
    await d.handle({ type: 'lumen', id: 42, store: 0, field: 'absent', time: 0 })
    expect(replies.at(-1)?.reply).toEqual({ id: 42, absent: true })
  })

  test('a_brick_given_back_is_the_one_the_next_brick_is_read_into_and_moved', async () => {
    const { d, load } = start()
    const given = new Float32Array(BRICK)
    await d.handle({ type: 'recycle', brick: given })
    expect(d.kept()).toBe(1)
    const got = await load('data')
    const reply = got?.reply
    expect(reply && 'data' in reply && reply.data === given).toBe(true)
    expect(got?.transfer).toEqual([given.buffer])
    expect(given[0]).toBe(7)
    expect(d.kept()).toBe(0)
    // without one given back, a new brick
    const next = await load('data')
    expect(next?.reply && 'data' in next.reply && next.reply.data !== given).toBe(true)
  })

  test('a_buffer_not_handed_on_is_kept_absent_aborted_or_failed', async () => {
    const { d, replies, load } = start()
    const given = new Float32Array(BRICK)
    await d.handle({ type: 'recycle', brick: given })
    // absent: kept
    expect((await load('absent'))?.reply).toMatchObject({ absent: true })
    expect(d.kept()).toBe(1)
    // failed: kept, the error said
    const failed = (await load('fails'))?.reply
    expect(failed && 'error' in failed ? failed.error : '').toMatch(/decode/)
    expect(d.kept()).toBe(1)
    // aborted: kept, said aborted
    const slow = d.handle({
      type: 'load',
      id: 99,
      store: 0,
      image: 'slow',
      level: 0,
      time: 0,
      brick: [0, 0, 0],
    })
    expect(d.kept()).toBe(0)
    await d.handle({ type: 'abort', id: 99 })
    await slow
    expect(d.kept()).toBe(1)
    const aborted = replies.at(-1)?.reply
    expect(aborted && 'aborted' in aborted ? aborted.aborted : false).toBe(true)
    // the same buffer still, read into by the next brick
    const got = await load('data')
    expect(got?.reply && 'data' in got.reply && got.reply.data === given).toBe(true)
  })

  test('a_read_of_a_few_voxels_hands_on_their_values_only_and_keeps_the_brick', async () => {
    const { d, replies } = start()
    const given = new Float32Array(BRICK)
    await d.handle({ type: 'recycle', brick: given })
    const request = { type: 'load', id: 1, store: 0, level: 0, time: 0 } as const
    await d.handle({ ...request, image: 'data', brick: [0, 0, 0], at: [0, 5, BRICK - 1] })
    const got = replies.at(-1)
    const reply = got?.reply
    if (!reply || !('values' in reply)) throw new Error('no values')
    expect([...reply.values]).toEqual([7, 7, 7])
    expect(got.transfer).toEqual([reply.values.buffer])
    // the brick read into stays for the next read
    expect(d.kept()).toBe(1)
    // an absent brick is said as such
    await d.handle({ ...request, id: 2, image: 'absent', brick: [0, 0, 0], at: [0] })
    expect(replies.at(-1)?.reply).toEqual({ id: 2, absent: true })
  })

  test('a_worker_keeps_at_most_its_share_of_buffers', async () => {
    const { d } = start()
    for (let k = 0; k < RECYCLED_KEPT + 3; k++)
      await d.handle({ type: 'recycle', brick: new Float32Array(BRICK) })
    expect(d.kept()).toBe(RECYCLED_KEPT)
  })

  test('a_worker_decodes_the_mask_of_a_store_from_the_page_s_metadata', async () => {
    // the page's metadata, lean, is all the worker opens the store with: the voxels' mask read
    // and made there from the tags' and the domain's chunks, the bits of each voxel as float32
    const dir = await mkdtemp(join(tmpdir(), 'voxstrata-decoder-'))
    const served = await serve(dir)
    try {
      await fixtureVoxel(join(dir, 'tagged.zarr'), {
        grid: { minUm: [0, 0, 0], voxelUm: 10, dims: [16, 8, 4] },
        times: [0],
        fields: [{ name: 'S', levels: 1, value: () => 1 }],
        tags: {
          names: ['bead_a', 'bead_b'],
          kinds: ['region', 'region'],
          levels: 1,
          bits: (x, y, z) => (x === 3 && y === 4 && z === 1 ? 3 : 0),
        },
        domain: { inside: (x) => x >= 8, levels: 1 },
      })
      const url = `${served.url}tagged.zarr`
      const page = await openVoxelStore(url)
      const lean = workerMeta(page.meta)
      expect(lean.tags?.names).toEqual(['bead_a', 'bead_b'])
      const replies: WorkerReply[] = []
      const d = decoder((reply) => replies.push(reply))
      await d.handle({ type: 'open', store: 0, source: url, meta: lean })
      const request = { type: 'load', store: 0, image: MASK_IMAGE, level: 0, time: 0 } as const
      await d.handle({ ...request, id: 1, brick: [0, 0, 0] })
      const reply = replies.at(-1)
      if (!reply || !('data' in reply) || !(reply.data instanceof Float32Array)) {
        throw new Error(`no brick: ${JSON.stringify(reply)}`)
      }
      // a bead's voxel outside the domain is a lumen
      expect(reply.data[(1 * 64 + 4) * 64 + 3]).toBe(3 | MASK_LUMEN)
      expect(reply.data[(1 * 64 + 4) * 64 + 4]).toBe(0)
      expect(reply.data[(1 * 64 + 4) * 64 + 8]).toBe(MASK_DOMAIN)
    } finally {
      await served.close()
      await rm(dir, { recursive: true, force: true })
    }
  })

  test('a_worker_s_metadata_has_no_record_and_no_descriptions', () => {
    const lean = workerMeta(META)
    expect('provenance' in lean).toBe(false)
    expect(lean.fields.every((f) => !('info' in f))).toBe(true)
    expect(lean.fields.map((f) => f.levels)).toEqual(META.fields.map((f) => f.levels))
    expect(lean.grid).toEqual(META.grid)
  })
})
