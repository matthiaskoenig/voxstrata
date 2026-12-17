// The keys of a focused canvas (src/ui/view-keys.ts): the arrows a unit drag in their direction,
// + and - zoom by the same factor either way, Home and 0 fit, a key with a modifier the browser's.
import { describe, expect, test } from 'vitest'
import { KEY_ZOOM, panStep, viewKey } from '../src/ui/view-keys'

function key(name: string, mods: Partial<KeyboardEventInit> = {}): KeyboardEvent {
  return {
    key: name,
    altKey: false,
    ctrlKey: false,
    metaKey: false,
    shiftKey: false,
    ...mods,
  } as KeyboardEvent
}

describe('viewKey', () => {
  test('arrows are a unit drag, with Shift or not', () => {
    expect(viewKey(key('ArrowLeft'))).toEqual({ kind: 'move', by: [-1, 0], shift: false })
    expect(viewKey(key('ArrowRight'))).toEqual({ kind: 'move', by: [1, 0], shift: false })
    expect(viewKey(key('ArrowUp'))).toEqual({ kind: 'move', by: [0, -1], shift: false })
    expect(viewKey(key('ArrowDown', { shiftKey: true }))).toEqual({
      kind: 'move',
      by: [0, 1],
      shift: true,
    })
  })

  test('+ and - zoom in and out by the same factor, on either key of a layout', () => {
    for (const k of ['+', '=']) expect(viewKey(key(k))).toEqual({ kind: 'zoom', factor: KEY_ZOOM })
    for (const k of ['-', '_'])
      expect(viewKey(key(k))).toEqual({ kind: 'zoom', factor: 1 / KEY_ZOOM })
  })

  test('Home and 0 fit', () => {
    expect(viewKey(key('Home'))).toEqual({ kind: 'fit' })
    expect(viewKey(key('0'))).toEqual({ kind: 'fit' })
  })

  test('a modifier leaves the key to the browser, and other keys do nothing', () => {
    expect(viewKey(key('+', { ctrlKey: true }))).toBeUndefined()
    expect(viewKey(key('0', { metaKey: true }))).toBeUndefined()
    expect(viewKey(key('ArrowLeft', { altKey: true }))).toBeUndefined()
    expect(viewKey(key('a'))).toBeUndefined()
    expect(viewKey(key('End'))).toBeUndefined()
  })
})

test('panStep is a tenth of the smaller side, whole px', () => {
  expect(panStep(800, 600)).toBe(60)
  expect(panStep(333, 999)).toBe(33)
})
