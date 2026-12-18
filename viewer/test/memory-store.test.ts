// The store a run in the browser writes into (src/source/memory-store.ts): what is put is read back
// whole and by ranges, as zarrita asks for it.
import { describe, expect, test } from 'vitest'
import { MemoryStore, Outbox } from '../src/source/memory-store'

describe('the memory store', () => {
  test('get_and_ranges_read_what_was_put', async () => {
    const store = new MemoryStore()
    const bytes = Uint8Array.of(1, 2, 3, 4, 5, 6, 7, 8)
    store.put('/fields/S/c/0/0', bytes)
    // a key without its leading slash is the same file
    store.put('zarr.json', Uint8Array.of(9))
    expect(await store.get('/fields/S/c/0/0')).toEqual(bytes)
    expect(await store.get('/zarr.json')).toEqual(Uint8Array.of(9))
    expect(await store.getRange('/fields/S/c/0/0', { offset: 2, length: 3 })).toEqual(
      Uint8Array.of(3, 4, 5),
    )
    expect(await store.getRange('/fields/S/c/0/0', { suffixLength: 2 })).toEqual(
      Uint8Array.of(7, 8),
    )
    store.put('/fields/S/c/0/0', Uint8Array.of(0))
    expect(await store.get('/fields/S/c/0/0')).toEqual(Uint8Array.of(0))
    expect([...store].map(([key]) => key)).toEqual(['/fields/S/c/0/0', '/zarr.json'])
  })

  test('a_missing_key_is_undefined', async () => {
    const store = new MemoryStore()
    store.put('/a', Uint8Array.of(1))
    store.delete('/a')
    expect(await store.get('/a')).toBeUndefined()
    expect(await store.get('/b')).toBeUndefined()
    expect(await store.getRange('/b', { offset: 0, length: 1 })).toBeUndefined()
    expect(store.read('/a')).toBeUndefined()
  })

  test('an_outbox_moves_its_chunks_and_keeps_a_copy_of_what_it_reads_again', () => {
    const outbox = new Outbox((key) => key.endsWith('/zarr.json'))
    const chunk = new Float64Array([1, 2])
    const shared = new Float64Array([3, 4, 5, 6])
    outbox.put('/zarr.json', Uint8Array.of(7))
    outbox.put('/fields/S/c/0/0', new Uint8Array(chunk.buffer))
    // two views of one buffer: neither can move it alone
    outbox.put('/totals/a/c/0', new Uint8Array(shared.buffer, 0, 16))
    outbox.put('/totals/b/c/0', new Uint8Array(shared.buffer, 16, 16))
    const { message, transfer } = outbox.take()
    expect(message.type).toBe('chunks')
    const files = new Map(message.files)
    expect([...files.keys()]).toEqual([
      '/zarr.json',
      '/fields/S/c/0/0',
      '/totals/a/c/0',
      '/totals/b/c/0',
    ])
    expect(new Float64Array(files.get('/totals/b/c/0') ?? new ArrayBuffer(0))).toEqual(
      Float64Array.of(5, 6),
    )
    // every buffer of the message is moved, the chunk's own without a copy
    expect(transfer).toHaveLength(4)
    expect(files.get('/fields/S/c/0/0')).toBe(chunk.buffer)
    // the chunk left the outbox; the metadata stays to be read again
    expect(outbox.read('/fields/S/c/0/0')).toBeUndefined()
    expect(outbox.read('/zarr.json')).toEqual(Uint8Array.of(7))
    expect(outbox.take().message.files).toEqual([])
  })

  test('a_buffer_a_kept_file_holds_is_never_moved', () => {
    const outbox = new Outbox((key) => key.endsWith('/zarr.json'))
    const bytes = Uint8Array.of(1, 2, 3)
    // a chunk whose bytes are those of a file the outbox keeps (put before, or in this batch)
    outbox.put('/a/zarr.json', bytes)
    outbox.take()
    outbox.put('/a/c/0', bytes)
    outbox.put('/b/c/0', Uint8Array.of(4))
    outbox.put('/b/zarr.json', outbox.read('/b/c/0') ?? new Uint8Array())
    const { transfer } = outbox.take()
    expect(transfer).not.toContain(bytes.buffer)
    expect(transfer).not.toContain(outbox.read('/b/zarr.json')?.buffer)
    // moved, the buffers would be detached: the kept files read as they were
    structuredClone(transfer, { transfer })
    expect(outbox.read('/a/zarr.json')).toEqual(Uint8Array.of(1, 2, 3))
    expect(outbox.read('/b/zarr.json')).toEqual(Uint8Array.of(4))
  })
})
