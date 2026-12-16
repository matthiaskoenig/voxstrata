import { describe, expect, test } from 'vitest'
import { nextTick, ref } from 'vue'
import {
  formatTrees,
  formatWholeTrees,
  parseTrees,
  parseWholeTrees,
  VESSEL_OPACITY,
  vesselView,
} from '../src/ui/vessels'
import { usePanelSettings } from '../src/ui/panel-view'

/** The vessels of the panels of `keys`, as the shell binds them. */
function panelVessels(
  given: () => { vstyle: string | undefined; vcolour: string | undefined },
  keys: () => string[],
  report: (name: string, text: string) => void,
  note: (name: string, note: string) => void,
) {
  const settings = usePanelSettings({
    given,
    keys,
    report,
    note,
    tags: { names: [], shown: [] },
    vectors: [],
    // a voxel store, which draws its vessels as lines as well
    vesselStyles: ['tubes', 'lines', 'off'],
    edges: false,
  })
  return { style: settings.vstyle, colour: settings.vcolour }
}

const TREES = ['A', 'P', 'V', 'B']

describe('the trees shown in the address', () => {
  test('none_given_all_shown', () => {
    expect(parseTrees(undefined, TREES)).toEqual({ value: TREES, note: '' })
    expect(parseTrees('', TREES)).toEqual({ value: TREES, note: '' })
  })

  test('those_given_in_the_order_of_the_result', () => {
    expect(parseTrees('V,A', TREES)).toEqual({ value: ['A', 'V'], note: '' })
  })

  test('none_by_its_word', () => {
    expect(parseTrees('none', TREES)).toEqual({ value: [], note: '' })
  })

  test('a_tree_the_result_has_not_is_left_out_and_said', () => {
    expect(parseTrees('A,Q', TREES)).toEqual({
      value: ['A'],
      note: 'The result has no vessel tree Q (it has A, P, V, B).',
    })
    // none it has: all of them shown, as without the parameter
    expect(parseTrees('Q,R', TREES)).toEqual({
      value: TREES,
      note: 'The result has no vessel trees Q, R (it has A, P, V, B): all are shown.',
    })
  })

  test('as_the_address_holds_them', () => {
    expect(formatTrees(TREES, TREES)).toBe('')
    expect(formatTrees(['V', 'A'], TREES)).toBe('A,V')
    expect(formatTrees([], TREES)).toBe('none')
    for (const shown of [['A'], ['P', 'B'], [], TREES]) {
      expect(parseTrees(formatTrees(shown, TREES), TREES).value).toEqual(
        TREES.filter((t) => shown.includes(t)),
      )
    }
  })
})

describe('the opacity of the vessels in the address', () => {
  test('none_given_opaque', () => {
    expect(VESSEL_OPACITY.parse(undefined)).toEqual({ value: 1, note: '' })
    expect(VESSEL_OPACITY.parse('')).toEqual({ value: 1, note: '' })
  })

  test('a_share_from_0_to_1', () => {
    expect(VESSEL_OPACITY.parse('0.35')).toEqual({ value: 0.35, note: '' })
    expect(VESSEL_OPACITY.parse('0')).toEqual({ value: 0, note: '' })
  })

  test('another_value_is_opaque_and_said', () => {
    for (const text of ['1.5', '-0.1', 'half', 'NaN']) {
      expect(VESSEL_OPACITY.parse(text)).toEqual({
        value: 1,
        note: `The vessels' opacity ${text} is not a share from 0 to 1: they are opaque.`,
      })
    }
  })

  test('as_the_address_holds_it', () => {
    expect(VESSEL_OPACITY.format(1)).toBe('')
    expect(VESSEL_OPACITY.format(0.35)).toBe('0.35')
    expect(VESSEL_OPACITY.format(0)).toBe('0')
  })
})

