// The client of a server's stores and runs (src/source/server.ts), on the replay server: the
// listings, a run started and stopped, the errors the server answers, and the live view of
// `/api/events` that follows the stores and runs and catches up after a dropped stream.
import { afterEach, describe, expect, test } from 'vitest'
import type { serve1 } from '@voxstrata/contract'
import type { RequestFetch } from '../src/source/index-fetch'
import {
  listRuns,
  listStores,
  ServerError,
  startRun,
  stopRun,
  storeUrl,
  watchServer,
  type ServerView,
} from '../src/source/server'
import { setToken, TokenRefused } from '../src/source/token'
import { startReplay, startServe, type Replay, type ServeCore } from '../scripts/replay-serve'
import { serve } from '../scripts/serve'
import { startServer } from './sse-server'
import { goldenDir } from './golden'

type RunRequest = serve1.RunRequest

const TOKEN = 'e'.repeat(64)
const FAST = [5, 10]
const plain: RequestFetch = (request) => fetch(request)

const replays: Replay[] = []
const closers: (() => void)[] = []
async function replay(stepMs = 80): Promise<Replay> {
  const r = await startReplay({
    stores: [goldenDir('fem-2d-lobule'), goldenDir('voxel-lobule')],
    stepMs,
    token: TOKEN,
    runs: true,
    hold: true,
  })
  replays.push(r)
  setToken(new URL(r.base).origin, TOKEN)
  return r
}
afterEach(async () => {
  for (const close of closers.splice(0)) close()
  await Promise.all(replays.splice(0).map((r) => r.close()))
})

/** Watches the server; resolves the first view of which `until` holds (or rejects after 5 s). */
function watch(r: Replay) {
  const views: ServerView[] = []
  const waiters: [(v: ServerView) => boolean, (v: ServerView) => void][] = []
  const watcher = watchServer(r.base, plain, {
    delays: FAST,
    onChange: (view) => {
      views.push(view)
      for (const w of [...waiters]) {
        if (w[0](view)) {
          waiters.splice(waiters.indexOf(w), 1)
          w[1](view)
        }
      }
    },
  })
  closers.push(() => {
    watcher.close()
  })
  const until = (pred: (v: ServerView) => boolean): Promise<ServerView> => {
    const last = views.at(-1)
    if (last && pred(last)) return Promise.resolve(last)
    return new Promise((done, fail) => {
      const timer = setTimeout(() => {
        fail(new Error(`no such view; last ${JSON.stringify(views.at(-1))}`))
      }, 5000)
      waiters.push([
        pred,
        (v) => {
          clearTimeout(timer)
          done(v)
        },
      ])
    })
  }
  return { views, until }
}

const request = (study: string, out: string): RunRequest => ({ type: 'run_request', study, out })

