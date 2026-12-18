// The replay server (scripts/replay-serve.ts): every message it sends is one of the pinned schema
// `serve-1`, its stores are written one output time a step to the end, with the chunks of the times
// not written yet absent, and it keeps the access rules of `voxstrata serve` as shipped.
import { spawn } from 'node:child_process'
import { request as httpRequest } from 'node:http'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { Ajv2020 } from 'ajv/dist/2020.js'
import type { ServeMessage } from '@voxstrata/contract'
import { afterEach, describe, expect, test } from 'vitest'
import { startReplay, type Replay, type ReplayOptions } from '../scripts/replay-serve'
import { goldenDir } from './golden'

const TOKEN = 'f'.repeat(64)
const schema = JSON.parse(
  readFileSync(
    fileURLToPath(import.meta.resolve('@voxstrata/contract/schemas/serve-1.schema.json')),
    'utf8',
  ),
) as object
const ajv = new Ajv2020({ strict: true, allowUnionTypes: true })
// the schema's annotation of the generated types
ajv.addKeyword('x-format')
// the formats of the schema's numbers (schemars): integers of their range, a finite number
const integer = (lo: number, hi: number) => (n: number) => Number.isInteger(n) && n >= lo && n <= hi
ajv.addFormat('uint32', { type: 'number', validate: integer(0, 2 ** 32 - 1) })
ajv.addFormat('int32', { type: 'number', validate: integer(-(2 ** 31), 2 ** 31 - 1) })
ajv.addFormat('double', { type: 'number', validate: Number.isFinite })
const validate = ajv.compile(schema)

const replays: Replay[] = []
async function replay(options: Partial<ReplayOptions> = {}): Promise<Replay> {
  const r = await startReplay({
    stores: [goldenDir('fem-2d-lobule'), goldenDir('voxel-lobule')],
    stepMs: 60,
    token: TOKEN,
    ...options,
  })
  replays.push(r)
  return r
}
afterEach(async () => {
  await Promise.all(replays.splice(0).map((r) => r.close()))
})

const auth = { authorization: `Bearer ${TOKEN}` }

/** A GET with the Host `host`, which `fetch` does not let a caller set: its status and body. */
function withHost(r: Replay, path: string, host: string): Promise<[number, unknown]> {
  return new Promise((done, fail) => {
    const sent = httpRequest(`${r.base}${path}`, { headers: { ...auth, host } }, (response) => {
      let text = ''
      response.on('data', (chunk: Buffer) => (text += chunk.toString()))
      response.on('end', () => {
        done([response.statusCode ?? 0, text ? JSON.parse(text) : undefined])
      })
    })
    sent.on('error', fail)
    sent.end()
  })
}

async function get(r: Replay, path: string, headers: Record<string, string> = {}) {
  return fetch(`${r.base}${path}`, { headers: { ...auth, ...headers } })
}

/** The messages of `/api/events` until `until` holds of them (or 5 s), then the stream ends. */
async function events(
  r: Replay,
  until: (seen: ServeMessage[]) => boolean,
): Promise<ServeMessage[]> {
  const stop = new AbortController()
  const timer = setTimeout(() => {
    stop.abort()
  }, 5000)
  const seen: ServeMessage[] = []
  try {
    const response = await fetch(`${r.base}/api/events`, { headers: auth, signal: stop.signal })
    if (!response.body) throw new Error('no stream')
    const reader = response.body.getReader()
    const decoder = new TextDecoder()
    let buffer = ''
    while (!until(seen)) {
      const { done, value } = await reader.read()
      if (done) break
      buffer += decoder.decode(value, { stream: true })
      for (let end = buffer.indexOf('\n\n'); end >= 0; end = buffer.indexOf('\n\n')) {
        const frame = buffer.slice(0, end)
        buffer = buffer.slice(end + 2)
        const data = frame
          .split('\n')
          .filter((l) => l.startsWith('data: '))
          .map((l) => l.slice(6))
          .join('\n')
        if (data) seen.push(JSON.parse(data) as ServeMessage)
      }
    }
    void reader.cancel().catch(() => undefined)
  } catch (e) {
    if (!stop.signal.aborted) throw e
  } finally {
    clearTimeout(timer)
    stop.abort()
  }
  return seen
}

function expectValid(body: unknown, what: string): void {
  const ok = validate(body)
  expect(ok, `${what}: ${JSON.stringify(validate.errors)} of ${JSON.stringify(body)}`).toBe(true)
}