describe('the whole trees in the address', () => {
  test('off_without_it_on_with_1', () => {
    expect(parseWholeTrees(undefined)).toEqual({ value: false, note: '' })
    expect(parseWholeTrees('')).toEqual({ value: false, note: '' })
    expect(parseWholeTrees('1')).toEqual({ value: true, note: '' })
    expect(parseWholeTrees('0')).toEqual({ value: false, note: '' })
  })

  test('another_value_is_off_and_said', () => {
    expect(parseWholeTrees('yes')).toEqual({
      value: false,
      note: "The whole trees yes is neither 1 nor 0: the trees are cut by the mesh's box.",
    })
  })

  test('as_the_address_holds_them', () => {
    expect(formatWholeTrees(true)).toBe('1')
    expect(formatWholeTrees(false)).toBe('')
  })
})

describe('the vessels of the view and the address', () => {
  /** A view of the host's `given`, and what it reported and said. */
  function made(
    given: { trees: string | undefined; vop: string | undefined; wtrees?: string | undefined },
    trees = TREES,
  ) {
    const host = ref(given)
    const reported: [string, string][] = []
    const notes: Record<string, string> = {}
    const view = vesselView(
      trees,
      () => host.value,
      (name, text) => reported.push([name, text]),
      (name, note) => (notes[name] = note),
    )
    return { host, reported, notes, view }
  }

  test('the_hosts_values_shown_nothing_reported', () => {
    const { view, reported, notes } = made({ trees: 'V,A', vop: '0.4' })
    expect(view.shown.value).toEqual(['A', 'V'])
    expect(view.opacity.value).toBe(0.4)
    // the order of the result's trees is the address's
    expect(reported).toEqual([['trees', 'A,V']])
    expect(notes).toEqual({ trees: '', vop: '', wtrees: '' })
  })

  test('what_the_view_does_not_take_is_said_and_the_address_takes_what_it_shows', () => {
    const { view, reported, notes } = made({ trees: 'A,Q', vop: '2' })
    expect(view.shown.value).toEqual(['A'])
    expect(view.opacity.value).toBe(1)
    expect(reported).toEqual([
      ['trees', 'A'],
      ['vop', ''],
    ])
    expect(notes.trees).toMatch(/no vessel tree Q/)
    expect(notes.vop).toMatch(/not a share/)
  })

  test('the_users_choices_reported_their_notes_gone', () => {
    const { view, reported, notes } = made({ trees: 'Q', vop: undefined })
    view.shown.value = ['B', 'P']
    view.opacity.value = 0.25
    expect(view.shown.value).toEqual(['P', 'B'])
    expect(reported.slice(-2)).toEqual([
      ['trees', 'P,B'],
      ['vop', '0.25'],
    ])
    expect(notes).toEqual({ trees: '', vop: '', wtrees: '' })
    view.shown.value = []
    expect(reported.at(-1)).toEqual(['trees', 'none'])
  })

  test('the_hosts_later_values_shown', async () => {
    const { host, view, reported } = made({ trees: undefined, vop: undefined })
    host.value = { trees: 'P', vop: '0.5' }
    await nextTick()
    expect(view.shown.value).toEqual(['P'])
    expect(view.opacity.value).toBe(0.5)
    expect(reported).toEqual([])
  })

  test('the_whole_trees_of_the_host_and_of_the_user', () => {
    const { view, reported } = made({ trees: undefined, vop: undefined, wtrees: '1' })
    expect(view.whole.value).toBe(true)
    view.whole.value = false
    expect(reported).toEqual([['wtrees', '']])
  })

  test('a_result_without_trees_says_nothing', () => {
    const { reported, notes } = made({ trees: 'A', vop: 'x' }, [])
    expect(reported).toEqual([])
    expect(Object.values(notes).filter(Boolean)).toEqual([])
  })
})