describe('the stores and runs of a server', () => {
  test('stores_and_runs_are_listed', async () => {
    const r = await replay()
    const stores = await listStores(r.base, plain)
    expect(stores.map((s) => [s.path, s.format, s.written, s.times, s.state])).toEqual([
      ['fem-2d-lobule', 'result/4', 0, 3, 'running'],
      ['voxel-lobule', 'result/5', 0, 2, 'running'],
    ])
    const fem = stores[0]
    if (!fem) throw new Error('no store')
    // a store opens on its href, relative to the server's root (a trailing slash or not)
    expect(storeUrl(r.base, fem)).toBe(`${r.base}/${fem.href}`)
    expect(storeUrl(`${r.base}/`, fem)).toBe(`${r.base}/${fem.href}`)
    expect(await listRuns(r.base, plain)).toEqual([])
    const run = await startRun(r.base, request('fem-2d-lobule.study.json', 'runs/one'), plain)
    expect((await listRuns(r.base, plain)).map((x) => x.id)).toEqual([run.id])
  })

  test('a_run_is_started_and_stopped', async () => {
    const r = await replay()
    const { until } = watch(r)
    const first = await until((v) => v.stores.length === 2)
    expect(first.info?.runs).toBe(true)
    const run = await startRun(r.base, request('fem-2d-lobule.study.json', 'runs/one'), plain)
    expect(run.state).toBe('starting')
    expect(run.states.map((s) => s.state)).toEqual(['starting'])
    // the run goes, its store is listed as it is written once the replay lets it
    await until((v) => v.stores.some((s) => s.path === 'runs/one'))
    r.play('runs/one')
    const going = await until((v) => v.stores.some((s) => s.path === 'runs/one' && s.written >= 1))
    expect(going.runs.find((x) => x.id === run.id)?.state).toBe('running')
    // a second is one too many
    const busy = await startRun(r.base, request('voxel-lobule', 'runs/two'), plain).catch(
      (e: unknown) => e,
    )
    expect(busy).toBeInstanceOf(ServerError)
    expect((busy as ServerError).status).toBe(409)
    expect((busy as ServerError).message).toBe('1 runs are going, the most allowed')
    const stopping = await stopRun(r.base, run.id, plain)
    expect(stopping.id).toBe(run.id)
    const stopped = await until((v) => v.runs.some((x) => x.id === run.id && x.state === 'stopped'))
    expect(stopped.stores.find((s) => s.path === 'runs/one')?.state).toBe('failed')
    expect(stopped.runs.find((x) => x.id === run.id)?.states.map((s) => s.state)).toEqual([
      'starting',
      'running',
      'stopped',
    ])
    // stopped already: the server says so
    const again = await stopRun(r.base, run.id, plain).catch((e: unknown) => e)
    expect((again as ServerError).status).toBe(409)
    // a request the server refuses says why
    const bad = await startRun(r.base, request('nope.study.json', 'runs/x'), plain).catch(
      (e: unknown) => e,
    )
    expect((bad as ServerError).status).toBe(400)
    expect((bad as ServerError).message).toContain('nope.study.json')
  })

  test('the_server_view_follows_its_events_and_catches_up_after_a_drop', async () => {
    const r = await replay(40)
    const { until } = watch(r)
    await until((v) => v.state === 'live' && v.stores.length === 2)
    r.play('fem-2d-lobule')
    await until((v) => v.stores.some((s) => s.path === 'fem-2d-lobule' && s.written === 1))
    // the stream drops while the store is written: the view catches up after the back-off
    r.drop()
    const done = await until(
      (v) => v.stores.find((s) => s.path === 'fem-2d-lobule')?.state === 'done',
    )
    expect(done.stores.find((s) => s.path === 'fem-2d-lobule')?.written).toBe(3)
    // a store gone while the stream was down is no longer listed after the reconnect
    r.drop()
    r.removeStore('voxel-lobule')
    const gone = await until((v) => v.state === 'live' && v.stores.length === 1)
    expect(gone.stores.map((s) => s.path)).toEqual(['fem-2d-lobule'])
  })

  test('a_store_removed_drops_out_of_the_view', async () => {
    const r = await replay()
    const { until } = watch(r)
    await until((v) => v.state === 'live' && v.stores.length === 2)
    // its last event says failed; the listing says it is gone
    r.removeStore('voxel-lobule')
    const after = await until((v) => v.stores.length === 1)
    expect(after.stores.map((s) => s.path)).toEqual(['fem-2d-lobule'])
  })

  test('an_address_that_is_no_server_ends_the_watch', async () => {
    const statics = await serve(goldenDir('fem-2d-lobule'))
    const other = await startServer('other')
    const refused = await startServe({
      token: null,
      intercept: (path, _request, response) => {
        if (path !== '/api') return false
        response.writeHead(403, { 'content-type': 'application/json' })
        response.end(JSON.stringify({ type: 'error', message: 'the host is not this machine' }))
        return true
      },
    })
    try {
      for (const base of [statics.url, other.base, refused.base]) {
        const told: [unknown, boolean][] = []
        const watcher = watchServer(base, plain, {
          delays: FAST,
          onChange: () => undefined,
          onError: (e, final) => told.push([e, final]),
        })
        closers.push(() => {
          watcher.close()
        })
        await expect.poll(() => told.length).toBe(1)
        // told once, for good: no back-off
        await new Promise((resolve) => setTimeout(resolve, 60))
        expect(told).toHaveLength(1)
        expect(told[0]?.[1]).toBe(true)
        expect(told[0]?.[0]).toBeInstanceOf(ServerError)
      }
    } finally {
      await Promise.all([statics.close(), other.close(), refused.close()])
    }
  })

  test('a_server_error_or_a_network_error_is_tried_again', async () => {
    // a server error, too many requests (a proxy's rate limit) and a request timeout
    const failures = [503, 429, 408]
    const flaky: ServeCore = await startServe({
      token: null,
      intercept: (path, _request, response) => {
        if (path !== '/api') return false
        const status = failures.shift()
        if (status === undefined) return false
        response.writeHead(status).end()
        return true
      },
    })
    const told: boolean[] = []
    const views: ServerView[] = []
    const watcher = watchServer(flaky.base, plain, {
      delays: FAST,
      onChange: (v) => views.push(v),
      onError: (_e, final) => told.push(final),
    })
    closers.push(() => {
      watcher.close()
    })
    try {
      await expect.poll(() => views.at(-1)?.state).toBe('live')
      expect(told).toEqual([false, false, false])
    } finally {
      await flaky.close()
    }
    // a server gone (no answer at all) is tried again, not given up
    await expect.poll(() => views.at(-1)?.state).toBe('reconnecting')
    await new Promise((resolve) => setTimeout(resolve, 60))
    expect(told.slice(3).every((final) => !final)).toBe(true)
    expect(told.length).toBeGreaterThan(3)
  })

  test('a_server_which_wants_a_token_says_so', async () => {
    const r = await replay()
    setToken(new URL(r.base).origin, 'wrong')
    await expect(listStores(r.base, plain)).rejects.toBeInstanceOf(TokenRefused)
    const errors: unknown[] = []
    const watcher = watchServer(r.base, plain, {
      delays: FAST,
      onChange: () => undefined,
      onError: (e) => errors.push(e),
    })
    closers.push(() => {
      watcher.close()
    })
    await expect.poll(() => errors.length).toBe(1)
    expect(errors[0]).toBeInstanceOf(TokenRefused)
    // asked once: it does not try again
    await new Promise((resolve) => setTimeout(resolve, 100))
    expect(errors).toHaveLength(1)
  })
})
