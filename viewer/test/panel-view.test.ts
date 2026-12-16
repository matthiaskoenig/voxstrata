// The settings each panel of the viewer has of its own (panel-view.ts) and the grammar their
// parameters share (view-param.ts): one value for every panel, or one per panel in their order.
import { describe, expect, test } from 'vitest'
import { nextTick, reactive, ref } from 'vue'
import {
  NO_TAGS,
  NO_VECTORS,
  PANEL_MODE,
  PANEL_VIEW,
  tagInUrl,
  tagsParam,
  usePanelSettings,
  vectorsParam,
  type PanelParamName,
} from '../src/ui/panel-view'
import {
  formatPerPanel,
  panelSwitch,
  parsePerPanel,
  perPanelNote,
  type PanelParam,
} from '../src/ui/view-param'
import { vesselStyleParam, type VesselStyle } from '../src/ui/vessels'

const TAGS = ['wall', 'outer', 'bead']
/** The tags a panel outlines where the URL names none: a mesh's walls. */
const SHOWN = ['wall']
/** The styles a voxel store offers; a mesh draws no lines (ResultViewer.vue `vesselStyles`). */
const STYLES: VesselStyle[] = ['tubes', 'lines', 'off']

function made(
  given: Partial<Record<PanelParamName, string | undefined>>,
  keys: string[] = ['field:ged', 'imaging:mri'],
  vesselStyles: VesselStyle[] = STYLES,
) {
  const params = reactive({ ...given })
  const panelKeys = ref(keys)
  const reported: [string, string][] = []
  const notes: Record<string, string> = {}
  const settings = usePanelSettings({
    given: () => params,
    keys: () => panelKeys.value,
    report: (name, text) => reported.push([name, text]),
    note: (name, note) => (notes[name] = note),
    tags: { names: TAGS, shown: SHOWN },
    vectors: ['velocity', 'flux.ged'],
    vesselStyles,
    edges: false,
  })
  return { settings, reported, notes, params, panelKeys }
}

describe('the grammar of a per-panel parameter', () => {
  const read = (part: string) => (['tubes', 'lines'].includes(part) ? part : undefined)

  test('one_value_without_a_semicolon_is_every_panel_s', () => {
    expect(parsePerPanel('tubes', 3, read)).toEqual(['tubes', 'tubes', 'tubes'])
    expect(parsePerPanel('lines', 1, read)).toEqual(['lines'])
    // one the view does not take is every panel's default, not only the first panel's
    expect(parsePerPanel('cones', 2, read)).toEqual([undefined, undefined])
    expect(parsePerPanel(undefined, 2, read)).toEqual([undefined, undefined])
    expect(parsePerPanel('', 2, read)).toEqual([undefined, undefined])
  })

  test('a_value_per_panel_with_semicolons_in_panel_order', () => {
    expect(parsePerPanel('tubes;;lines', 3, read)).toEqual(['tubes', undefined, 'lines'])
    expect(parsePerPanel('lines;cones;tubes', 2, read)).toEqual(['lines', undefined])
    // more panels than values: the rest are the default
    expect(parsePerPanel('lines;tubes', 3, read)).toEqual(['lines', 'tubes', undefined])
  })

  test('the_url_holds_one_value_while_the_panels_agree', () => {
    expect(formatPerPanel(['0', '0', '0'])).toBe('0')
    expect(formatPerPanel(['1', '0'])).toBe('1;0')
    expect(formatPerPanel(['tubes'])).toBe('tubes')
    expect(formatPerPanel([])).toBe('')
    // round trips: one value back to every panel
    expect(parsePerPanel(formatPerPanel(['tubes', 'tubes']), 2, read)).toEqual(['tubes', 'tubes'])
  })

  test('a_value_the_view_does_not_take_is_said_once_per_text', () => {
    const param: PanelParam<string> = {
      what: "A panel's vessel style",
      fallback: 'tubes',
      read,
      write: (v) => v,
      noteOf: (text) => `${text} is none of tubes, lines.`,
    }
    expect(perPanelNote(param, 'cones', 3)).toBe('cones is none of tubes, lines.')
    expect(perPanelNote(param, 'lines;cones', 2)).toBe('cones is none of tubes, lines.')
    expect(perPanelNote(param, 'tubes;lines', 2)).toBe('')
    expect(perPanelNote(param, 'tubes;lines;tubes', 2)).toBe(
      "A panel's vessel style are of 3 panels, not 2: the others are left out.",
    )
  })
})

