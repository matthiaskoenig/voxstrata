// The list of a server's stores and runs on `voxstrata serve` itself, where the binary is built
// (`VOXSTRATA_BIN`, else the release build of the Cargo target directory): a run started from the
// viewer streams into the list, each output time as the run writes it, to its end, and its store
// opens. It takes the binary and a study of the checkout, which the viewer's own repository will
// not have: there the simulator's canary tests the same. Whatever happens, the runs it started are
// stopped, the server has ended and its directory is removed before it returns: a run outlives its
// server by design. The pace of a real run is the machine's: that a store opened while its run
// writes draws each output time is held on the replay server (e2e/serve.spec.ts).
import { spawn, type ChildProcess } from 'node:child_process'
import { existsSync } from 'node:fs'
import { cp, mkdir, mkdtemp, readdir, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { expect, test } from '@playwright/test'
import type { ServeMessage } from '@voxstrata/contract'
import { openServer, reached, record, recorded, runRow, storeRow } from './serve-page'

const REPO = resolve(dirname(fileURLToPath(import.meta.url)), '../..')
const BINARY =
  process.env.VOXSTRATA_BIN ??
  join(process.env.CARGO_TARGET_DIR ?? join(REPO, 'target'), 'release/voxstrata')

/** Where temporary directories go: `TMPDIR` where it is set and not empty, else the system's. */
function tempRoot(): string {
  const set = process.env.TMPDIR
  return set !== undefined && set !== '' ? set : tmpdir()
}

/** The ids of the runs of the server at `base` still going. */
async function going(base: string, token: string): Promise<string[]> {
  const response = await fetch(`${base}/api/runs`, {
    headers: { authorization: `Bearer ${token}` },
  })
  const body = (await response.json()) as ServeMessage
  if (body.type !== 'runs') return []
  return body.runs.filter((r) => r.state === 'starting' || r.state === 'running').map((r) => r.id)
}

/** Stops every run of the server still going, and waits until they have ended (30 s at most). */
async function stopRuns(base: string, token: string): Promise<void> {
  for (const id of await going(base, token)) {
    await fetch(`${base}/api/runs/${encodeURIComponent(id)}`, {
      method: 'DELETE',
      headers: { authorization: `Bearer ${token}` },
    })
  }
  const until = Date.now() + 30_000
  while ((await going(base, token)).length > 0 && Date.now() < until) {
    await new Promise((resolve) => setTimeout(resolve, 200))
  }
}

/** Kills the process group of each run whose record in `dir` still names a process. */
async function killRuns(dir: string): Promise<void> {
  const runs = join(dir, '.voxstrata-serve', 'runs')
  const ids = await readdir(runs).catch(() => [])
  for (const id of ids) {
    const text = await readFile(join(runs, id, 'run.json'), 'utf8').catch(() => '')
    let pid: number | undefined
    try {
      pid = (JSON.parse(text || '{}') as { process?: { pid?: number } }).process?.pid
    } catch {
      // a record cut short (the server ended while writing it) names no process
      continue
    }
    if (!pid) continue
    try {
      process.kill(-pid, 'SIGKILL')
    } catch {
      // ended already
    }
  }
}

/** Ends the server and waits for its exit (SIGKILL after 10 s). */
async function endServer(child: ChildProcess): Promise<void> {
  if (child.exitCode !== null || child.signalCode !== null) return
  const exited = new Promise<void>((done) => {
    child.once('exit', () => {
      done()
    })
  })
  child.kill('SIGTERM')
  const late = setTimeout(() => child.kill('SIGKILL'), 10_000)
  await exited
  clearTimeout(late)
}

test('the_real_server_streams_a_run_into_its_list', async ({ page, baseURL }) => {
  test.skip(!existsSync(BINARY), `no ${BINARY}`)
  test.setTimeout(180_000)
  // the golden study with the scene and the cell model it names, in a directory of their own
  const dir = await mkdtemp(join(tempRoot(), 'voxstrata-serve-e2e-'))
  let child: ChildProcess | undefined
  let base = ''
  let token = ''
  try {
    await mkdir(join(dir, 'golden'))
    await cp(
      join(REPO, 'testdata/golden/fem-2d-lobule.study.json'),
      join(dir, 'golden/fem-2d-lobule.study.json'),
    )
    await cp(join(REPO, 'testdata/studies/lobules'), join(dir, 'studies/lobules'), {
      recursive: true,
    })
    await mkdir(join(dir, 'models'))
    await cp(
      join(REPO, 'testdata/models/spt_liver_cell.xml'),
      join(dir, 'models/spt_liver_cell.xml'),
    )
    const server = spawn(BINARY, ['serve', dir, '--bind', '127.0.0.1:0', '--cors', baseURL ?? ''], {
      stdio: ['ignore', 'pipe', 'pipe'],
      env: { ...process.env, HWLOC_COMPONENTS: '-gl' },
    })
    child = server
    const [listening, viewerLine] = await new Promise<string[]>((done, fail) => {
      let out = ''
      server.stdout.on('data', (chunk: Buffer) => {
        out += chunk.toString()
        const lines = out.split('\n')
        if (lines.length > 2) done(lines.slice(0, 2))
      })
      server.on('exit', (code) => {
        fail(new Error(`voxstrata serve exited ${String(code)}`))
      })
    })
    base = `http://${(listening ?? '').replace(/^listening on /, '')}`
    token = /#token=([0-9a-f]+)$/.exec(viewerLine ?? '')?.[1] ?? ''
    expect(token).toHaveLength(64)
    await openServer(page, base, token)
    await page.getByRole('button', { name: 'New run' }).click()
    const dialog = page.getByRole('dialog', { name: 'New run' })
    await dialog.getByLabel('Study').fill('golden/fem-2d-lobule.study.json')
    await dialog.getByLabel('Output').fill('runs/lobule-1')
    await dialog.getByLabel('Threads').fill('2')
    await record(page, 'listed', 'li.store[data-path="runs/lobule-1"] .count')
    await record(page, 'run', 'li.run', 'data-state')
    await dialog.getByLabel('Output').press('Enter')
    await expect(dialog).toBeHidden()
    const run = runRow(page, 'runs/lobule-1')
    await expect(run.locator('.state')).toHaveText(/^(done|failed)/, { timeout: 150_000 })
    await expect(run.locator('.state')).toHaveText('done')
    await expect(storeRow(page, 'runs/lobule-1')).toContainText('3 of 3')
    // the list showed an output time short of the last while the run went: the server's events
    const done = (await recorded(page, 'run')).find(({ value }) => value === 'done')?.at ?? 0
    const listed = await recorded(page, 'listed')
    const counts = listed.flatMap(({ value }) => (value ? [Number(/^(\d+)/.exec(value)?.[1])] : []))
    expect(counts).toEqual([...counts].sort((a, b) => a - b))
    expect(counts.at(-1)).toBe(3)
    const between = reached(listed, [1])[0] ?? Infinity
    expect(counts.some((n) => n > 0 && n < 3)).toBe(true)
    expect(between).toBeLessThan(done)
    await storeRow(page, 'runs/lobule-1').getByRole('link').click()
    await expect(page.locator('.viewer')).toHaveAttribute('data-state', 'ready')
    await expect(page.locator('.viewer')).toHaveAttribute('data-written', '3')
  } finally {
    if (base && token) await stopRuns(base, token).catch(() => undefined)
    // what the server could not stop (or never heard of) goes by its recorded process
    await killRuns(dir)
    if (child) await endServer(child)
    await rm(dir, { recursive: true, force: true })
  }
})
