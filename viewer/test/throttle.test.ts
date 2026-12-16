import { afterEach, beforeEach, describe, expect, test, vi } from 'vitest'
import { throttle, throttleGroup } from '../src/ui/throttle'

beforeEach(() => {
  vi.useFakeTimers()
})
afterEach(() => {
  vi.useRealTimers()
})

describe('throttle', () => {
  test('the_first_call_at_once_then_at_most_one_per_interval', () => {
    const calls: number[] = []
    const run = throttle(() => calls.push(Date.now()), 250)
    run()
    expect(calls).toHaveLength(1)
    // many calls within the interval: one more, at its end
    for (let k = 0; k < 10; k++) {
      vi.advanceTimersByTime(20)
      run()
    }
    expect(calls).toHaveLength(1)
    vi.advanceTimersByTime(50)
    expect(calls).toHaveLength(2)
    expect((calls[1] ?? 0) - (calls[0] ?? 0)).toBe(250)
    // quiet: nothing more
    vi.advanceTimersByTime(1000)
    expect(calls).toHaveLength(2)
  })

  test('flush_runs_a_pending_call_now_and_cancel_drops_it', () => {
    let calls = 0
    const run = throttle(() => calls++, 250)
    run()
    run()
    run.flush()
    expect(calls).toBe(2)
    vi.advanceTimersByTime(500)
    expect(calls).toBe(2)
    run()
    run()
    run.cancel()
    vi.advanceTimersByTime(500)
    expect(calls).toBe(3)
  })
})

describe('a group of throttled calls', () => {
  test('the_calls_of_its_members_within_an_interval_run_together_in_one_task', () => {
    // three members (the courses of three panels): each called at its own time; within an
    // interval they run together once, at its end, in the order first called
    const ran: string[] = []
    const ticks: number[] = []
    const group = throttleGroup(100)
    const [a, b, c] = ['a', 'b', 'c'].map((name) =>
      group(() => {
        ran.push(name)
        ticks.push(Date.now())
      }),
    )
    a?.()
    vi.advanceTimersByTime(0)
    // the first at the next task
    expect(ran).toEqual(['a'])
    vi.advanceTimersByTime(30)
    b?.()
    vi.advanceTimersByTime(30)
    c?.()
    a?.()
    expect(ran).toEqual(['a'])
    vi.advanceTimersByTime(40)
    expect(ran).toEqual(['a', 'b', 'c', 'a'])
    expect(new Set(ticks.slice(1)).size).toBe(1)
    expect((ticks[1] ?? 0) - (ticks[0] ?? 0)).toBe(100)
    // quiet: nothing more
    vi.advanceTimersByTime(1000)
    expect(ran).toHaveLength(4)
  })

  test('a_member_flushed_runs_now_and_one_cancelled_not_at_all', () => {
    const ran: string[] = []
    const group = throttleGroup(100)
    const a = group(() => ran.push('a'))
    const b = group(() => ran.push('b'))
    a()
    b()
    b.cancel()
    a.flush()
    expect(ran).toEqual(['a'])
    vi.advanceTimersByTime(500)
    expect(ran).toEqual(['a'])
  })
})
