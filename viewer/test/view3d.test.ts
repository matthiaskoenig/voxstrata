// The state of a 3D result the panels share, in the page's URL (src/ui/view3d.ts): what each
// parameter takes, the default for anything else and the note which says so; the scene a panel
// reports. Each panel's own view and mode are in panel-view.test.ts.
import { describe, expect, it } from 'vitest'
import { camNote, parseClip, parseSide, scene3d } from '../src/ui/view3d'

describe('the 3D view in the URL', () => {
  it('takes the values it knows, silently', () => {
    expect(parseClip('on')).toEqual({ value: true, note: '' })
    expect(parseClip('off')).toEqual({ value: false, note: '' })
    expect(parseSide('below')).toEqual({ value: 'below', note: '' })
    expect(parseSide('above')).toEqual({ value: 'above', note: '' })
  })

  it('none is the default, silently', () => {
    for (const none of [undefined, '']) {
      expect(parseClip(none)).toEqual({ value: true, note: '' })
      expect(parseSide(none)).toEqual({ value: 'below', note: '' })
    }
  })

  it('another value is the default, said', () => {
    expect(parseClip('yes')).toEqual({
      value: true,
      note: 'The clip yes is neither on nor off: the clip is on.',
    })
    expect(parseSide('left')).toEqual({
      value: 'below',
      note: 'The side left is neither below nor above: the side below is kept.',
    })
    expect(camNote('1,2')).toBe('The camera 1,2 is not one: the default view is shown.')
  })

  it('the scene of a panel', () => {
    expect(scene3d({ axis: 2, position: 150 }, true, 'below')).toBe('3d:z:150:below')
    expect(scene3d({ axis: 0, position: -16.44 }, true, 'above')).toBe('3d:x:-16.4:above')
    expect(scene3d({ axis: 1, position: 3 }, false, 'above')).toBe('3d:off')
  })
})