describe("the vessels' style and colour of each panel", () => {
  test('vstyle_and_vcolour_are_per_panel_in_panel_order', async () => {
    const keys = ref(['field:ged', 'cells:ged', 'imaging:mri'])
    const host = ref<{ vstyle: string | undefined; vcolour: string | undefined }>({
      vstyle: 'tubes;;lines',
      vcolour: ';tree',
    })
    const reported: [string, string][] = []
    const notes: Record<string, string> = {}
    const vessels = panelVessels(
      () => host.value,
      () => keys.value,
      (name, text) => reported.push([name, text]),
      (name, note) => (notes[name] = note),
    )
    const styles = () => keys.value.map((key) => vessels.style.of(key))
    const colours = () => keys.value.map((key) => vessels.colour.of(key))
    expect(styles()).toEqual(['tubes', 'tubes', 'lines'])
    expect(colours()).toEqual(['lumen', 'tree', 'lumen'])
    // the host's values, all taken (empty: the default): nothing reported, nothing said
    expect(reported).toEqual([])
    expect([notes.vstyle, notes.vcolour]).toEqual(['', ''])
    // the user's choice of the second panel: every panel's value written
    vessels.style.set('cells:ged', 'lines')
    expect(reported.at(-1)).toEqual(['vstyle', 'tubes;lines;lines'])
    // the first panel goes: the others' values move up in the address
    keys.value = ['cells:ged', 'imaging:mri']
    await nextTick()
    expect(styles()).toEqual(['lines', 'lines'])
    expect(colours()).toEqual(['tree', 'lumen'])
    expect(reported.slice(-2)).toEqual([
      ['vstyle', 'lines'],
      ['vcolour', 'tree;lumen'],
    ])
    // the host's later values shown, not reported back; but a value the view does not take,
    // which is said, and the address told what it shows
    const before = reported.length
    host.value = { vstyle: 'cones;tubes', vcolour: undefined }
    await nextTick()
    expect(styles()).toEqual(['tubes', 'tubes'])
    expect(colours()).toEqual(['lumen', 'lumen'])
    expect(reported.slice(before)).toEqual([['vstyle', 'tubes']])
    expect(notes.vstyle).toBe(
      "A panel's vessel style cones is none of tubes, lines, off: tubes is shown.",
    )
  })

  test('a_panel_keeps_its_values_when_its_variable_is_switched_in_place', async () => {
    const keys = ref(['field:ged', 'cells:ged'])
    const host = ref({ vstyle: 'lines;tubes', vcolour: 'tree;lumen' })
    const reported: [string, string][] = []
    const vessels = panelVessels(
      () => host.value,
      () => keys.value,
      (name, text) => reported.push([name, text]),
      () => undefined,
    )
    // the first panel's chip switched to mri: the panel keeps its lines by tree
    keys.value = ['imaging:mri', 'cells:ged']
    await nextTick()
    expect(vessels.style.of('imaging:mri')).toBe('lines')
    expect(vessels.colour.of('imaging:mri')).toBe('tree')
    expect(reported).toEqual([])
    // ged, gone, added again: a panel of its own with the defaults, not its old values
    keys.value = ['imaging:mri', 'cells:ged', 'field:ged']
    await nextTick()
    expect(vessels.style.of('field:ged')).toBe('tubes')
    expect(vessels.colour.of('field:ged')).toBe('lumen')
    expect(reported.slice(-2)).toEqual([
      ['vstyle', 'lines;tubes;tubes'],
      ['vcolour', 'tree;lumen;lumen'],
    ])
  })

  test('a_panel_may_draw_no_vessels_at_all', () => {
    const reported: [string, string][] = []
    const vessels = panelVessels(
      () => ({ vstyle: 'off;tubes', vcolour: undefined }),
      () => ['field:ged', 'cells:ged'],
      (name, text) => reported.push([name, text]),
      () => undefined,
    )
    expect(vessels.style.of('field:ged')).toBe('off')
    expect(reported).toEqual([])
    vessels.style.set('cells:ged', 'off')
    expect(reported.at(-1)).toEqual(['vstyle', 'off'])
  })

  test('a_value_chosen_back_to_the_default_is_written_so_a_page_s_own_stays_off', () => {
    // a page whose element has `vstyle="lines"`: the user's Tubes is written, not left out (a
    // reload would show the page's lines again)
    const reported: [string, string][] = []
    const vessels = panelVessels(
      () => ({ vstyle: 'lines', vcolour: undefined }),
      () => ['field:ged'],
      (name, text) => reported.push([name, text]),
      () => undefined,
    )
    vessels.style.set('field:ged', 'tubes')
    expect(reported).toEqual([['vstyle', 'tubes']])
  })
})
