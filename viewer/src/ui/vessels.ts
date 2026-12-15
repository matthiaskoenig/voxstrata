// The vessel trees of the 3D view in the page's URL: `trees=A,V` the trees shown (absent: all of
// the result's; `none`: none), `vop=0.5` the vessels' opacity (absent: 1, opaque), `wtrees=1`
// the whole trees (absent: cut by the mesh's box). A value the view does not take is shown as
// the default, with a note which says so (view3d.ts `Parsed`): a tree the result has not is left
// out (all of them shown when it names none the result has). A voxel store's panels each draw
// their vessels in a style and a colour of their own: `vstyle=tubes;tubes;lines` (`tubes` or
// `lines`), `vcolour=lumen;tree` (by the lumen concentration of the panel's field, or by tree), in
// the panels' order, an empty entry the first of each.
import { computed, type WritableComputedRef } from 'vue'
import type { Parsed } from './view3d'
import {
  opacityParam,
  usePerPanel,
  useViewParam,
  type PanelParam,
  type PerPanel,
  type ViewParam,
} from './view-param'

/** The word of `trees=` for no tree shown (empty is all of them). */
export const NO_TREES = 'none'

/**
 * The trees of `trees=` among the result's `trees`, in their order: all for none given, none for
 * `none`; a name the result has not is left out, and said; all of them where it names none the
 * result has.
 */
export function parseTrees(text: string | undefined, trees: readonly string[]): Parsed<string[]> {
  if (!text) return { value: [...trees], note: '' }
  if (text === NO_TREES) return { value: [], note: '' }
  const given = text.split(',').filter(Boolean)
  const unknown = given.filter((name) => !trees.includes(name))
  const known = trees.filter((name) => given.includes(name))
  if (unknown.length === 0) return { value: known, note: '' }
  const which =
    `The result has no vessel tree${unknown.length === 1 ? '' : 's'} ${unknown.join(', ')} ` +
    `(it has ${trees.join(', ')})`
  if (known.length === 0) return { value: [...trees], note: `${which}: all are shown.` }
  return { value: known, note: `${which}.` }
}

/** `shown` of the result's `trees` as `trees=` takes them: empty for all of them. */
export function formatTrees(shown: readonly string[], trees: readonly string[]): string {
  const kept = trees.filter((name) => shown.includes(name))
  if (kept.length === trees.length) return ''
  return kept.length === 0 ? NO_TREES : kept.join(',')
}

/** The vessels' opacity of `vop=`: a share from 0 to 1; else opaque (view-param.ts). */
export const VESSEL_OPACITY = opacityParam("The vessels' opacity")

/** The whole trees of `wtrees=`: `1` on, `0` (or none) off; else off, said. */
export function parseWholeTrees(text: string | undefined): Parsed<boolean> {
  if (!text || text === '0') return { value: false, note: '' }
  if (text === '1') return { value: true, note: '' }
  return {
    value: false,
    note: `The whole trees ${text} is neither 1 nor 0: the trees are cut by the mesh's box.`,
  }
}

/** The whole trees as `wtrees=` takes them: empty for off. */
export function formatWholeTrees(on: boolean): string {
  return on ? '1' : ''
}

const WHOLE_TREES: ViewParam<boolean> = { parse: parseWholeTrees, format: formatWholeTrees }

/** How a voxel panel draws its vessels: as tubes of their radii, or as lines. */
export type VesselStyle = 'tubes' | 'lines'
/** What a voxel panel's vessels are coloured by: the lumen concentration of its field, or tree. */
export type VesselColour = 'lumen' | 'tree'

/** The style of a voxel panel's vessels of `vstyle=`: tubes where none is given. */
export const VESSEL_STYLE: PanelParam<VesselStyle> = {
  values: ['tubes', 'lines'],
  fallback: 'tubes',
  what: "A panel's vessel style",
}
/** The colour of a voxel panel's vessels of `vcolour=`: their lumen where none is given. */
export const VESSEL_COLOUR: PanelParam<VesselColour> = {
  values: ['lumen', 'tree'],
  fallback: 'lumen',
  what: "A panel's vessel colour",
}

/** The parameters of the address of the vessels. */
export type VesselParam = 'trees' | 'vop' | 'wtrees' | 'vstyle' | 'vcolour'

/** What the vessels' controls and canvases share: the trees shown and their opacity. */
export interface VesselView {
  /** The trees shown, in the result's order; set by the user, it is reported. */
  shown: WritableComputedRef<string[]>
  /** The vessels' opacity, 0 to 1; set by the user, it is reported. */
  opacity: WritableComputedRef<number>
  /** The whole trees (else cut by the mesh's box); set by the user, it is reported. */
  whole: WritableComputedRef<boolean>
}

/** How each panel of a voxel store draws its vessels, by the panel's key. */
export interface PanelVessels {
  style: PerPanel<VesselStyle>
  colour: PerPanel<VesselColour>
}

/**
 * The style and the colour of the vessels of each panel of `keys()` (in their order) of a voxel
 * store, from the host's `vstyle=` and `vcolour=` (`given`), as view-param.ts `usePerPanel` keeps
 * them: what the view does not take is shown as the default and said, the user's choices and the
 * values of the panels left when one goes are reported as the address holds them.
 */
export function panelVessels(
  given: () => { vstyle: string | undefined; vcolour: string | undefined },
  keys: () => readonly string[],
  report: (name: VesselParam, text: string) => void,
  note: (name: VesselParam, note: string) => void,
): PanelVessels {
  const bind = <T extends string>(name: 'vstyle' | 'vcolour', param: PanelParam<T>) =>
    usePerPanel(
      param,
      () => given()[name],
      keys,
      (text) => {
        report(name, text)
      },
      (said) => {
        note(name, said)
      },
    )
  return { style: bind('vstyle', VESSEL_STYLE), colour: bind('vcolour', VESSEL_COLOUR) }
}

/**
 * The trees shown, the vessels' opacity and the whole trees of a result with the vessel trees
 * `trees`, from the host's `trees=`, `vop=` and `wtrees=` (`given`; ignored by a result without
 * trees), as view-param.ts keeps them: what they give that the view does not take is shown as
 * the default and said (`note`, until the user chooses again), and the address takes it as shown
 * (`report`); the user's choices are reported as the address holds them. The host's later values
 * are shown, not reported back.
 */
export function vesselView(
  trees: readonly string[],
  given: () => { trees: string | undefined; vop: string | undefined; wtrees?: string | undefined },
  report: (name: VesselParam, text: string) => void,
  note: (name: VesselParam, note: string) => void,
): VesselView {
  const bind = <T>(name: 'trees' | 'vop' | 'wtrees', param: ViewParam<T>) =>
    useViewParam(
      param,
      () => (trees.length > 0 ? given()[name] : undefined),
      (text) => {
        report(name, text)
      },
      (said) => {
        note(name, said)
      },
    )
  const shown = bind('trees', {
    parse: (text) => parseTrees(text, trees),
    format: (names) => formatTrees(names, trees),
  })
  return {
    shown: computed({
      get: () => shown.value,
      // in the result's order
      set: (next) => (shown.value = trees.filter((name) => next.includes(name))),
    }),
    opacity: bind('vop', VESSEL_OPACITY),
    whole: bind('wtrees', WHOLE_TREES),
  }
}
