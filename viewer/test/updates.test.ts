import { afterEach, describe, expect, test, vi } from 'vitest'
import type { RequestFetch } from '../src/source/index-fetch'
import type { ResultSource } from '../src/source/types'
import {
  pollUpdates,
  serverOf,
  serverUpdates,
  updatesFor,
  type ServerRef,
  type Update,
  type Updates,
} from '../src/source/updates'
import { entryAt, runOf, startServer, type ApiKind, type SseServer } from './sse-server'

const plain: RequestFetch = (request) => fetch(request)
const FAST = [1, 2]

/** A source with `written` output times of `times` whose reads are counted. */
function fake(written: number, times = 5, href = 'http://x/') {
  const state = { written, complete: false, refreshes: 0 }
  const source = {
    kind: 'store',
    href,
    times: new Float64Array(times),
    written: () => state.written,
    get meta() {
      return { complete: state.complete }
    },
    refresh: () => {
      state.refreshes++
      return Promise.resolve()
    },
  } as unknown as ResultSource
  return { source, state }
}

/** The updates `u` told, in order. */
function collect(u: Updates): Update[] {
  const got: Update[] = []
  u.subscribe((x) => got.push(x))
  return got
}

async function until(done: () => boolean, ms = 2000): Promise<void> {
  await vi.waitFor(
    () => {
      if (!done()) throw new Error('not yet')
    },
    { timeout: ms, interval: 2 },
  )
}

const servers: SseServer[] = []
const open: Updates[] = []
async function server(api: ApiKind = 'serve', first = entryAt('aaaaaaaaaaaa', 1)) {
  const s = await startServer(api, first)
  servers.push(s)
  return s
}
function track<T extends Updates>(u: T): T {
  open.push(u)
  return u
}
afterEach(async () => {
  for (const u of open.splice(0)) u.close()
  await Promise.all(servers.splice(0).map((s) => s.close()))
})

function refOf(s: SseServer, generation: string | null = 'aaaaaaaaaaaa'): ServerRef {
  return generation
    ? { base: s.base, store: 'lobule', generation }
    : { base: s.base, store: 'lobule' }
}

describe('server updates', () => {
  test('a_server_store_follows_its_events', async () => {
    const s = await server()
    const { source, state } = fake(1)
    const got = collect(track(serverUpdates(refOf(s), source, plain, { delays: FAST })))
    // the snapshot of the connect is read once
    await until(() => state.refreshes === 1)
    s.announce({ written: 2 })
    await until(() => got.length > 0, 200)
    expect(got).toEqual([{ written: 2, state: 'running' }])
    expect(state.refreshes).toBe(2)
  })

  test('server_updates_reconnect_and_catch_up', async () => {
    const s = await server()
    const { source } = fake(1)
    const got = collect(track(serverUpdates(refOf(s), source, plain, { delays: FAST })))
    await until(() => s.streams() === 1)
    s.announce({ written: 2 })
    await until(() => got.length === 1)
    s.refuse(true)
    s.drop()
    await until(() => s.streams() === 0)
    s.announce({ written: 3 })
    s.refuse(false)
    await until(() => got.length === 2)
    s.announce({ written: 4 })
    await until(() => got.length === 3)
    expect(got.map((u) => u.written)).toEqual([2, 3, 4])
    expect(s.requests.filter((p) => p === '/api/events').length).toBeGreaterThan(1)
  })

  test('a_new_generation_reopens_the_store', async () => {
    const s = await server()
    const { source } = fake(3)
    const next = fake(1)
    const reopened: string[] = []
    const reopen = (href: string) => {
      reopened.push(href)
      return Promise.resolve(next.source)
    }
    const got = collect(track(serverUpdates(refOf(s), source, plain, { delays: FAST, reopen })))
    await until(() => s.streams() === 1)
    s.remake('bbbbbbbbbbbb', 1)
    await until(() => got.length === 1)
    expect(reopened).toEqual([`${s.base}/g/bbbbbbbbbbbb/stores/lobule/result.zarr`])
    expect(s.requests.filter((p) => p === '/api/stores').length).toBe(1)
    expect(got).toEqual([{ written: 1, state: 'running' }])
    // the new source is the one read from now on
    s.announce({ written: 2 })
    await until(() => got.length === 2)
    expect(got[1]).toEqual({ written: 2, state: 'running' })
    expect(next.state.refreshes).toBeGreaterThan(0)
  })

  test('a_410_on_the_old_generation_reopens_the_store', async () => {
    const s = await server()
    const { source, state } = fake(1)
    // reads under the old generation fail once the store is made again
    source.refresh = () => {
      state.refreshes++
      return state.refreshes > 1 ? Promise.reject(new Error('410 Gone')) : Promise.resolve()
    }
    const next = fake(2)
    const reopened: string[] = []
    const reopen = (href: string) => {
      reopened.push(href)
      return Promise.resolve(next.source)
    }
    const got = collect(track(serverUpdates(refOf(s), source, plain, { delays: FAST, reopen })))
    await until(() => state.refreshes === 1)
    const old = s.entry
    s.remake('cccccccccccc', 2, false)
    // an event of the old generation, as one in flight when the store was made again
    s.say({ ...old, written: 2, type: 'store' })
    await until(() => got.length === 1)
    expect(reopened).toEqual([`${s.base}/g/cccccccccccc/stores/lobule/result.zarr`])
    expect(s.requests.filter((p) => p === '/api/stores').length).toBe(1)
    expect(got).toEqual([{ written: 2, state: 'running' }])
  })

  test('written_never_falls_within_a_generation', async () => {
    const s = await server()
    const { source, state } = fake(1)
    const got = collect(track(serverUpdates(refOf(s), source, plain, { delays: FAST })))
    await until(() => s.streams() === 1)
    s.announce({ written: 3 })
    await until(() => got.length === 1)
    const reads = state.refreshes
    s.announce({ written: 2 })
    s.announce({ written: 4 })
    await until(() => got.length === 2)
    expect(got.map((u) => u.written)).toEqual([3, 4])
    expect(state.refreshes).toBe(reads + 1)
  })

  test('a_store_that_disappears_ends_its_updates_as_failed', async () => {
    const s = await server()
    const { source, state } = fake(2)
    const got = collect(track(serverUpdates(refOf(s), source, plain, { delays: FAST })))
    await until(() => state.refreshes === 1)
    const reads = state.refreshes
    const requests = s.requests.length
    s.announce({ state: 'failed' })
    await until(() => got.length === 1)
    expect(got).toEqual([{ written: 2, state: 'failed' }])
    await until(() => s.streams() === 0)
    await new Promise((r) => setTimeout(r, 50))
    expect(state.refreshes).toBe(reads)
    expect(s.requests.length).toBe(requests)
    expect(got.length).toBe(1)
  })

  test('a_failed_or_stopped_run_ends_its_updates', async () => {
    for (const run of ['failed', 'stopped'] as const) {
      const s = await server()
      const { source } = fake(2)
      const got = collect(track(serverUpdates(refOf(s), source, plain, { delays: FAST })))
      await until(() => s.streams() === 1)
      s.announceRun(runOf('running', 'other'))
      s.announceRun(runOf(run))
      await until(() => got.length === 1)
      expect(got).toEqual([{ written: 2, state: run }])
      await until(() => s.streams() === 0)
    }
  })

  test('a_pasted_href_relists_and_reopens_on_the_entrys_href', async () => {
    const s = await server()
    const { source } = fake(1)
    const next = fake(1)
    const reopened: string[] = []
    const got = collect(
      track(
        serverUpdates(refOf(s, null), source, plain, {
          delays: FAST,
          reopen: (href) => {
            reopened.push(href)
            return Promise.resolve(next.source)
          },
        }),
      ),
    )
    await until(() => got.length === 1)
    expect(reopened).toEqual([`${s.base}/g/aaaaaaaaaaaa/stores/lobule/result.zarr`])
  })

  test('a_done_store_ends_its_updates', async () => {
    const s = await server()
    const { source } = fake(1)
    const got = collect(track(serverUpdates(refOf(s), source, plain, { delays: FAST })))
    await until(() => s.streams() === 1)
    s.announce({ written: 5 })
    await until(() => got.length === 1)
    expect(got).toEqual([{ written: 5, state: 'done' }])
    await until(() => s.streams() === 0)
  })
})