describe('the parameters of a panel', () => {
  test('the_view_and_the_mode_keep_the_wording_of_the_notes', () => {
    expect(PANEL_VIEW.read('3d')).toBe('3d')
    expect(PANEL_VIEW.read('4d')).toBeUndefined()
    expect(PANEL_VIEW.fallback).toBe('2d')
    expect(PANEL_VIEW.noteOf('4d')).toBe('The view 4d is not known: the 2D slice is shown.')
    expect(PANEL_MODE.read('volume')).toBe('volume')
    expect(PANEL_MODE.fallback).toBe('cutaway')
    expect(PANEL_MODE.noteOf('cloud')).toBe('The 3D mode cloud is not known: the cutaway is shown.')
  })

  test('a_switch_is_1_on_0_off_and_writes_0_once_chosen', () => {
    const edges = panelSwitch('The edges', false)
    expect(edges.fallback).toBe('0')
    expect(edges.read('1')).toBe('1')
    expect(edges.read('yes')).toBeUndefined()
    expect(edges.noteOf('yes')).toBe('The edges yes are neither 1 nor 0: they are off.')
    expect(edges.write('0')).toBe('0')
    // a mesh's edges are on where the URL names none
    expect(panelSwitch('The edges', true).fallback).toBe('1')
  })

  test('the_vessels_may_be_off_for_a_panel_without_them', () => {
    const param = vesselStyleParam(STYLES)
    expect(param.read('off')).toBe('off')
    expect(param.fallback).toBe('tubes')
    expect(param.noteOf('cones')).toBe(
      "A panel's vessel style cones is none of tubes, lines, off: tubes is shown.",
    )
  })

  test('the_style_is_one_the_store_draws_its_vessels_in', () => {
    // a mesh draws tubes or none: its panels take no lines, which it would draw as tubes
    const param = vesselStyleParam(['tubes', 'off'])
    expect(param.read('tubes')).toBe('tubes')
    expect(param.read('off')).toBe('off')
    expect(param.read('lines')).toBeUndefined()
    expect(param.noteOf('lines')).toBe(
      "A panel's vessel style lines is none of tubes, off: tubes is shown.",
    )
  })

  test('the_tags_of_a_panel_by_name_none_for_none_the_default_as_itself', () => {
    const param = tagsParam(TAGS, SHOWN)
    expect(param.fallback).toEqual(['wall'])
    expect(param.read(NO_TAGS)).toEqual([])
    // in the result's order, whatever order they are named in
    expect(param.read('bead,wall')).toEqual(['wall', 'bead'])
    expect(param.read('nose')).toBeUndefined()
    expect(param.noteOf('nose')).toBe(
      'The result has no tag nose (it has wall, outer, bead): the tags of the panel are left ' +
        'as they are.',
    )
    expect(param.noteOf('wall,nose,ear')).toBe(
      'The result has no tags nose, ear (it has wall, outer, bead): the tags of the panel are ' +
        'left as they are.',
    )
    // written by name, the default set as itself, so that it stays over a page's own attribute
    expect(param.write(['wall'])).toBe('wall')
    expect(param.write([])).toBe(NO_TAGS)
    expect(param.write(['bead', 'wall'])).toBe('wall,bead')
    expect(param.read(param.write(['bead', 'outer']))).toEqual(['outer', 'bead'])
    expect(param.read(param.write(param.fallback))).toEqual(param.fallback)
  })

  test('a_tag_the_address_cannot_name_is_outlined_and_left_out_of_it', () => {
    // a result may carry any tag name but an empty one and one holding `/` (contracts.rs
    // `check_tag_name`): a comma lists a panel's tags, a semicolon the panels', `none` is none
    expect(tagInUrl('wall')).toBe(true)
    expect(tagInUrl('a;b')).toBe(false)
    expect(tagInUrl('a,b')).toBe(false)
    expect(tagInUrl(NO_TAGS)).toBe(false)
    const names = ['wall', 'a;b', 'a,b', NO_TAGS]
    const param = tagsParam(names, names)
    // outlined as any other tag, and left out of what the URL holds, which stays unambiguous
    expect(param.fallback).toEqual(names)
    expect(param.write(names)).toBe('wall')
    expect(param.write(['a;b', NO_TAGS])).toBe(NO_TAGS)
    // a result whose every tag is one of those holds nothing of them
    expect(tagsParam(['a;b'], ['a;b']).write(['a;b'])).toBe('')
  })

  test('the_vectors_of_a_panel_are_a_layer_s_key_empty_for_none', () => {
    const param = vectorsParam(['velocity', 'flux.ged'])
    expect(param.fallback).toBe('')
    expect(param.read('velocity')).toBe('velocity')
    expect(param.read('flux.nope')).toBeUndefined()
    expect(param.noteOf('flux.nope')).toBe(
      "A panel's vectors flux.nope is none of velocity, flux.ged: none is shown.",
    )
    // none has a word of its own, so that it stays over a page's own attribute
    expect(param.write('')).toBe(NO_VECTORS)
    expect(param.read(NO_VECTORS)).toBe('')
    expect(param.write('velocity')).toBe('velocity')
  })
})

