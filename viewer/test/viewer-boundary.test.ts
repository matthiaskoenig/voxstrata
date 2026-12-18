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
 * The files which still reach into the checkout, each for a program of voxstrata: the global setup
 * runs the native `voxstrata` where it is built, e2e/live-site.ts runs scripts/wasm/bundle.sh (the
 * live pages' site), e2e/site.spec.ts runs scripts/viewer/bundle.sh (the viewer's pages of the
 * docs) and e2e/serve-real.spec.ts runs `voxstrata serve` on a study of the checkout; and
 * test/s3-cors.test.ts reads the viewer's page of the docs, docs/viewer.md (skipped without it).
 * Each goes once what it reads or runs is the viewer's own or a test of the simulator's canary.
 */
const ALLOWED = new Set([
  'e2e/global-setup.ts',
  'e2e/live-site.ts',
  'e2e/site.spec.ts',
  'e2e/serve-real.spec.ts',
  'test/s3-cors.test.ts',
])

/**
 * The checkout's root as e2e/live-site.ts computes it from its own path: a path joined to it reaches
 * out of the viewer although no literal of the file does.
 */
const CHECKOUT = /\bREPO\b/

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
    if (CHECKOUT.test(line)) found.push(`${relative(VIEWER, file)}:${String(k + 1)}: REPO`)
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
  ]
    // this file names REPO to find it
    .filter((file) => file !== fileURLToPath(import.meta.url))
    .filter((file) => !ALLOWED.has(relative(VIEWER, file)))
  const found = files.flatMap(offenders)
  expect(found, `reaching out of viewer/:\n${found.join('\n')}`).toEqual([])
})
