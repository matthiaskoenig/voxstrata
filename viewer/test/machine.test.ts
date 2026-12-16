// The shared machine of the hardware timing gates (e2e/machine.ts): the card the browser draws on
// read from nvidia-smi, the load, when it is busy, and the wait for a quiet machine.
import { describe, expect, test } from 'vitest'
import {
  busyWith,
  cardIndex,
  cardNote,
  machineNow,
  machineText,
  parseSmi,
  POLL_MS,
  quietMachine,
  type MachineDeps,
} from '../e2e/machine'

/** A machine whose card reads `utilisation` in turn (the last one after them) and its load. */
function fake(
  utilisation: number[],
  load: number[] = [10],
): MachineDeps & { asked: () => number; slept: () => number } {
  let k = 0
  let l = 0
  let now = 0
  let slept = 0
  return {
    card: () => 2,
    smi: () => `${String(utilisation[Math.min(k++, utilisation.length - 1)])}, 13281\n`,
    load: () => load[Math.min(l++, load.length - 1)] ?? 0,
    cpus: () => 256,
    sleep: (ms) => {
      now += ms
      slept += ms
      return Promise.resolve()
    },
    now: () => now,
    asked: () => k,
    slept: () => slept,
  }
}

describe('the machine of the timing gates', () => {
  test('the_card_is_the_one_cuda_visible_devices_names', () => {
    expect(cardIndex({ CUDA_VISIBLE_DEVICES: '3' })).toBe(3)
    expect(cardIndex({ CUDA_VISIBLE_DEVICES: '0,1' })).toBeUndefined()
    expect(cardIndex({})).toBeUndefined()
  })

  test('nvidia_smi_s_line_reads_as_utilisation_and_memory', () => {
    expect(parseSmi('100, 13281\n')).toEqual({ utilisation: 100, memoryMiB: 13281 })
    expect(parseSmi('[N/A], 4')).toBeUndefined()
    expect(parseSmi('')).toBeUndefined()
  })

  test('a_busy_card_or_a_high_load_is_busy_and_said', () => {
    const m = machineNow(fake([100], [171]))
    expect(machineText(m)).toBe('GPU 2 at 100 % (13281 MiB), 1-minute load 171 of 256 CPUs')
    expect(busyWith(m)).toBe('GPU 2 at 100 %, 1-minute load 171 of 256 CPUs')
    expect(busyWith(machineNow(fake([3], [40])))).toBeUndefined()
    expect(busyWith(machineNow(fake([3], [200])))).toBe('1-minute load 200 of 256 CPUs')
    // a card not known: the load alone decides
    const unknown = machineNow({ ...fake([0]), card: () => undefined })
    expect(machineText(unknown)).toBe(
      "the card's utilisation unknown, 1-minute load 10 of 256 CPUs",
    )
    expect(busyWith(unknown)).toBeUndefined()
  })

  test('the_gates_wait_for_a_quiet_machine_and_give_up_saying_it_is_busy', async () => {
    // busy twice, then quiet: it waited two looks
    const settles = fake([100, 95, 2])
    const quiet = await quietMachine(10 * POLL_MS, settles)
    expect(quiet).toEqual({
      quiet: true,
      text: 'GPU 2 at 2 % (13281 MiB), 1-minute load 10 of 256 CPUs',
      waitedMs: 2 * POLL_MS,
    })
    // busy throughout: no more waiting past the budget, the reason said
    const busy = fake([100])
    const refused = await quietMachine(4 * POLL_MS, busy)
    expect(refused.quiet).toBe(false)
    expect(refused.busy).toBe('GPU 2 at 100 %')
    expect(busy.slept()).toBeLessThanOrEqual(4 * POLL_MS)
  })

  test('a_gate_s_line_notes_the_card_s_utilisation', () => {
    expect(cardNote(fake([4]))).toBe('; GPU 2 at 4 %')
    expect(cardNote({ ...fake([4]), card: () => undefined })).toBe('')
  })
})
