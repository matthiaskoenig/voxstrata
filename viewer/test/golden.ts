// The golden stores of @voxstrata/contract: what the simulator writes, as the readers are tested
// against it.
import { cp } from 'node:fs/promises'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

export type GoldenCase =
  'fem-2d-lobule' | 'fem-3d-lobule' | 'fem-vessels' | 'voxel-lobule' | 'voxel-vessels'

/** The directory of the golden case `name` in the package: read-only by convention. */
export function goldenDir(name: GoldenCase): string {
  return fileURLToPath(import.meta.resolve('@voxstrata/contract/golden/' + name))
}

/** A writable copy of the case `name` in `into`, for the tests which change it: its path. */
export async function copyGolden(name: GoldenCase, into: string): Promise<string> {
  const copy = join(into, name)
  await cp(goldenDir(name), copy, { recursive: true })
  return copy
}
