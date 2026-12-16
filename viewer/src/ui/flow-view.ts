// The perfusion drawn over the panels and its state in the page's URL, per panel (panel-view.ts
// `usePanelSettings`, view-param.ts `usePerPanel`): `plines=1` (the pressure lines of every panel
// on), `plines=1;0` (of each panel), `arrows=` the flow arrows the same way, and of a voxel store
// `flines=` the flow lines. None is off; switched off by the user, `0`, so that a page whose
// viewer has them on (the examples of the docs) keeps them off on a reload. The arrows' opacity
// `aop=<0..1>` is the viewer's, one for every panel; the opacity 1 leaves it out. A value the view
// does not take is shown as it takes it (off, or the opacity 1), with a note, and the address is
// told so (view-param.ts).
import { opacityParam, panelSwitch, type PanelParam } from './view-param'

/** The URL's parameters of the perfusion. */
export type FlowParam = 'plines' | 'arrows' | 'aop' | 'flines'

/** A panel's pressure lines, flow arrows and flow lines: `1` on, `0` (or empty) off. */
export const PRESSURE_LINES: PanelParam<'0' | '1'> = panelSwitch('The pressure lines', false)
export const FLOW_ARROWS: PanelParam<'0' | '1'> = panelSwitch('The flow arrows', false)
export const FLOW_LINES: PanelParam<'0' | '1'> = panelSwitch('The flow lines', false)

/** The arrows' opacity, one for every panel. */
export const ARROW_OPACITY = opacityParam("The arrows' opacity")