describe('which updates', () => {
  test('a_static_host_falls_back_to_polling', async () => {
    const href = (base: string) => `${base}/g/aaaaaaaaaaaa/stores/lobule/result.zarr`
    for (const api of ['html-404', 'other'] as const) {
      const s = await server(api)
      const { source } = fake(1, 5, href(s.base))
      expect(await serverOf(href(s.base), plain)).toBeUndefined()
      const u = track(await updatesFor(source, plain, { pollMs: 1000 }))
      expect(s.requests.filter((p) => p === '/api/events').length).toBe(0)
      u.close()
    }
    // a network error (CORS refuses the read)
    const refused: RequestFetch = () => Promise.reject(new TypeError('Failed to fetch'))
    const { source, state } = fake(1, 5, href('http://127.0.0.1:1'))
    const u = track(await updatesFor(source, refused, { pollMs: 1 }))
    const got = collect(u)
    await until(() => got.length > 0)
    expect(state.refreshes).toBeGreaterThan(0)
    expect(got[0]?.state).toBe('running')
  })

  test('a_server_is_found_by_its_info', async () => {
    const s = await server()
    expect(await serverOf(s.url(), plain)).toEqual({
      base: s.base,
      store: 'lobule',
      generation: 'aaaaaaaaaaaa',
    })
    // pasted by hand, without the generation
    expect(await serverOf(`${s.base}/stores/lobule/result.zarr`, plain)).toEqual({
      base: s.base,
      store: 'lobule',
    })
    expect(await serverOf(`${s.base}/somewhere/else`, plain)).toBeUndefined()
  })

  test('a_finished_store_is_not_polled', async () => {
    const { source, state } = fake(5, 5)
    const refresh = vi.fn(() => Promise.resolve())
    const got = collect(track(pollUpdates(source, 1, refresh)))
    await new Promise((r) => setTimeout(r, 30))
    expect(got).toEqual([{ written: 5, state: 'done' }])
    expect(refresh).not.toHaveBeenCalled()
    expect(state.refreshes).toBe(0)
  })

  test('a_growing_store_is_polled_until_it_is_done', async () => {
    const { source, state } = fake(1, 3)
    source.refresh = () => {
      state.written++
      state.refreshes++
      return Promise.resolve()
    }
    const got = collect(track(pollUpdates(source, 1)))
    await until(() => got.at(-1)?.state === 'done')
    expect(got).toEqual([
      { written: 2, state: 'running' },
      { written: 3, state: 'done' },
    ])
    const reads = state.refreshes
    await new Promise((r) => setTimeout(r, 20))
    expect(state.refreshes).toBe(reads)
  })
})
