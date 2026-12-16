// The perfusion drawn over the view and its state in the page's URL: `plines=1` (the pressure lines
// on), `arrows=1` (the flow arrows on), `aop=<0..1>` (the arrows' opacity, default 1), the same in
// the 2D and the 3D view; and of a voxel store the flow lines of each panel, `flines=1;0;1` (`1`
// on, `0` or empty off, in the panels' order). None is off; switched off by the user, `0`, so that
// a page whose viewer has them on (the examples of the docs) keeps them off on a reload. The
// opacity 1 leaves `aop` out. A value the view does not take is shown as it takes it (off, or the
// opacity 1), with a note, and the address is told so (view-param.ts).
import type { WritableComputedRef } from 'vue'
import {
  opacityParam,
  switchParam,
  usePerPanel,
  useViewParam,
  type PanelParam,
  type PerPanel,
  type ViewParam,
} from './view-param'

/** The URL's parameters of the perfusion. */
export type FlowParam = 'plines' | 'arrows' | 'aop' | 'flines'

export const PRESSURE_LINES = switchParam('The pressure lines')
export const FLOW_ARROWS = switchParam('The flow arrows')
export const ARROW_OPACITY = opacityParam("The arrows' opacity")
/** A voxel panel's flow lines: `1` on, `0` (or empty) off. */
export const FLOW_LINES: PanelParam<'0' | '1'> = {
  values: ['1', '0'],
  fallback: '0',
  fallbackName: 'off',
  what: "A panel's flow lines",
}

/** The perfusion's state of a view; set by the user, a value is reported. */
export interface FlowView {
  plines: WritableComputedRef<boolean>
  arrows: WritableComputedRef<boolean>
  aop: WritableComputedRef<number>
  /** The flow lines of each panel (a voxel store's), by the panel's key. */
  flines: PerPanel<'0' | '1'>
}

/**
 * The state of the host's parameters (`params()`, as the URL holds them; none where the result
 * has no perfusion, which ignores them): their changes shown, the user's reported by `report` as
 * the URL takes them (not those the host gave, nor its echo of what was reported), what the view
 * takes otherwise said by `note`. The flow lines are of the panels of `keys()`, in their order.
 */
export function useFlowView(
  params: () => {
    plines?: string | undefined
    arrows?: string | undefined
    aop?: string | undefined
    flines?: string | undefined
  },
  report: (name: FlowParam, text: string) => void,
  note: (name: FlowParam, note: string) => void = () => undefined,
  keys: () => readonly string[] = () => [],
): FlowView {
  const bind = <T>(name: FlowParam, param: ViewParam<T>) =>
    useViewParam(
      param,
      () => params()[name],
      (text) => {
        report(name, text)
      },
      (said) => {
        note(name, said)
      },
    )
  return {
    plines: bind('plines', PRESSURE_LINES),
    arrows: bind('arrows', FLOW_ARROWS),
    aop: bind('aop', ARROW_OPACITY),
    flines: usePerPanel(
      FLOW_LINES,
      () => params().flines,
      keys,
      (text) => {
        report('flines', text)
      },
      (said) => {
        note('flines', said)
      },
    ),
  }
}