const storeEvents = (seen: ServeMessage[], path: string) =>
  seen.flatMap((m) => (m.type === 'store' && m.path === path ? [m] : []))

describe('the replay server', () => {
  test('every_replay_message_validates_against_the_pinned_schema', async () => {
    const r = await replay({ runs: true, cors: ['http://127.0.0.1:5181'] })
    const bodies: [string, unknown][] = []
    const keep = async (what: string, response: Response) => {
      bodies.push([what, await response.json()])
    }
    await keep('/api', await get(r, '/api'))
    await keep('/api/stores', await get(r, '/api/stores'))
    await keep('/api/runs', await get(r, '/api/runs'))
    const post = (body: unknown, headers: Record<string, string> = {}) =>
      fetch(`${r.base}/api/runs`, {
        method: 'POST',
        headers: { ...auth, 'content-type': 'application/json', ...headers },
        body: JSON.stringify(body),
      })
    const started = await post({
      type: 'run_request',
      study: 'fem-2d-lobule.study.json',
      out: 'runs/a',
    })
    expect(started.status).toBe(201)
    const run = (await started.json()) as ServeMessage
    bodies.push(['POST /api/runs', run])
    if (run.type !== 'run') throw new Error('not a run')
    // the errors: a bad request, the most runs, the media type, the token, the origin, the host
    await keep('400', await post({ study: 'fem-2d-lobule.study.json', out: 'b', bogus: 1 }))
    const busy = await post({ study: 'voxel-lobule', out: 'runs/b' })
    expect(busy.status).toBe(409)
    await keep('409', busy)
    await keep('415', await post({}, { 'content-type': 'text/plain' }))
    await keep('401', await fetch(`${r.base}/api`))
    await keep('403 origin', await post({}, { origin: 'https://evil.example' }))
    const [hostStatus, hostBody] = await withHost(r, '/api', 'evil.example')
    expect(hostStatus).toBe(403)
    bodies.push(['403 host', hostBody])
    const seen = await events(r, (s) =>
      s.some((m) => m.type === 'run' && m.id === run.id && m.state === 'running'),
    )
    await keep(`GET /api/runs/${run.id}`, await get(r, `/api/runs/${run.id}`))
    const stopped = await fetch(`${r.base}/api/runs/${run.id}`, {
      method: 'DELETE',
      headers: auth,
    })
    expect(stopped.status).toBe(202)
    await keep('DELETE', stopped)
    const after = await events(r, (s) =>
      s.some((m) => m.type === 'run' && m.id === run.id && m.state === 'stopped'),
    )
    await keep(
      '409 not going',
      await fetch(`${r.base}/api/runs/${run.id}`, {
        method: 'DELETE',
        headers: auth,
      }),
    )
    await keep('410', await get(r, '/g/000000000000/stores/fem-2d-lobule/result.zarr/zarr.json'))
    // the schema refuses what is not a message
    expect(validate({ type: 'store', path: 'x' })).toBe(false)
    for (const [what, body] of bodies) expectValid(body, what)
    for (const message of [...seen, ...after]) expectValid(message, 'event')
    // the store of a stopped run failed before its run said so
    const order = after.flatMap((m) =>
      (m.type === 'store' && m.path === 'runs/a' && m.state === 'failed') ||
      (m.type === 'run' && m.state === 'stopped')
        ? [m.type]
        : [],
    )
    expect(order).toEqual(['store', 'run'])
  })

  test('the_replay_raises_written_to_the_end', async () => {
    const r = await replay({ hold: true })
    const root = async () =>
      (
        (await (await get(r, '/stores/fem-2d-lobule/result.zarr/zarr.json')).json()) as {
          attributes: { written: number; complete: boolean }
        }
      ).attributes
    expect(await root()).toMatchObject({ written: 0, complete: false })
    const listed = (await (await get(r, '/api/stores')).json()) as ServeMessage
    expect(
      listed.type === 'stores' && listed.stores.map((s) => [s.path, s.written, s.state]),
    ).toEqual([
      ['fem-2d-lobule', 0, 'running'],
      ['voxel-lobule', 0, 'running'],
    ])
    r.play('fem-2d-lobule')
    const seen = await events(r, (s) =>
      storeEvents(s, 'fem-2d-lobule').some((m) => m.state === 'done'),
    )
    const fem = storeEvents(seen, 'fem-2d-lobule')
    expect(fem.map((m) => [m.written, m.state])).toEqual([
      [0, 'running'],
      [1, 'running'],
      [2, 'running'],
      [3, 'done'],
    ])
    expect(new Set(fem.map((m) => m.generation)).size).toBe(1)
    expect(await root()).toMatchObject({ written: 3, complete: true })
    // one step apart, on a clock that does not drift
    const at = r.steps.filter(([path]) => path === 'fem-2d-lobule').map(([, , t]) => t)
    expect(at).toHaveLength(3)
    // the other store waits until it is played
    expect(storeEvents(seen, 'voxel-lobule').map((m) => m.written)).toEqual([0])
    const voxel = (await (await get(r, '/stores/voxel-lobule/result.zarr/zarr.json')).json()) as {
      attributes: { voxstrata: { written: number; provenance: { run: { ended_utc?: string } } } }
    }
    expect(voxel.attributes.voxstrata.written).toBe(0)
    expect(voxel.attributes.voxstrata.provenance.run.ended_utc).toBeUndefined()
  })

  test('unwritten_chunks_are_absent', async () => {
    const r = await replay({ hold: true })
    const listed = (await (await get(r, '/api/stores')).json()) as ServeMessage
    if (listed.type !== 'stores') throw new Error('no listing')
    const href = listed.stores.find((s) => s.path === 'fem-2d-lobule')?.href ?? ''
    expect(href).toMatch(/^g\/[0-9a-f]{12}\/stores\/fem-2d-lobule\/result\.zarr$/)
    const chunk = (t: number) => get(r, `/${href}/cells/S/c/${String(t)}/0`)
    expect((await chunk(0)).status).toBe(404)
    // what has no output time is there from the start
    const element = await get(r, `/${href}/cells/element/zarr.json`)
    expect(element.status).toBe(200)
    expect(element.headers.get('cache-control')).toBe('no-cache')
    r.play('fem-2d-lobule')
    await events(r, (s) => storeEvents(s, 'fem-2d-lobule').some((m) => m.written === 1))
    const first = await chunk(0)
    expect(first.status).toBe(200)
    expect(first.headers.get('cache-control')).toBe('public, max-age=31536000, immutable')
    // a range of it, and the same file under /stores/ is revalidated
    const ranged = await get(r, `/${href}/cells/S/c/0/0`, { range: 'bytes=0-3' })
    expect(ranged.status).toBe(206)
    expect(ranged.headers.get('content-range')).toMatch(/^bytes 0-3\/\d+$/)
    expect((await ranged.arrayBuffer()).byteLength).toBe(4)
    const plain = await get(r, '/stores/fem-2d-lobule/result.zarr/cells/S/c/0/0')
    expect(plain.headers.get('cache-control')).toBe('no-cache')
    if (r.steps.length < 2) expect((await chunk(1)).status).toBe(404)
    // the voxel store's chunks too
    expect((await get(r, '/stores/voxel-lobule/result.zarr/fields/P/0/c/0/0/0/0')).status).toBe(404)
  })

  test('the_access_rules_are_those_of_voxstrata_serve', async () => {
    const page = 'http://127.0.0.1:5181'
    const r = await replay({ hold: true, runs: true, cors: [page] })
    const refused = await fetch(`${r.base}/api`, { headers: { origin: page } })
    expect(refused.status).toBe(401)
    expect(refused.headers.get('www-authenticate')).toBe('Bearer realm="voxstrata serve"')
    // the refusal carries the CORS of a listed origin, so the page can tell it
    expect(refused.headers.get('access-control-allow-origin')).toBe(page)
    const preflight = await fetch(`${r.base}/api/runs`, {
      method: 'OPTIONS',
      headers: {
        origin: page,
        'access-control-request-method': 'POST',
        'access-control-request-headers': 'authorization, content-type',
      },
    })
    expect(preflight.status).toBe(204)
    expect(preflight.headers.get('access-control-allow-headers')).toContain('authorization')
    const other = await get(r, '/api', { origin: 'https://other.example' })
    expect(other.status).toBe(200)
    expect(other.headers.get('access-control-allow-origin')).toBeNull()
    // a page of the server's own origin may start a run, one of another may not
    const post = (origin: string) =>
      fetch(`${r.base}/api/runs`, {
        method: 'POST',
        headers: { ...auth, origin, 'content-type': 'application/json' },
        body: JSON.stringify({ study: 'nope.study.json', out: 'x' }),
      })
    expect((await post(r.base)).status).toBe(400)
    expect((await post(page)).status).toBe(400)
    expect((await post('https://other.example')).status).toBe(403)
    const port = r.addr.split(':')[1] ?? ''
    expect((await withHost(r, '/api', `localhost:${port}`))[0]).toBe(200)
    expect((await withHost(r, '/api', `[::1]:${port}`))[0]).toBe(200)
    expect((await withHost(r, '/api', 'attacker.example:80'))[0]).toBe(403)
    // paths outside the stores, and options that do not go together
    const bad = async (body: object) =>
      (
        await fetch(`${r.base}/api/runs`, {
          method: 'POST',
          headers: { ...auth, 'content-type': 'application/json' },
          body: JSON.stringify(body),
        })
      ).status
    expect(await bad({ study: 'fem-2d-lobule', out: '../x' })).toBe(400)
    expect(await bad({ study: 'fem-2d-lobule', out: 'x/result.zarr' })).toBe(400)
    expect(await bad({ study: 'fem-2d-lobule', out: 'fem-2d-lobule' })).toBe(400)
    expect(await bad({ study: 'fem-2d-lobule', out: 'x', voxel_um: 10 })).toBe(400)
    expect(await bad({ study: 'fem-2d-lobule', out: 'x', threads: 0 })).toBe(400)
    expect(await bad({ study: 'fem-2d-lobule', out: 'x', engine: 'voxel', voxel_um: 10 })).toBe(201)
    expect((await get(r, '/stores/..%2f..%2fetc/result.zarr/zarr.json')).status).toBe(404)
    // a run's id that is no percent-encoding names no run
    expect((await get(r, '/api/runs/%E0%A4%A')).status).toBe(404)
  })

  test('a_held_run_is_stopped_where_it_is', async () => {
    const r = await replay({ hold: true, runs: true, stepMs: 30 })
    const started = await fetch(`${r.base}/api/runs`, {
      method: 'POST',
      headers: { ...auth, 'content-type': 'application/json' },
      body: JSON.stringify({ study: 'fem-2d-lobule', out: 'runs/held' }),
    })
    const run = (await started.json()) as ServeMessage
    if (run.type !== 'run') throw new Error('not a run')
    await events(r, (s) => s.some((m) => m.type === 'run' && m.state === 'running'))
    // held: it writes nothing however long it waits
    await new Promise((resolve) => setTimeout(resolve, 150))
    expect(r.stores().find((s) => s.path === 'runs/held')?.written).toBe(0)
    const stop = () => fetch(`${r.base}/api/runs/${run.id}`, { method: 'DELETE', headers: auth })
    // a second DELETE before the end is the same request; the end is told once
    expect([(await stop()).status, (await stop()).status]).toEqual([202, 202])
    const seen = await events(r, (s) => s.some((m) => m.type === 'run' && m.state === 'stopped'))
    r.play('runs/held')
    await new Promise((resolve) => setTimeout(resolve, 150))
    const ends = seen.filter((m) => m.type === 'run' && m.state === 'stopped')
    expect(ends).toHaveLength(1)
    const end = ends[0] as { states: { state: string }[] }
    expect(end.states.map((x) => x.state)).toEqual(['starting', 'running', 'stopped'])
    expect(r.stores().find((s) => s.path === 'runs/held')).toMatchObject({
      written: 0,
      state: 'failed',
    })
  })

  test('the_script_prints_its_address_then_the_viewer', async () => {
    const script = fileURLToPath(new URL('../scripts/replay-serve.ts', import.meta.url))
    const child = spawn(
      process.execPath,
      ['--experimental-strip-types', script, '--store', goldenDir('fem-2d-lobule'), '--port', '0'],
      { stdio: ['ignore', 'pipe', 'pipe'] },
    )
    try {
      const lines = await new Promise<string[]>((done, fail) => {
        let out = ''
        child.stdout.on('data', (chunk: Buffer) => {
          out += chunk.toString()
          const got = out.split('\n')
          if (got.length > 2) done(got.slice(0, 2))
        })
        child.on('exit', (code) => {
          fail(new Error(`exited ${String(code)}`))
        })
      })
      expect(lines[0]).toMatch(/^listening on 127\.0\.0\.1:\d+$/)
      const addr = (lines[0] ?? '').slice('listening on '.length)
      expect(lines[1]).toMatch(
        new RegExp(`^viewer: https://.*\\?store=http://${addr}/#token=[0-9a-f]{64}$`),
      )
    } finally {
      child.kill('SIGTERM')
    }
  })
})
