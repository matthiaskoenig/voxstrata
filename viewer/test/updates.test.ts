import { afterEach, describe, expect, test, vi } from 'vitest'
import type { RequestFetch } from '../src/source/index-fetch'
import { TokenRefused } from '../src/source/token'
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
import type { serve1 } from '@voxstrata/contract'
import { entryAt, runOf, startServer, type ApiKind, type SseServer } from './sse-server'

type RunRecord = serve1.RunRecord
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
async function server(
  api: ApiKind = 'serve',
  first = entryAt('aaaaaaaaaaaa', 1),
  runs: RunRecord[] = [],
) {
  const s = await startServer(api, first, runs)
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

  test('a_server_without_events_is_polled_at_the_back_off', async () => {
    // a proxy in front of the server answers 502 for the stream, every time
    const s = await server()
    s.refuse(502)
    const { source, state } = fake(1)
    // the store grows as its writer goes on
    source.refresh = () => {
      state.refreshes++
      state.written = Math.min(state.written + 1, 3)
      return Promise.resolve()
    }
    const got = collect(track(serverUpdates(refOf(s), source, plain, { delays: FAST })))
    await until(() => got.some((u) => u.written === 3))
    expect(got.map((u) => u.written)).toEqual([2, 3])
    expect(got.every((u) => u.state === 'running')).toBe(true)
    expect(s.streams()).toBe(0)
  })

  test('a_stream_which_sends_nothing_is_polled', async () => {
    // a proxy which buffers the stream: it opens, and no byte of it comes through
    const s = await server()
    s.refuse('silent')
    const { source, state } = fake(1, 2)
    source.refresh = () => {
      state.refreshes++
      state.written = 2
      return Promise.resolve()
    }
    const got = collect(track(serverUpdates(refOf(s), source, plain, { delays: FAST, idleMs: 30 })))
    await until(() => got.length === 1)
    expect(got).toEqual([{ written: 2, state: 'done' }])
  })

  test('a_listing_which_hangs_does_not_hold_the_updates', async () => {
    const s = await server()
    let hang = false
    // the listing of a reconnect never answers, its fetch ignoring the signal
    const hanging: RequestFetch = (request) =>
      hang && new URL(request.url).pathname === '/api/stores'
        ? new Promise(() => undefined)
        : fetch(request)
    const { source, state } = fake(1)
    const got = collect(
      track(serverUpdates(refOf(s), source, hanging, { delays: FAST, requestMs: 20 })),
    )
    // the snapshot of the connect is read
    await until(() => state.refreshes === 1)
    // the store grows by one with each read from now on
    source.refresh = () => {
      state.refreshes++
      state.written = Math.min(state.written + 1, 3)
      return Promise.resolve()
    }
    hang = true
    s.drop()
    // the read between the connections finds 2; the reconnect's listing hangs, and only once it
    // is given up is the store read again
    await until(() => got.length === 2)
    expect(got).toEqual([
      { written: 2, state: 'running' },
      { written: 3, state: 'running' },
    ])
  })

  test('a_server_down_for_one_read_is_not_told', async () => {
    // the stream is refused (a server which restarts), and each read between two connections
    // fails or succeeds as below, then succeeds
    const s = await server()
    s.refuse(502)
    const { source, state } = fake(1, 5, `${s.base}/files/`)
    const outcomes = ['fail', 'fail', 'ok', 'fail', 'ok']
    source.refresh = () => {
      const outcome = outcomes[state.refreshes++] ?? 'ok'
      return outcome === 'fail'
        ? Promise.reject(new TypeError('Failed to fetch'))
        : Promise.resolve()
    }
    const told: { at: number; message: string }[] = []
    track(
      serverUpdates(refOf(s), source, plain, {
        delays: FAST,
        onError: (e) => told.push({ at: state.refreshes, message: (e as Error).message }),
      }),
    )
    await until(() => state.refreshes >= 7)
    // the second failure in a row is told, as the server not reached; the one after a success not
    expect(told).toEqual([
      { at: 2, message: `${new URL(s.base).origin} cannot be reached; trying again.` },
    ])
  })

  test('a_refused_token_between_the_connections_is_told_at_once', async () => {
    const s = await server()
    s.refuse(502)
    const { source, state } = fake(1, 5, `${s.base}/files/`)
    source.refresh = () => {
      state.refreshes++
      return Promise.reject(new TokenRefused(s.base))
    }
    const told: unknown[] = []
    track(serverUpdates(refOf(s), source, plain, { delays: FAST, onError: (e) => told.push(e) }))
    await until(() => told.length > 0)
    expect(told[0]).toBeInstanceOf(TokenRefused)
    expect(state.refreshes).toBe(1)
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
    const { source, state } = fake(1, 5, s.url())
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
    // the reason is asked for once, of the run records; then nothing more is asked
    const asked = s.requests.length
    await new Promise((r) => setTimeout(r, 50))
    expect(state.refreshes).toBe(reads)
    expect(s.requests.length).toBe(asked)
    expect(asked - requests).toBeLessThanOrEqual(1)
    expect(got.length).toBe(1)
  })

  test('a_stopped_run_ends_its_updates_as_stopped', async () => {
    // the server sends the store's last event, `failed`, before the run's `stopped`
    for (const run of ['failed', 'stopped'] as const) {
      const s = await server('serve', entryAt('aaaaaaaaaaaa', 2), [runOf('running')])
      const { source } = fake(2)
      const got = collect(track(serverUpdates(refOf(s), source, plain, { delays: FAST })))
      await until(() => s.streams() === 1)
      s.endRun(run)
      await until(() => got.length === 1)
      expect(got).toEqual([{ written: 2, state: run }])
      await until(() => s.streams() === 0)
    }
  })

  test('old_run_records_in_the_snapshot_do_not_end_a_live_store', async () => {
    const old = { ...runOf('stopped'), id: 'old' }
    const s = await server('serve', entryAt('aaaaaaaaaaaa', 1), [old])
    const { source } = fake(1)
    const got = collect(track(serverUpdates(refOf(s), source, plain, { delays: FAST })))
    await until(() => s.streams() === 1)
    s.announce({ written: 2 })
    await until(() => got.length === 1)
    expect(got).toEqual([{ written: 2, state: 'running' }])
    expect(s.streams()).toBe(1)
  })

  test('the_newest_run_gives_the_reason', async () => {
    const old = { ...runOf('stopped'), id: 'old' }
    const now = {
      ...runOf('failed'),
      id: 'new',
      states: [{ state: 'failed' as const, at: '2026-12-17T11:00:00Z' }],
    }
    const s = await server('serve', entryAt('aaaaaaaaaaaa', 1), [now, old])
    const { source } = fake(1)
    const got = collect(track(serverUpdates(refOf(s), source, plain, { delays: FAST })))
    await until(() => s.streams() === 1)
    s.announce({ state: 'failed' })
    await until(() => got.length === 1)
    expect(got[0]?.state).toBe('failed')
  })

  test('a_store_without_a_run_event_fails_after_the_wait', async () => {
    const s = await server('serve', entryAt('aaaaaaaaaaaa', 1), [runOf('running')])
    const { source } = fake(1)
    const got = collect(
      track(serverUpdates(refOf(s), source, plain, { delays: FAST, runWaitMs: 20 })),
    )
    await until(() => s.streams() === 1)
    s.announce({ state: 'failed' })
    await until(() => got.length === 1)
    expect(got).toEqual([{ written: 1, state: 'failed' }])
  })

  test('a_failed_reopen_is_tried_again', async () => {
    const s = await server()
    const { source } = fake(1)
    const next = fake(1)
    let tries = 0
    const reopen = () => {
      tries++
      return tries === 1 ? Promise.reject(new Error('refused')) : Promise.resolve(next.source)
    }
    const got = collect(track(serverUpdates(refOf(s), source, plain, { delays: FAST, reopen })))
    await until(() => s.streams() === 1)
    s.remake('bbbbbbbbbbbb', 2)
    await until(() => got.length === 1)
    expect(tries).toBe(2)
    expect(got).toEqual([{ written: 2, state: 'running' }])
  })

  test('a_relist_without_the_store_ends_as_failed', async () => {
    const s = await server()
    const { source } = fake(1)
    const got = collect(
      track(serverUpdates(refOf(s), source, plain, { delays: FAST, runWaitMs: 5 })),
    )
    await until(() => s.streams() === 1)
    s.remove()
    s.say({ ...entryAt('bbbbbbbbbbbb', 1), type: 'store' })
    await until(() => got.length === 1)
    expect(got[0]?.state).toBe('failed')
  })

  test('a_store_removed_while_disconnected_ends_as_failed', async () => {
    const s = await server()
    const { source } = fake(1)
    const got = collect(
      track(serverUpdates(refOf(s), source, plain, { delays: FAST, runWaitMs: 5 })),
    )
    await until(() => s.streams() === 1)
    s.refuse(true)
    s.drop()
    await until(() => s.streams() === 0)
    s.entry.state = 'failed'
    s.remove()
    s.refuse(false)
    await until(() => got.length === 1)
    expect(got[0]?.state).toBe('failed')
  })

  test('a_silent_stream_is_read_again', async () => {
    const s = await server()
    const { source } = fake(1)
    track(serverUpdates(refOf(s), source, plain, { delays: FAST, idleMs: 30 }))
    await until(() => s.requests.filter((p) => p === '/api/events').length >= 3)
  })

  test('a_frame_split_inside_a_crlf_is_read', async () => {
    const s = await server()
    const { source } = fake(1)
    const got = collect(track(serverUpdates(refOf(s), source, plain, { delays: FAST })))
    await until(() => s.streams() === 1)
    const frame = JSON.stringify({ ...entryAt('aaaaaaaaaaaa', 3), type: 'store' })
    s.write(`data: ${frame}\r\n\r`)
    await new Promise((r) => setTimeout(r, 10))
    s.write('\n')
    await until(() => got.length === 1)
    expect(got).toEqual([{ written: 3, state: 'running' }])
  })

  test('a_reopen_after_close_closes_the_source', async () => {
    const s = await server()
    const { source } = fake(1)
    const closed = vi.fn()
    const next = { kind: 'voxel', close: closed, written: () => 1 } as unknown as ResultSource
    let release: (() => void) | undefined
    const reopen = () =>
      new Promise<ResultSource>((resolve) => {
        release = () => {
          resolve(next)
        }
      })
    const told = vi.fn()
    const u = track(
      serverUpdates(refOf(s), source, plain, { delays: FAST, reopen, onReopen: told }),
    )
    await until(() => s.streams() === 1)
    s.remake('bbbbbbbbbbbb', 1)
    await until(() => release !== undefined)
    u.close()
    release?.()
    await until(() => closed.mock.calls.length === 1)
    expect(told).not.toHaveBeenCalled()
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

  test('a_server_which_does_not_answer_is_none', async () => {
    const hangs: RequestFetch = (request) =>
      new Promise((_, reject) => {
        request.signal.addEventListener('abort', () => {
          reject(new Error('aborted'))
        })
      })
    const href = 'http://127.0.0.1:1/g/aaaaaaaaaaaa/stores/lobule/result.zarr'
    expect(await serverOf(href, hangs, 20)).toBeUndefined()
    // also a fetch which ignores its signal
    expect(await serverOf(href, () => new Promise(() => undefined), 20)).toBeUndefined()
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
