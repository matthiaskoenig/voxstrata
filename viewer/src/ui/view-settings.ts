// What the settings of a view offer, show and cannot do (ViewSettings.vue): the controls the
// toolbar shows for every panel at once and a panel's popover (PanelSettings.vue) for that panel.
import type { Mode3d } from '../gpu3d/renderer3d'
import type { VesselColour, VesselStyle } from './vessels'
import type { View } from './view3d'

/** What the result offers: a control it has nothing for is left out. */
export interface SettingsOffer {
  /** The 2D slice and the 3D view are offered (a 3D result, in a panel's own settings). */
  views: boolean
  /** The result's tags, each with its name and swatch (CSS). */
  tags: { name: string; colour: string }[]
  /** The pressure lines are offered (a result with a perfusion, a store with its pressure). */
  pressure: boolean
  /** The flow arrows are offered (a result with a velocity). */
  flow: boolean
  /** The flow lines are offered (a voxel store, which traces them from the slice's plane). */
  flines: boolean
  /** How the vessel trees may be drawn; none: the result has none, or the view draws none. */
  vesselStyles: readonly VesselStyle[]
  /** The vessels may be coloured by lumen or by tree (a voxel store's). */
  vesselColours: boolean
  /** The vector layers offered (voxel-flow.ts `vectorLayers`). */
  vectors: { key: string; label: string }[]
}

/** What is shown: a field undefined where the panels differ (the toolbar's `bar` layout). */
export interface SettingsValue {
  view?: View | undefined
  mode?: Mode3d | undefined
  edges?: boolean | undefined
  /** Whether each tag is outlined, by name; a value undefined where the panels differ. */
  tags: Record<string, boolean | undefined>
  plines?: boolean | undefined
  arrows?: boolean | undefined
  flines?: boolean | undefined
  vectors?: string | undefined
  vstyle?: VesselStyle | undefined
  vcolour?: VesselColour | undefined
}

/** Why a control cannot apply: it is disabled, with the reason as its title. */
export interface SettingsOff {
  edges?: string | undefined
  tags?: string | undefined
  /** The pressure lines (a voxel store's volume and iso views draw none). */
  plines?: string | undefined
  arrows?: string | undefined
  /** No flow at all: the arrows and the flow lines. */
  flow?: string | undefined
  vessels?: string | undefined
  /** The mode of the 3D view (a panel which shows the 2D slice). */
  mode?: string | undefined
}
