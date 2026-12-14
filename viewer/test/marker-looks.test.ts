// The looks behind the 3D view's markers (src/ui/marker-looks.ts): a look cut short by the points
// changing keeps the state of the points it did not reach (their markers flashed visible).
import { describe, expect, test } from 'vitest'
import { lookBehind } from '../src/ui/marker-looks'

describe('the looks behind the markers', () => {
  test('a_whole_look_says_each_point', async () => {
    const before = new Map([
      ['1', true],
      ['2', true],
      ['gone', true],
    ])
    const seen = [false, true, undefined]
    const got = await lookBehind(
      ['1', '2', '3'],
      before,
      (k) => Promise.resolve(seen[k]),
      () => false,
    )
    // a point off the canvas, and one no longer pinned, are not behind anything
    expect([...got]).toEqual([
      ['1', false],
      ['2', true],
    ])
  })

  test('a_look_cut_short_keeps_the_points_it_did_not_reach', async () => {
    const before = new Map([
      ['1', true],
      ['2', true],
      ['3', true],
    ])
    let looked = 0
    const got = await lookBehind(
      ['1', '2', '3'],
      before,
      () => {
        looked++
        return Promise.resolve(false)
      },
      // the points change during the second look
      () => looked >= 2,
    )
    expect(looked).toBe(2)
    expect([...got]).toEqual([
      ['1', false],
      ['2', true],
      ['3', true],
    ])
  })
})
