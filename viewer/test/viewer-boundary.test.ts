// The viewer is a package of its own: no import specifier and no file path of its sources reaches
// out of viewer/ (into the simulator's tree). What it needs of voxstrata it takes from the
// published packages @voxstrata/contract and @voxstrata/wasm.
import { readdirSync, readFileSync } from 'node:fs'
import { dirname, join, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { expect, test } from 'vitest'

const VIEWER = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const SCANNED = ['src', 'voxel', 'test', 'e2e', 'scripts', 'bench']
const EXTENSIONS = ['.ts', '.vue', '.mjs']

/**
 * Until the end-to-end tests of the live pages are made over the packages alone (Task 17), and the
 * one test of `voxstrata serve` itself (e2e/serve.spec.ts `the_real_server_streams_a_run`, which
 * takes the binary and a study of the checkout) is left to the canary (Task 21).
 */
const ALLOWED = new Set(['e2e/global-setup.ts', 'e2e/live-site.ts', 'e2e/serve.spec.ts'])

function* sources(dir: string): Generator<string> {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name)
    if (entry.isDirectory()) {
      if (entry.name !== 'node_modules' && entry.name !== 'dist') yield* sources(path)
    } else if (EXTENSIONS.some((extension) => entry.name.endsWith(extension))) yield path
  }
}

/** A relative specifier or path of a literal: `./x`, `../x`, `..`; a template's literal part only. */
const RELATIVE = /(['"`])(\.{1,2}(?:\/[^'"`$\n]*)?)(?:\$\{[^'"`\n]*)?\1/g

/** The offenders of `file`: its literals which resolve out of the viewer, with their lines. */
function offenders(file: string): string[] {
  const found: string[] = []
  const lines = readFileSync(file, 'utf8').split('\n')
  lines.forEach((line, k) => {
    for (const match of line.matchAll(RELATIVE)) {
      const literal = match[2] ?? ''
      // a URL value for the page's address, no path of a file
      if (line.slice(0, match.index).trimEnd().endsWith('encodeURIComponent(')) continue
      const target = resolve(dirname(file), literal)
      if (target !== VIEWER && !target.startsWith(VIEWER + sep)) {
        found.push(`${relative(VIEWER, file)}:${String(k + 1)}: '${literal}'`)
      }
    }
  })
  return found
}

test('no_code_reaches_outside_the_viewer', () => {
  const files = [
    join(VIEWER, 'vite.config.ts'),
    ...SCANNED.flatMap((dir) => [...sources(join(VIEWER, dir))]),
  ].filter((file) => !ALLOWED.has(relative(VIEWER, file)))
  const found = files.flatMap(offenders)
  expect(found, `reaching out of viewer/:\n${found.join('\n')}`).toEqual([])
})
