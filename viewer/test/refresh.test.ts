// The refresh of a store which is still written (src/ui/refresh.ts): one at a time, what failed
// shown until a refresh succeeds.
import { describe, expect, it } from 'vitest'
import { sharedRefresh } from '../src/ui/refresh'

describe('the shared refresh', () => {
  it('one refresh at a time', async () => {
    let reads = 0
    let done: () => void = () => undefined
    const shared = sharedRefresh(() => {
      reads++
      return new Promise<void>((resolve) => (done = resolve))
    })
    const first = shared.refresh()
    expect(shared.refresh()).toBe(first)
    done()
    await first
    void shared.refresh()
    expect(reads).toBe(2)
  })

  it('what failed shows until a refresh succeeds', async () => {
    const shared = sharedRefresh(() => Promise.resolve())
    shared.fail(new Error('http://127.0.0.1:8787 cannot be reached; trying again.'))
    expect(shared.error.value).toBe('http://127.0.0.1:8787 cannot be reached; trying again.')
    await shared.refresh()
    expect(shared.error.value).toBe('')
  })

  it('the button shows what failed', async () => {
    let fails = true
    const shared = sharedRefresh(() =>
      fails ? Promise.reject(new Error('not found')) : Promise.resolve(),
    )
    shared.clicked()
    await expect.poll(() => shared.error.value).toBe('Not found.')
    fails = false
    shared.clicked()
    await expect.poll(() => shared.error.value).toBe('')
  })
})
