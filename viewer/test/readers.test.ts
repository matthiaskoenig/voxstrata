// The readers by URL scheme (src/source/readers.ts): a registered scheme opens a store through its
// reader, on the page and in the decode pool's workers, with the built-in schemes unchanged.
import { readdir, readFile } from 'node:fs/promises'
import { join, relative } from 'node:path'
import * as zarr from 'zarrita'
import { afterAll, beforeAll, describe, expect, test } from 'vitest'
import { serve, type Served } from '../scripts/serve'
import { openResult } from '../src/source/open'
import { readerOf } from '../src/source/location'
import { readerFor, registerReader } from '../src/source/readers'
import { openVoxelSource } from '../src/source/voxel'
import type { VoxelSource } from '../src/source/types'
import { goldenDir } from './golden'
import { workers, type Read } from './decode-workers'

/** The files of `dir` by their path under it, read into memory. */
async function filesOf(dir: string): Promise<Map<string, Uint8Array>> {
  const files = new Map<string, Uint8Array>()
  const walk = async (at: string): Promise<void> => {
    for (const entry of await readdir(at, { withFileTypes: true })) {
      const path = join(at, entry.name)
      if (entry.isDirectory()) await walk(path)
      else files.set('/' + relative(dir, path), new Uint8Array(await readFile(path)))
    }
  }
  await walk(dir)
  return files
}

/** A reader over `files`, with the ranges a shard's index asks for. */
function memory(files: Map<string, Uint8Array>): zarr.AsyncReadable {
  return {
    get: (key) => Promise.resolve(files.get(key)),
    getRange: (key, range) => {
      const bytes = files.get(key)
      if (!bytes) return Promise.resolve(undefined)
      return Promise.resolve(
        'suffixLength' in range
          ? bytes.slice(bytes.length - range.suffixLength)
          : bytes.slice(range.offset, range.offset + range.length),
      )
    },
  }
}

const STORE = join(goldenDir('voxel-lobule'), 'result.zarr')
let server: Served
let files: Map<string, Uint8Array>

beforeAll(async () => {
  files = await filesOf(STORE)
  server = await serve(goldenDir('voxel-lobule'))
  registerReader('test-mem:', () => memory(files))
})
afterAll(async () => {
  await server.close()
})

/** The values of the first field of `source` along the diagonal of its grid, first time. */
async function diagonal(source: VoxelSource): Promise<number[]> {
  const { dims, minUm, voxelUm } = source.meta.grid
  const time = source.meta.times[0] ?? 0
  const key = source.layers().find((l) => l.kind === 'field')?.key
  if (!key) throw new Error('no field')
  const values: number[] = []
  for (let f = 0.05; f < 1; f += 0.1) {
    const um = minUm.map((m, i) => m + (dims[i] ?? 0) * f * voxelUm) as [number, number, number]
    values.push((await source.valueAt(key, time, um))?.value ?? NaN)
  }
  return values
}

/** The voxel source opened at `location`. */
async function voxel(location: string, reads: Read[]): Promise<VoxelSource> {
  // openResult tells the store by its root, through the registered reader
  expect((await openResult(location)).kind).toBe('voxel')
  return openVoxelSource(location, { workers: workers(reads) })
}

describe('the readers by URL scheme', () => {
  test('a_registered_scheme_opens_a_golden_store', async () => {
    const reads: Read[] = []
    const over = await voxel('test-mem://voxel-lobule', reads)
    const http = await voxel(`${server.url}result.zarr`, [])
    try {
      expect(over.meta.times).toEqual(http.meta.times)
      const a = await diagonal(over)
      expect(a.some(Number.isFinite)).toBe(true)
      // the bricks were decoded by the pool's workers
      expect(reads.length).toBeGreaterThan(0)
      expect(a).toEqual(await diagonal(http))
    } finally {
      over.close()
      http.close()
    }
  })

  test('the_built_in_schemes_are_unchanged', () => {
    expect(readerFor('https://example.org/a.zarr')).toBeUndefined()
    expect(readerFor('http://127.0.0.1:1/a.zarr')).toBeUndefined()
    expect(readerFor('a/relative.zarr')).toBeUndefined()
    expect(readerOf('https://example.org/a.zarr')).toMatchObject({
      href: 'https://example.org/a.zarr',
      url: true,
    })
    expect(readerOf('http://127.0.0.1:1/b.zarr').store).toBeInstanceOf(zarr.FetchStore)
    const readable = memory(files)
    expect(readerOf(readable)).toMatchObject({ store: readable, url: false })
    expect(readerOf('test-mem://x').store).not.toBeInstanceOf(zarr.FetchStore)
  })

  test('a_scheme_registers_once', () => {
    expect(() => {
      registerReader('test-mem:', () => memory(files))
    }).toThrow(/test-mem:/)
    expect(() => {
      registerReader('no-colon', () => memory(files))
    }).toThrow(/colon/)
  })
})
