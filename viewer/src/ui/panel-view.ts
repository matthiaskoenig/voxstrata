// The settings each panel of the viewer has of its own, and how the page's URL holds them
// (view-param.ts `usePerPanel`: one value for every panel, `view=3d`, or one per panel in their
// order, `view=3d;2d`, an empty entry the default). A panel has its own view (`view`) and 3D mode
// (`mode`), its own voxel or mesh edges (`edges`), tag outlines (`tags`), pressure lines
// (`plines`), flow arrows (`arrows`), flow lines (`flines`), vectors (`vectors`) and vessels
// (`vstyle`, `vcolour`); its iso levels (`iso`) are iso.ts's. What every panel shares - the
// camera, the slice plane with its clip, the time, the probe and the pins, the variables, the
// vessel trees shown and the opacities - stays a parameter of the viewer.
import type { Mode3d } from '../gpu3d/renderer3d'
import { FLOW_ARROWS, FLOW_LINES, PRESSURE_LINES } from './flow-view'
import { enumParam, panelSwitch, usePerPanel, type PanelParam, type PerPanel } from './view-param'
import { MODES_3D, type View } from './view3d'
import { VESSEL_COLOUR, vesselStyleParam, type VesselColour, type VesselStyle } from './vessels'

/** A panel's view: the 2D slice or the 3D view; else the 2D slice, said. */
export const PANEL_VIEW: PanelParam<View> = enumParam<View>({
  values: ['2d', '3d'],
  fallback: '2d',
  what: 'The view',
  noteOf: (text) => `The view ${text} is not known: the 2D slice is shown.`,
})

/** What a mode shows, in words. */
const MODE_WORDS: Record<Mode3d, string> = {
  cutaway: 'the cutaway',
  iso: 'the iso-surfaces',
  volume: 'the volume',
}

/** A panel's mode of the 3D view; another falls back to the cutaway, said. */
export const PANEL_MODE: PanelParam<Mode3d> = enumParam<Mode3d>({
  values: MODES_3D,
  fallback: MODES_3D[0] ?? 'cutaway',
  what: 'The 3D mode',
  noteOf: (text) =>
    `The 3D mode ${text} is not known: ${MODE_WORDS[MODES_3D[0] ?? 'cutaway']} is shown.`,
})

/** The word of `tags=` for a panel which outlines none (an empty entry is the default). */
export const NO_TAGS = 'none'

/**
 * Whether `tags=` can name the tag `name`: a result carries any name but an empty one and one
 * holding `/` (contracts `check_tag_name`), while a comma lists the tags of a panel, a semicolon
 * tells the panels apart and `none` is the word for none of them. A tag of such a name is
 * outlined as any other and left out of the address, which says so (ResultViewer.vue).
 */
export function tagInUrl(name: string): boolean {
  return name !== NO_TAGS && !name.includes(',') && !name.includes(';')
}

/**
 * The tags a panel outlines, of the result's `names` in their order: `wall,outer`, `none` for
 * none, an empty entry for `shown` (a mesh's walls, a voxel store's every tag). A name the result
 * has not is the default, said. The tags chosen are written by name, the default set as itself,
 * so that they stay over the `tags` attribute of a page whose viewer has its own; those the
 * address cannot name (`tagInUrl`) are left out of it, outlined all the same.
 */
export function tagsParam(
  names: readonly string[],
  shown: readonly string[],
): PanelParam<readonly string[]> {
  const fallback = names.filter((name) => shown.includes(name))
  /** The tags the address names, in the result's order. */
  const held = names.filter(tagInUrl)
  /** None outlined; a result of no tag it can name holds nothing of them in the URL. */
  const none = held.length > 0 ? NO_TAGS : ''
  return {
    what: 'The tags outlined',
    fallback,
    read(text) {
      if (text === NO_TAGS) return []
      const given = text
        .split(',')
        .map((part) => part.trim())
        .filter(Boolean)
      if (given.length === 0 || given.some((name) => !names.includes(name))) return undefined
      return names.filter((name) => given.includes(name))
    },
    write(value) {
      const kept = held.filter((name) => value.includes(name))
      return kept.length === 0 ? none : kept.join(',')
    },
    noteOf(text) {
      const given = text
        .split(',')
        .map((part) => part.trim())
        .filter(Boolean)
      const missing = given.filter((name) => !names.includes(name))
      const has = names.length > 0 ? `it has ${names.join(', ')}` : 'it has none'
      const left = 'the tags of the panel are left as they are.'
      if (missing.length === 0) return `The tags ${text} are none the result has: ${left}`
      return (
        `The result has no tag${missing.length > 1 ? 's' : ''} ${missing.join(', ')} ` +
        `(${has}): ${left}`
      )
    },
  }
}

