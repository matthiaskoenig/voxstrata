// The perfusion drawn (flow-view.ts): the arrows' opacity, one for every panel, and the switches
// each panel has of its own. The grammar the panels' parameters share is in panel-view.test.ts.
import { describe, expect, test } from 'vitest'
import { nextTick, reactive } from 'vue'
import { ARROW_OPACITY, FLOW_ARROWS, FLOW_LINES, PRESSURE_LINES } from '../src/ui/flow-view'
import { usePanelSettings } from '../src/ui/panel-view'
import { useViewParam } from '../src/ui/view-param'

/** The perfusion of the panels of `keys`, as the shell binds it. */
function perfusion(given: Record<string, string | undefined>, keys: string[]) {
  const params = reactive({ ...given })
  const reported: [string, string][] = []
  const notes: Record<string, string> = {}
  const settings = usePanelSettings({
    given: () => params,
    keys: () => keys,
    report: (name, text) => reported.push([name, text]),
    note: (name, note) => (notes[name] = note),
    tags: { names: [], shown: [] },
    vectors: [],
    vesselStyles: [],
    edges: false,
  })
  return { settings, reported, notes, params }
}

describe('the perfusion in the URL', () => {
  test('on_is_1_off_is_0_or_none_anything_else_off_and_said', () => {
    for (const [param, what] of [
      [PRESSURE_LINES, 'pressure lines'],
      [FLOW_ARROWS, 'flow arrows'],
      [FLOW_LINES, 'flow lines'],
    ] as const) {
      expect(param.read('1')).toBe('1')
      expect(param.read('0')).toBe('0')
      expect(param.read('yes')).toBeUndefined()
      // none at all, or an empty entry: off
      expect(param.fallback).toBe('0')
      expect(param.noteOf('yes')).toBe(`The ${what} yes are neither 1 nor 0: they are off.`)
      // off by the user: written, so that a page whose viewer has them on keeps them off
      expect(param.write('0')).toBe('0')
      expect(param.write('1')).toBe('1')
    }
  })

  test('the_arrows_opacity_within_0_and_1_else_1_and_said', () => {
    expect(ARROW_OPACITY.parse('0.35')).toEqual({ value: 0.35, note: '' })
    expect(ARROW_OPACITY.parse('0')).toEqual({ value: 0, note: '' })
    expect(ARROW_OPACITY.parse('1')).toEqual({ value: 1, note: '' })
    expect(ARROW_OPACITY.parse(undefined)).toEqual({ value: 1, note: '' })
    expect(ARROW_OPACITY.parse('')).toEqual({ value: 1, note: '' })
    for (const text of ['x', '-0.5', '1.5', 'NaN', ' ']) {
      expect(ARROW_OPACITY.parse(text)).toEqual({
        value: 1,
        note: `The arrows' opacity ${text} is not a share from 0 to 1: they are opaque.`,
      })
    }
    expect(ARROW_OPACITY.format(1)).toBe('')
    expect(ARROW_OPACITY.format(0.35)).toBe('0.35')
    expect(ARROW_OPACITY.format(0)).toBe('0')
    // the slider's steps of 0.05, without the rounding of their sum
    expect(ARROW_OPACITY.format(0.1 + 0.2)).toBe('0.3')
  })

  test('the_arrows_opacity_is_one_for_every_panel_reported_once', async () => {
    const props = reactive<{ aop?: string | undefined }>({})
    const reported: string[] = []
    const notes: string[] = []
    const aop = useViewParam(
      ARROW_OPACITY,
      () => props.aop,
      (text) => reported.push(text),
      (note) => notes.push(note),
    )
    expect(aop.value).toBe(1)
    aop.value = 0.5
    await nextTick()
    expect(reported).toEqual(['0.5'])
    // the host echoes what was reported: nothing more
    props.aop = '0.5'
    await nextTick()
    expect(reported).toEqual(['0.5'])
    // a value the view does not take: shown as it takes it, and the address told so
    props.aop = '7'
    await nextTick()
    expect(aop.value).toBe(1)
    expect(reported).toEqual(['0.5', ''])
    expect(notes.at(-1)).toBe("The arrows' opacity 7 is not a share from 0 to 1: they are opaque.")
  })

  test('the_pressure_lines_and_arrows_are_of_each_panel', async () => {
    const keys = ['field:ged', 'flow:pressure']
    const { settings, reported, params } = perfusion({ arrows: '1' }, keys)
    expect(keys.map((key) => settings.arrows.of(key))).toEqual(['1', '1'])
    expect(keys.map((key) => settings.plines.of(key))).toEqual(['0', '0'])
    expect(reported).toEqual([])
    // the user switches one panel's pressure lines on
    settings.plines.set('flow:pressure', '1')
    expect(reported.at(-1)).toEqual(['plines', '0;1'])
    expect(keys.map((key) => settings.plines.of(key))).toEqual(['0', '1'])
    // the toolbar switches the arrows off everywhere: written 0, as a page's own may be on
    settings.arrows.setAll('0')
    expect(reported.at(-1)).toEqual(['arrows', '0'])
    // the host's own choice: shown, not reported back
    const before = reported.length
    params.arrows = '1;0'
    await nextTick()
    expect(keys.map((key) => settings.arrows.of(key))).toEqual(['1', '0'])
    expect(reported.length).toBe(before)
  })

  test('the_flow_lines_are_a_switch_of_each_panel_in_panel_order', async () => {
    const keys = ['field:ged', 'field:mri', 'flow:pressure']
    const { settings, reported, notes, params } = perfusion({ flines: ';1;yes' }, keys)
    expect(keys.map((key) => settings.flines.of(key))).toEqual(['0', '1', '0'])
    // what it does not take: off, said, and the address as shown, every panel's
    expect(notes.flines).toBe('The flow lines yes are neither 1 nor 0: they are off.')
    expect(reported).toEqual([['flines', '0;1;0']])
    settings.flines.set('field:ged', '1')
    expect(reported.at(-1)).toEqual(['flines', '1;1;0'])
    expect(notes.flines).toBe('')
    settings.flines.set('field:mri', '0')
    expect(reported.at(-1)).toEqual(['flines', '1;0;0'])
    params.flines = ';;1'
    await nextTick()
    expect(keys.map((key) => settings.flines.of(key))).toEqual(['0', '0', '1'])
  })

  test('flow_lines_switched_off_are_written_0_so_a_page_s_own_stay_off', () => {
    // a page whose element has `flines="1"`: switched off by the user, `0` (a reload would show
    // the page's flow lines again were it left out), as `plines` and `arrows`
    const { settings, reported } = perfusion({ flines: '1' }, ['field:ged'])
    expect(settings.flines.of('field:ged')).toBe('1')
    settings.flines.set('field:ged', '0')
    expect(reported).toEqual([['flines', '0']])
    // and the address's `0` is taken back as off, nothing said
    const again = perfusion({ flines: '0' }, ['field:ged'])
    expect(again.settings.flines.of('field:ged')).toBe('0')
    expect(again.notes.flines).toBe('')
  })
})
