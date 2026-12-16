// The machine the hardware timing gates run on is shared: on hu-gpu (256 CPUs, five RTX 4090)
// other users' CUDA runs keep a card at 100 % and the load at 170 to 330, and the gates measured
// then fail with erratic numbers (one test's turning median 6.5 ms, the next 57 ms) that tell of
// the machine, not of the viewer. NVIDIA's driver gives no DRM client statistics (gpu-share.ts),
// so the card's own utilisation is read from `nvidia-smi`, for the card the browser draws on
// (`CUDA_VISIBLE_DEVICES`, which the gates' environment sets with the card it pins Chromium to),
// with the 1-minute load average. Before its gates a test waits for a quiet machine, a while, and
// where it stays busy it is skipped, saying "machine busy" and why, instead of failing; the gates'
// lines say the card's utilisation as they measured.
import { execFileSync } from 'node:child_process'
import { cpus, loadavg } from 'node:os'

/** A card above this utilisation (%) is busy: another user's work shares it. */
export const CARD_BUSY = 10
/** A 1-minute load above this share of the machine's CPUs is busy. */
export const LOAD_BUSY = 0.5
/** How long a test waits for a quiet machine, at most, ms. */
export const QUIET_WAIT_MS = 10 * 60_000
/** The time between two looks at a busy machine, ms. */
export const POLL_MS = 15_000

/** The card the browser draws on: its utilisation (%) and memory in use (MiB). */
export interface Card {
  index: number
  utilisation: number
  memoryMiB: number
}

/** What the machine does: the card (none where it is not known) and the 1-minute load. */
export interface Machine {
  card?: Card
  load: number
  cpus: number
}

/** The NVIDIA card the gates draw on: `CUDA_VISIBLE_DEVICES` where it names one; else none. */
export function cardIndex(env: NodeJS.ProcessEnv = process.env): number | undefined {
  const named = env.CUDA_VISIBLE_DEVICES?.trim()
  return named !== undefined && /^\d+$/.test(named) ? Number(named) : undefined
}

/** `nvidia-smi`'s line `utilisation, memory` (`--format=csv,noheader,nounits`); else none. */
export function parseSmi(text: string): { utilisation: number; memoryMiB: number } | undefined {
  const [utilisation, memoryMiB] = text
    .trim()
    .split(/\s*,\s*/)
    .map(Number)
  if (utilisation === undefined || memoryMiB === undefined) return undefined
  if (!Number.isFinite(utilisation) || !Number.isFinite(memoryMiB)) return undefined
  return { utilisation, memoryMiB }
}

/** Reads card `index` with `nvidia-smi`; none where it cannot. */
function smi(index: number): string | undefined {
  try {
    return execFileSync(
      'nvidia-smi',
      [
        '-i',
        String(index),
        '--query-gpu=utilization.gpu,memory.used',
        '--format=csv,noheader,nounits',
      ],
      { encoding: 'utf8', timeout: 10_000, stdio: ['ignore', 'pipe', 'ignore'] },
    )
  } catch {
    return undefined
  }
}

/** What the machine works with: the tests' fakes, else its own. */
export interface MachineDeps {
  card: () => number | undefined
  smi: (index: number) => string | undefined
  load: () => number
  cpus: () => number
  sleep: (ms: number) => Promise<void>
  now: () => number
}

export const MACHINE: MachineDeps = {
  card: () => cardIndex(),
  smi,
  load: () => loadavg()[0] ?? 0,
  // the machine's, not this process's share of them (the gates run pinned to a few)
  cpus: () => cpus().length,
  sleep: (ms) => new Promise((done) => setTimeout(done, ms)),
  now: () => Date.now(),
}

/** The machine now. */
export function machineNow(deps: MachineDeps = MACHINE): Machine {
  const index = deps.card()
  const read = index === undefined ? undefined : deps.smi(index)
  const card = read === undefined ? undefined : parseSmi(read)
  return {
    ...(index !== undefined && card ? { card: { index, ...card } } : {}),
    load: deps.load(),
    cpus: deps.cpus(),
  }
}

/** `m` in words: `GPU 2 at 3 % (412 MiB), 1-minute load 35 of 256 CPUs`. */
export function machineText(m: Machine): string {
  const card = m.card
    ? `GPU ${String(m.card.index)} at ${String(m.card.utilisation)} % (${String(m.card.memoryMiB)} MiB)`
    : "the card's utilisation unknown"
  return `${card}, 1-minute load ${m.load.toFixed(0)} of ${String(m.cpus)} CPUs`
}

/** Why `m` is busy for the gates; undefined where it is quiet. */
export function busyWith(m: Machine): string | undefined {
  const why: string[] = []
  if (m.card && m.card.utilisation > CARD_BUSY) {
    why.push(`GPU ${String(m.card.index)} at ${String(m.card.utilisation)} %`)
  }
  if (m.load > LOAD_BUSY * m.cpus) {
    why.push(`1-minute load ${m.load.toFixed(0)} of ${String(m.cpus)} CPUs`)
  }
  return why.length > 0 ? why.join(', ') : undefined
}

/**
 * Waits until the machine is quiet (`busyWith` none), looking every `POLL_MS`, for `budgetMs` at
 * most: whether it is, the machine in words as last seen, why it is busy where it is, and how long
 * it waited (ms).
 */
export async function quietMachine(
  budgetMs = QUIET_WAIT_MS,
  deps: MachineDeps = MACHINE,
): Promise<{ quiet: boolean; text: string; busy?: string; waitedMs: number }> {
  const start = deps.now()
  for (;;) {
    const m = machineNow(deps)
    const busy = busyWith(m)
    const waitedMs = deps.now() - start
    if (busy === undefined) return { quiet: true, text: machineText(m), waitedMs }
    if (waitedMs + POLL_MS > budgetMs) {
      return { quiet: false, text: machineText(m), busy, waitedMs }
    }
    await deps.sleep(POLL_MS)
  }
}

/** The card's utilisation now, for a gate's line: `; GPU 2 at 4 %`; empty where unknown. */
export function cardNote(deps: MachineDeps = MACHINE): string {
  const card = machineNow(deps).card
  return card ? `; GPU ${String(card.index)} at ${String(card.utilisation)} %` : ''
}