describe("the panels' settings in the URL", () => {
  test('one_value_is_every_panel_s_and_a_choice_of_one_writes_the_panels', () => {
    const { settings, reported } = made({ view: '3d', plines: '1' })
    expect(settings.view.of('field:ged')).toBe('3d')
    expect(settings.view.of('imaging:mri')).toBe('3d')
    expect(settings.view.common()).toBe('3d')
    // the host's values, all taken: nothing reported
    expect(reported).toEqual([])
    // one panel to the 2D slice: the address holds both panels'
    settings.view.set('imaging:mri', '2d')
    expect(reported.at(-1)).toEqual(['view', '3d;2d'])
    expect(settings.view.common()).toBeUndefined()
    // and back again: one value for both
    settings.view.set('imaging:mri', '3d')
    expect(reported.at(-1)).toEqual(['view', '3d'])
    expect(settings.view.common()).toBe('3d')
  })

  test('set_all_gives_every_panel_the_value_the_toolbar_chose', () => {
    const { settings, reported } = made({ mode: 'cutaway;volume' })
    expect(settings.mode.common()).toBeUndefined()
    settings.mode.setAll('iso')
    expect(settings.mode.common()).toBe('iso')
    expect(reported.at(-1)).toEqual(['mode', 'iso'])
  })

  test('update_keeps_each_panel_s_other_tags_when_one_is_switched_in_all', () => {
    const { settings, reported } = made({ tags: 'wall;bead' })
    expect(settings.tags.of('field:ged')).toEqual(['wall'])
    expect(settings.tags.of('imaging:mri')).toEqual(['bead'])
    settings.tags.update((shown) => TAGS.filter((n) => n === 'outer' || shown.includes(n)))
    expect(settings.tags.of('field:ged')).toEqual(['wall', 'outer'])
    expect(settings.tags.of('imaging:mri')).toEqual(['outer', 'bead'])
    expect(reported.at(-1)).toEqual(['tags', 'wall,outer;outer,bead'])
  })

  test('a_panel_keeps_its_settings_when_its_variable_is_switched_in_place', async () => {
    const { settings, reported, panelKeys } = made({ view: '3d;2d', edges: '1;0' })
    panelKeys.value = ['cells:ged', 'imaging:mri']
    await nextTick()
    expect(settings.view.of('cells:ged')).toBe('3d')
    expect(settings.edges.of('cells:ged')).toBe('1')
    expect(reported).toEqual([])
    // the first panel goes: the second's values move up, and one value holds for the rest
    panelKeys.value = ['imaging:mri']
    await nextTick()
    expect(settings.view.of('imaging:mri')).toBe('2d')
    expect(reported).toEqual([
      ['view', '2d'],
      ['edges', '0'],
    ])
  })

  test('what_the_view_does_not_take_is_shown_as_the_default_and_said', async () => {
    const { settings, notes, reported, params } = made({ view: '3d;4d', vstyle: 'cones' })
    expect(settings.view.of('imaging:mri')).toBe('2d')
    expect(notes.view).toBe('The view 4d is not known: the 2D slice is shown.')
    expect(settings.vstyle.common()).toBe('tubes')
    expect(notes.vstyle).toBe(
      "A panel's vessel style cones is none of tubes, lines, off: tubes is shown.",
    )
    // the address is told what is shown
    expect(reported).toEqual([
      ['view', '3d;2d'],
      ['vstyle', 'tubes'],
    ])
    // the user's choice ends the note of its own parameter
    settings.view.setAll('3d')
    expect(notes.view).toBe('')
    expect(notes.vstyle).not.toBe('')
    // the host's later value: shown, not reported back
    const before = reported.length
    params.view = '2d'
    await nextTick()
    expect(settings.view.common()).toBe('2d')
    expect(reported.length).toBe(before)
  })

  test('a_value_chosen_back_to_the_default_is_written_not_left_out', () => {
    // a page whose element has `tags="outer"` and `vectors="velocity"`: the tags of the default
    // and no vectors at all are written, so that a reload shows them, not the page's own
    const { settings, reported } = made({ tags: 'outer', vectors: 'velocity' })
    settings.tags.setAll([...SHOWN])
    expect(reported.at(-1)).toEqual(['tags', 'wall'])
    settings.vectors.setAll('')
    expect(reported.at(-1)).toEqual(['vectors', NO_VECTORS])
  })

  test('a_style_the_store_cannot_draw_falls_back_and_the_url_says_what_is_shown', () => {
    // the style is kept from the store opened before (App.vue), or typed: a mesh draws no lines
    const { settings, notes, reported } = made({ vstyle: 'lines' }, undefined, ['tubes', 'off'])
    expect(settings.vstyle.common()).toBe('tubes')
    expect(notes.vstyle).toBe("A panel's vessel style lines is none of tubes, off: tubes is shown.")
    expect(reported).toEqual([['vstyle', 'tubes']])
  })

  test('a_result_which_draws_none_of_a_setting_ignores_its_parameter', () => {
    // a result without a perfusion: the host's `plines` is not given to the settings
    const params = reactive<{ plines?: string }>({ plines: '1' })
    const reported: [string, string][] = []
    const settings = usePanelSettings({
      given: () => ({ plines: undefined }),
      keys: () => ['field:ged'],
      report: (name, text) => reported.push([name, text]),
      note: () => undefined,
      tags: { names: [], shown: [] },
      vectors: [],
      vesselStyles: [],
      edges: true,
    })
    expect(settings.plines.of('field:ged')).toBe('0')
    expect(settings.edges.of('field:ged')).toBe('1')
    expect(reported).toEqual([])
    expect(params.plines).toBe('1')
  })
})