/** The word of `vectors=` for a panel which draws none (an empty entry is the default). */
export const NO_VECTORS = 'off'

/**
 * A panel's vectors (voxel-flow.ts `vectorLayers`), by the key of the layer drawn: an empty entry
 * is none, `off` as well. A key the store has not is none, said. None is written `off`, so that a
 * page whose viewer draws vectors (the `vectors` attribute of the docs' examples) keeps them off
 * on a reload once the user switched them off, as a switch's `0` does.
 */
export function vectorsParam(keys: readonly string[]): PanelParam<string> {
  const param = enumParam<string>({
    values: keys,
    fallback: '',
    fallbackName: 'none',
    what: "A panel's vectors",
  })
  /** None drawn; a result without vector layers holds nothing of them in the URL. */
  const none = keys.length > 0 ? NO_VECTORS : ''
  return {
    ...param,
    read: (text) => (text === NO_VECTORS ? '' : param.read(text)),
    write: (key) => (key === '' ? none : key),
  }
}

/** The names of the parameters of the panels' own settings in the page's URL. */
export const PANEL_PARAMS = [
  'view',
  'mode',
  'edges',
  'tags',
  'plines',
  'arrows',
  'flines',
  'vectors',
  'vstyle',
  'vcolour',
] as const
export type PanelParamName = (typeof PANEL_PARAMS)[number]

/** What `usePanelSettings` is given of the host and the result. */
export interface PanelSettingsOptions {
  /** The host's values, as the URL holds them, by parameter. */
  given: () => Partial<Record<PanelParamName, string | undefined>>
  /** The keys of the variables of the panels, in their order. */
  keys: () => readonly string[]
  /** A panel's value as the address holds it. */
  report: (name: PanelParamName, text: string) => void
  /** What a value the view does not take is said of (cleared when the user chooses again). */
  note: (name: PanelParamName, note: string) => void
  /** The result's tags, and those a panel outlines where the URL names none. */
  tags: { names: readonly string[]; shown: readonly string[] }
  /** The keys of the vector layers the store offers; none: a result without them. */
  vectors: readonly string[]
  /** The styles the store draws its vessels in; none: a result without vessel trees. */
  vesselStyles: readonly VesselStyle[]
  /** The edges of a panel the URL gives none of: a mesh's on, a voxel store's off. */
  edges: boolean
}

/** The settings each panel has of its own, by the key of its variable. */
export interface PanelSettings {
  view: PerPanel<View>
  mode: PerPanel<Mode3d>
  edges: PerPanel<'0' | '1'>
  tags: PerPanel<readonly string[]>
  plines: PerPanel<'0' | '1'>
  arrows: PerPanel<'0' | '1'>
  flines: PerPanel<'0' | '1'>
  vectors: PerPanel<string>
  vstyle: PerPanel<VesselStyle>
  vcolour: PerPanel<VesselColour>
}

/**
 * The panels' own settings from the host's parameters, each kept by view-param.ts `usePerPanel`:
 * shown, what the view does not take said, the user's choices and the values of the panels left
 * when one goes reported as the address holds them.
 */
export function usePanelSettings(options: PanelSettingsOptions): PanelSettings {
  const bind = <T>(name: PanelParamName, param: PanelParam<T>): PerPanel<T> =>
    usePerPanel(
      param,
      () => options.given()[name],
      options.keys,
      (text) => {
        options.report(name, text)
      },
      (said) => {
        options.note(name, said)
      },
    )
  return {
    view: bind('view', PANEL_VIEW),
    mode: bind('mode', PANEL_MODE),
    edges: bind('edges', panelSwitch('The edges', options.edges)),
    tags: bind('tags', tagsParam(options.tags.names, options.tags.shown)),
    plines: bind('plines', PRESSURE_LINES),
    arrows: bind('arrows', FLOW_ARROWS),
    flines: bind('flines', FLOW_LINES),
    vectors: bind('vectors', vectorsParam(options.vectors)),
    vstyle: bind('vstyle', vesselStyleParam(options.vesselStyles)),
    vcolour: bind('vcolour', VESSEL_COLOUR),
  }
}
